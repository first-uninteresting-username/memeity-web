//! Background jobs (PLAN.md §8 M3): a queue in the `jobs` table and one worker that runs
//! them in order. The only kind so far is `ocr`: read the text in a meme's image.
//!
//! New memes are queued by the library ([`queue_ocr`]); the worker wakes on
//! [`Library::wake`](crate::library::Library) and loads the OCR engine only while it has work.

use crate::AppState;
use crate::auth::Authed;
use crate::db::now;
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::{Library, new_id};
use crate::{cursor, ocr, search};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use std::sync::Arc;
use utoipa::{IntoParams, ToSchema};

/// Finished jobs are kept this long, then deleted.
const KEEP_FINISHED_SECS: i64 = 7 * 86400;

#[derive(Serialize, Deserialize, ToSchema, sqlx::Type, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum JobKind {
    /// Read the text in a meme's image into its `ocr_text`.
    Ocr,
}

#[derive(Serialize, Deserialize, ToSchema, sqlx::Type, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
}

/// A background job.
#[derive(Serialize, ToSchema, sqlx::FromRow, Debug)]
pub struct Job {
    #[schema(example = "j_3a4b5c6d7e8f9012")]
    pub id: String,
    pub kind: JobKind,
    pub state: JobState,
    /// The meme it works on.
    #[schema(example = "m_8c1b2a3d4e5f6071")]
    pub meme_id: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
    /// Unix seconds.
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

/// Queues OCR for memes whose text hasn't been read yet (`ocr_state = 'pending'`), unless
/// a job for them is already waiting or running. `None`: every such meme. Returns how many
/// jobs were queued. Wake the worker afterwards ([`Library::wake`]).
pub async fn queue_ocr(db: &SqlitePool, meme_id: Option<&str>) -> sqlx::Result<u64> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT m.id FROM memes m
         WHERE m.ocr_state = 'pending' AND m.trashed_at IS NULL AND (?1 IS NULL OR m.id = ?1)
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.meme_id = m.id AND j.state IN ('queued', 'running'))
         ORDER BY m.created_at, m.id",
    )
    .bind(meme_id)
    .fetch_all(db)
    .await?;
    let t = now();
    for id in &ids {
        sqlx::query("INSERT INTO jobs (id, kind, meme_id, created_at) VALUES (?, 'ocr', ?, ?)")
            .bind(new_id("j"))
            .bind(id)
            .bind(t)
            .execute(db)
            .await?;
    }
    Ok(ids.len() as u64)
}

/// The worker. One at a time keeps OCR from starving request handling on a small instance.
pub struct Jobs {
    db: SqlitePool,
    library: Arc<Library>,
    loader: ocr::Loader,
}

impl Jobs {
    pub fn new(db: SqlitePool, library: Arc<Library>, loader: ocr::Loader) -> Self {
        Self { db, library, loader }
    }

    /// After a restart: jobs that were running start over, and memes still waiting for OCR
    /// get a job.
    pub async fn recover(&self) -> sqlx::Result<()> {
        sqlx::query("UPDATE jobs SET state = 'queued', started_at = NULL WHERE state = 'running'")
            .execute(&self.db)
            .await?;
        queue_ocr(&self.db, None).await?;
        Ok(())
    }

    /// Runs the queue in the background, waking when work is added.
    pub fn start(self: Arc<Self>) {
        tokio::spawn(async move {
            loop {
                if let Err(e) = self.run_queued().await {
                    tracing::error!("job queue: {e}");
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                }
                self.library.wake.notified().await;
            }
        });
    }

    /// Runs queued jobs until none are left; returns how many ran. The OCR engine is loaded
    /// for the first job and dropped at the end.
    pub async fn run_queued(&self) -> sqlx::Result<usize> {
        let mut engine: Option<Box<dyn ocr::Engine>> = None;
        let mut ran = 0;
        while let Some((job_id, meme_id)) = self.claim().await? {
            ran += 1;
            let result = match self.library.read_live(&meme_id).await {
                Ok(Some(bytes)) => {
                    let loader = self.loader.clone();
                    let mut current = engine.take();
                    let joined = tokio::task::spawn_blocking(move || {
                        let res = (|| {
                            if current.is_none() {
                                current = Some(loader()?);
                            }
                            let e = current.as_mut().expect("just loaded");
                            e.recognize(ocr::decode(&bytes)?)
                        })();
                        (current, res)
                    })
                    .await;
                    match joined {
                        Ok((e, res)) => {
                            engine = e;
                            res.map_err(|e| format!("{e:#}"))
                        }
                        Err(e) => Err(format!("OCR crashed: {e}")),
                    }
                }
                Ok(None) => Err("The meme is in the trash or gone.".to_string()),
                Err(e) => Err(e.detail),
            };
            self.finish(&job_id, &meme_id, result).await?;
        }
        if let Some(e) = engine {
            // Free the models' memory off the async threads.
            let _ = tokio::task::spawn_blocking(move || drop(e)).await;
        }
        Ok(ran)
    }

    /// Takes the oldest queued job.
    async fn claim(&self) -> sqlx::Result<Option<(String, String)>> {
        sqlx::query_as(
            "UPDATE jobs SET state = 'running', started_at = ?
             WHERE id = (SELECT id FROM jobs WHERE state = 'queued' ORDER BY created_at, rowid LIMIT 1)
             RETURNING id, meme_id",
        )
        .bind(now())
        .fetch_optional(&self.db)
        .await
    }

    async fn finish(&self, job_id: &str, meme_id: &str, result: Result<String, String>) -> sqlx::Result<()> {
        let t = now();
        match &result {
            // A correction made while OCR ran wins.
            Ok(text) => {
                sqlx::query(
                    "UPDATE memes SET ocr_text = ?, ocr_state = 'done', updated_at = ? WHERE id = ? AND ocr_state != 'manual'",
                )
                .bind(text)
                .bind(t)
                .bind(meme_id)
                .execute(&self.db)
                .await?;
                search::reindex(&self.db, meme_id).await?;
            }
            Err(e) => {
                tracing::warn!(meme_id, "OCR failed: {e}");
                // A trashed meme stays pending, so restoring it queues OCR again.
                sqlx::query(
                    "UPDATE memes SET ocr_state = 'failed' WHERE id = ? AND ocr_state = 'pending' AND trashed_at IS NULL",
                )
                    .bind(meme_id)
                    .execute(&self.db)
                    .await?;
            }
        }
        sqlx::query("UPDATE jobs SET state = ?, error = ?, finished_at = ? WHERE id = ?")
            .bind(if result.is_ok() {
                JobState::Done
            } else {
                JobState::Failed
            })
            .bind(result.err())
            .bind(t)
            .bind(job_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Deletes jobs that finished more than a week ago.
    pub async fn prune(&self) -> sqlx::Result<u64> {
        Ok(
            sqlx::query("DELETE FROM jobs WHERE state IN ('done', 'failed') AND finished_at < ?")
                .bind(now() - KEEP_FINISHED_SECS)
                .execute(&self.db)
                .await?
                .rows_affected(),
        )
    }
}

/// Re-reads a meme's text: sets it back to `pending` and queues a job. A meme whose text was
/// corrected by hand is left alone unless `force`. Returns the queued (or already waiting)
/// job.
pub async fn rerun_ocr(state: &AppState, meme_id: &str, force: bool) -> ApiResult<Job> {
    let m = state.library.live_meme(meme_id).await?;
    if m.ocr_state == "manual" && !force {
        return Err(ApiError::conflict(
            "The text was corrected by hand. Pass force=true to replace it with OCR.",
        ));
    }
    sqlx::query("UPDATE memes SET ocr_state = 'pending' WHERE id = ?")
        .bind(meme_id)
        .execute(&state.db)
        .await?;
    queue_ocr(&state.db, Some(meme_id)).await?;
    state.library.wake.notify_one();
    let job = sqlx::query_as(
        "SELECT * FROM jobs WHERE meme_id = ? AND state IN ('queued', 'running') ORDER BY created_at DESC LIMIT 1",
    )
    .bind(meme_id)
    .fetch_one(&state.db)
    .await?;
    Ok(job)
}

// ---------------------------------------------------------------------------------------
// API

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct JobParams {
    /// Only jobs in this state.
    state: Option<JobState>,
    /// Only jobs for this meme.
    meme_id: Option<String>,
    /// From the previous page's `next_cursor`.
    cursor: Option<String>,
    /// Page size, 1–200 (default 50).
    limit: Option<u32>,
}

#[derive(Serialize, ToSchema)]
pub struct JobPage {
    /// Newest first.
    pub items: Vec<Job>,
    /// Pass as `cursor` to get the next page; `null` on the last page.
    pub next_cursor: Option<String>,
    /// Jobs waiting to run (whole queue, ignoring the filters).
    pub queued: i64,
    /// Jobs running now (whole queue).
    pub running: i64,
}

/// Background jobs: OCR of new memes. Finished jobs are kept for 7 days.
#[utoipa::path(get, operation_id = "list_jobs", path = "/jobs", tag = "jobs", params(JobParams),
    responses((status = 200, body = JobPage), (status = 400, body = Problem, content_type = "application/problem+json")))]
pub async fn list(
    State(state): State<AppState>,
    _: Authed,
    Query(p): Query<JobParams>,
) -> ApiResult<Json<JobPage>> {
    let limit = p.limit.unwrap_or(50).clamp(1, 200) as i64;
    let offset = cursor::decode(p.cursor.as_deref())?;
    let filters = |qb: &mut QueryBuilder<Sqlite>| {
        qb.push(" FROM jobs WHERE 1");
        if let Some(s) = p.state {
            qb.push(" AND state = ").push_bind(s);
        }
        if let Some(m) = &p.meme_id {
            qb.push(" AND meme_id = ").push_bind(m.clone());
        }
    };
    let mut count = QueryBuilder::<Sqlite>::new("SELECT count(*)");
    filters(&mut count);
    let total: i64 = count.build_query_scalar().fetch_one(&state.db).await?;
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT *");
    filters(&mut qb);
    qb.push(" ORDER BY created_at DESC, rowid DESC LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let items: Vec<Job> = qb.build_query_as().fetch_all(&state.db).await?;
    let (queued, running): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE state = 'queued'), count(*) FILTER (WHERE state = 'running') FROM jobs",
    )
    .fetch_one(&state.db)
    .await?;
    Ok(Json(JobPage {
        items,
        next_cursor: cursor::next(offset, limit, total),
        queued,
        running,
    }))
}

/// One job.
#[utoipa::path(get, operation_id = "get_job", path = "/jobs/{id}", tag = "jobs", params(("id" = String, Path)),
    responses((status = 200, body = Job), (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn get(State(state): State<AppState>, _: Authed, Path(id): Path<String>) -> ApiResult<Json<Job>> {
    sqlx::query_as("SELECT * FROM jobs WHERE id = ?")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("No such job (finished jobs are deleted after 7 days)."))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OcrParams {
    /// Also replace text that was corrected by hand.
    #[serde(default)]
    force: bool,
}

/// Read the text in the image again. The meme's `ocr_state` is `pending` until the job
/// finishes; poll the job or the meme. Refused for hand-corrected text unless `force=true`.
#[utoipa::path(post, operation_id = "rerun_ocr", path = "/memes/{id}/ocr", tag = "memes", params(("id" = String, Path), OcrParams),
    responses(
        (status = 202, body = Job, description = "Queued"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, body = Problem, content_type = "application/problem+json", description = "Text was corrected by hand"),
    ))]
pub async fn rerun(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<OcrParams>,
) -> ApiResult<(StatusCode, Json<Job>)> {
    Ok((StatusCode::ACCEPTED, Json(rerun_ocr(&state, &id, p.force).await?)))
}

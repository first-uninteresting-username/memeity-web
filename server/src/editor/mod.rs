//! The layer editor (PLAN.md §6): documents, their revisions, compiling and rendering.
//! HTTP handlers live in `crate::documents`; this module owns storage and the rules.

pub mod compile;
pub mod fonts;
pub mod model;
pub mod render;
pub mod sanitize;

use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::library::new_id;
use model::Content;
use sqlx::SqlitePool;
use std::sync::Arc;

/// Revisions kept per document; older ones are dropped (undo can't go further back).
pub const KEEP_REVISIONS: i64 = 300;

pub struct Editor {
    pub fonts: Arc<fonts::Fonts>,
    db: SqlitePool,
    /// Serializes read-modify-write of documents.
    lock: tokio::sync::Mutex<()>,
}

/// A stored document.
#[derive(sqlx::FromRow, Debug, Clone)]
pub struct DocRow {
    pub id: String,
    pub title: String,
    pub base_meme_id: Option<String>,
    pub meme_id: Option<String>,
    pub template_id: Option<String>,
    pub revision: i64,
    pub head: i64,
    pub content: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl DocRow {
    pub fn content(&self) -> ApiResult<Content> {
        serde_json::from_str(&self.content)
            .map_err(|e| anyhow::anyhow!("stored document {}: {e}", self.id).into())
    }
}

impl Editor {
    pub fn new(fonts: Arc<fonts::Fonts>, db: SqlitePool) -> Self {
        Self {
            fonts,
            db,
            lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn normalize(&self, content: &mut Content) -> ApiResult<()> {
        compile::normalize(content, &self.fonts).map_err(ApiError::bad_request)
    }

    pub async fn get(&self, id: &str) -> ApiResult<DocRow> {
        sqlx::query_as("SELECT * FROM documents WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| ApiError::not_found("No such document."))
    }

    pub async fn create(
        &self,
        title: &str,
        base_meme_id: Option<&str>,
        template_id: Option<&str>,
        mut content: Content,
    ) -> ApiResult<DocRow> {
        self.normalize(&mut content)?;
        let id = new_id("d");
        let json = serde_json::to_string(&content).map_err(anyhow::Error::from)?;
        let t = now();
        sqlx::query(
            "INSERT INTO documents (id, title, base_meme_id, template_id, revision, head, content, created_at, updated_at) VALUES (?, ?, ?, ?, 1, 1, ?, ?, ?)",
        )
        .bind(&id)
        .bind(title)
        .bind(base_meme_id)
        .bind(template_id)
        .bind(&json)
        .bind(t)
        .bind(t)
        .execute(&self.db)
        .await?;
        sqlx::query(
            "INSERT INTO document_revisions (document_id, revision, content, created_at) VALUES (?, 1, ?, ?)",
        )
        .bind(&id)
        .bind(&json)
        .bind(t)
        .execute(&self.db)
        .await?;
        self.get(&id).await
    }

    /// Applies `change` to the current content as a new revision. `expected` is the client's
    /// revision (`If-Match`); a stale one is a conflict. Changes after an undo discard the
    /// redo branch.
    pub async fn modify<F>(&self, id: &str, expected: Option<i64>, change: F) -> ApiResult<DocRow>
    where
        F: FnOnce(&mut Content) -> ApiResult<()>,
    {
        let _g = self.lock.lock().await;
        let doc = self.get(id).await?;
        check_revision(&doc, expected)?;
        let mut content = doc.content()?;
        change(&mut content)?;
        self.normalize(&mut content)?;
        let json = serde_json::to_string(&content).map_err(anyhow::Error::from)?;
        if json == doc.content {
            return Ok(doc);
        }
        let rev = doc.revision + 1;
        let t = now();
        let mut tx = self.db.begin().await?;
        sqlx::query(
            "DELETE FROM document_revisions WHERE document_id = ? AND (revision >= ? OR revision <= ?)",
        )
        .bind(id)
        .bind(rev)
        .bind(rev - KEEP_REVISIONS)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO document_revisions (document_id, revision, content, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(rev)
        .bind(&json)
        .bind(t)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE documents SET revision = ?, head = ?, content = ?, updated_at = ? WHERE id = ?")
            .bind(rev)
            .bind(rev)
            .bind(&json)
            .bind(t)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.get(id).await
    }

    /// Moves to the previous (`-1`) or next (`+1`) revision.
    pub async fn step(&self, id: &str, expected: Option<i64>, delta: i64) -> ApiResult<DocRow> {
        let _g = self.lock.lock().await;
        let doc = self.get(id).await?;
        check_revision(&doc, expected)?;
        let target = doc.revision + delta;
        let content: Option<String> = sqlx::query_scalar(
            "SELECT content FROM document_revisions WHERE document_id = ? AND revision = ?",
        )
        .bind(id)
        .bind(target)
        .fetch_optional(&self.db)
        .await?;
        let Some(content) = content.filter(|_| target <= doc.head) else {
            return Err(ApiError::conflict(if delta < 0 {
                "Nothing to undo."
            } else {
                "Nothing to redo."
            }));
        };
        sqlx::query("UPDATE documents SET revision = ?, content = ?, updated_at = ? WHERE id = ?")
            .bind(target)
            .bind(&content)
            .bind(now())
            .bind(id)
            .execute(&self.db)
            .await?;
        self.get(id).await
    }

    pub async fn can_undo(&self, doc: &DocRow) -> ApiResult<bool> {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM document_revisions WHERE document_id = ? AND revision = ?",
        )
        .bind(&doc.id)
        .bind(doc.revision - 1)
        .fetch_one(&self.db)
        .await?;
        Ok(n > 0)
    }

    pub async fn set_title(&self, id: &str, title: &str) -> ApiResult<()> {
        sqlx::query("UPDATE documents SET title = ?, updated_at = ? WHERE id = ?")
            .bind(title)
            .bind(now())
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    pub async fn set_meme(&self, id: &str, meme_id: &str) -> ApiResult<()> {
        sqlx::query("UPDATE documents SET meme_id = ?, updated_at = ? WHERE id = ?")
            .bind(meme_id)
            .bind(now())
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    pub async fn set_template(&self, id: &str, template_id: &str) -> ApiResult<()> {
        sqlx::query("UPDATE documents SET template_id = ?, updated_at = ? WHERE id = ?")
            .bind(template_id)
            .bind(now())
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: &str) -> ApiResult<()> {
        let res = sqlx::query("DELETE FROM documents WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?;
        if res.rows_affected() == 0 {
            return Err(ApiError::not_found("No such document."));
        }
        Ok(())
    }

    /// The document saving `meme_id` produced, if any.
    pub async fn produced(&self, meme_id: &str) -> ApiResult<Option<String>> {
        Ok(sqlx::query_scalar("SELECT id FROM documents WHERE meme_id = ?")
            .bind(meme_id)
            .fetch_optional(&self.db)
            .await?)
    }
}

fn check_revision(doc: &DocRow, expected: Option<i64>) -> ApiResult<()> {
    match expected {
        Some(r) if r != doc.revision => Err(ApiError::conflict(format!(
            "The document changed: it is at revision {}, not {r}. Reload it and try again.",
            doc.revision
        ))),
        _ => Ok(()),
    }
}

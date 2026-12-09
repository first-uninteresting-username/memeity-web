//! Export and import (PLAN.md §2): the whole library as one zip — images, metadata, editor
//! documents, templates and assets — importable into another instance.
//!
//! Layout: `memeity.json` (the [`Manifest`]), `library/<folder>/<file>` (the images, as on
//! disk, so an unzipped export is a usable folder tree) and `assets/<file>`. Trashed memes,
//! document history, share links, tokens and settings aren't exported.
//!
//! Import merges into the library: folders and tags are matched by path and name, an image the
//! library already has keeps its metadata (it only gains tags), and every new meme goes
//! through the library's normal import path. Text that was already read isn't read again.

use crate::AppState;
use crate::auth::Authed;
use crate::db::now;
use crate::editor::model::{Content, ImageSource, LayerKind};
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::{Imported, MAX_FILE_BYTES, names, new_id};
use crate::{assets, search, tags};
use axum::Json;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Seek, Write};
use std::path::PathBuf;
use utoipa::ToSchema;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const PROBLEM: &str = "application/problem+json";
const FORMAT: &str = "memeity-export";
const VERSION: u32 = 1;
const MANIFEST: &str = "memeity.json";
const MAX_MANIFEST: u64 = 256 * 1024 * 1024;
/// Largest export accepted by `POST /import`.
pub const MAX_IMPORT_BYTES: usize = 8 * 1024 * 1024 * 1024;

pub fn body_limit() -> DefaultBodyLimit {
    DefaultBodyLimit::max(MAX_IMPORT_BYTES)
}

#[derive(Serialize, Deserialize)]
pub struct Manifest {
    format: String,
    version: u32,
    exported_at: i64,
    folders: Vec<FolderX>,
    tags: Vec<TagX>,
    memes: Vec<MemeX>,
    assets: Vec<AssetX>,
    templates: Vec<TemplateX>,
    documents: Vec<DocumentX>,
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct FolderX {
    id: String,
    /// `/`-separated, relative to the library.
    path: String,
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct TagX {
    id: String,
    name: String,
    color: String,
}

#[derive(Serialize, Deserialize)]
struct MemeX {
    id: String,
    /// Path inside the zip.
    file: String,
    title: String,
    folder_id: Option<String>,
    tags: Vec<String>,
    ocr_text: String,
    ocr_state: String,
    notes: String,
    source_url: Option<String>,
    favorite: bool,
    times_copied: i64,
    created_at: i64,
}

#[derive(Serialize, Deserialize)]
struct AssetX {
    id: String,
    name: String,
    file: String,
}

#[derive(Serialize, Deserialize)]
struct TemplateX {
    id: String,
    name: String,
    content: Content,
}

#[derive(Serialize, Deserialize)]
struct DocumentX {
    id: String,
    title: String,
    base_meme_id: Option<String>,
    meme_id: Option<String>,
    template_id: Option<String>,
    content: Content,
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    anyhow::anyhow!("{e}").into()
}

/// A scratch file next to the database; removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(state: &AppState, what: &str) -> Self {
        Self(state.config.data_dir.join(".memeity").join(format!(
            ".memeity-tmp-{what}-{}",
            hex::encode(rand::random::<[u8; 6]>())
        )))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ---------------------------------------------------------------------------------------
// Export

/// Download the whole library as a zip: every meme that isn't in the trash (as stored, in its
/// folder), its metadata and tags, editor documents, templates and assets. `POST /import`
/// on another instance reads it back.
#[utoipa::path(get, operation_id = "export_library", path = "/export", tag = "transfer",
    responses((status = 200, description = "The export", content_type = "application/zip")))]
pub async fn export(State(state): State<AppState>, _: Authed) -> ApiResult<Response> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();

    let folders: Vec<FolderX> = sqlx::query_as("SELECT id, path FROM folders ORDER BY path")
        .fetch_all(&state.db)
        .await?;
    let tags: Vec<TagX> = sqlx::query_as("SELECT id, name, color FROM tags ORDER BY name")
        .fetch_all(&state.db)
        .await?;
    let tag_rows: Vec<(String, String)> = sqlx::query_as("SELECT meme_id, tag_id FROM meme_tags")
        .fetch_all(&state.db)
        .await?;
    let mut meme_tags: HashMap<String, Vec<String>> = HashMap::new();
    for (m, t) in tag_rows {
        meme_tags.entry(m).or_default().push(t);
    }

    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM memes WHERE trashed_at IS NULL ORDER BY created_at, id")
            .fetch_all(&state.db)
            .await?;
    let mut memes = Vec::with_capacity(ids.len());
    for id in ids {
        let Ok(m) = state.library.meme(&id).await else {
            continue;
        };
        let folder = state.library.folder_path(m.folder_id.as_deref()).await?;
        let file = if folder.is_empty() {
            format!("library/{}", m.file_name)
        } else {
            format!("library/{folder}/{}", m.file_name)
        };
        files.push((file.clone(), state.library.file_path(&m).await?));
        memes.push(MemeX {
            tags: meme_tags.remove(&m.id).unwrap_or_default(),
            id: m.id,
            file,
            title: m.title,
            folder_id: m.folder_id,
            ocr_text: m.ocr_text,
            ocr_state: m.ocr_state,
            notes: m.notes,
            source_url: m.source_url,
            favorite: m.favorite,
            times_copied: m.times_copied,
            created_at: m.created_at,
        });
    }

    let asset_rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, mime FROM assets ORDER BY created_at, id")
            .fetch_all(&state.db)
            .await?;
    let mut assets = Vec::new();
    for (id, name, mime) in asset_rows {
        let file = format!("assets/{id}.{}", names::ext_for_mime(&mime));
        files.push((file.clone(), assets::path(&state, &id).await?));
        assets.push(AssetX { id, name, file });
    }

    let mut templates = Vec::new();
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, content FROM templates ORDER BY name, id")
            .fetch_all(&state.db)
            .await?;
    for (id, name, content) in rows {
        templates.push(TemplateX {
            id,
            name,
            content: serde_json::from_str(&content).map_err(internal)?,
        });
    }

    let mut documents = Vec::new();
    let rows: Vec<crate::editor::DocRow> = sqlx::query_as("SELECT * FROM documents ORDER BY created_at, id")
        .fetch_all(&state.db)
        .await?;
    for d in rows {
        documents.push(DocumentX {
            content: d.content()?,
            id: d.id,
            title: d.title,
            base_meme_id: d.base_meme_id,
            meme_id: d.meme_id,
            template_id: d.template_id,
        });
    }

    let manifest = Manifest {
        format: FORMAT.into(),
        version: VERSION,
        exported_at: now(),
        folders,
        tags,
        memes,
        assets,
        templates,
        documents,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(internal)?;

    // Written to a scratch file (not memory: the library can be large), then streamed. The
    // file is unlinked once open, so it disappears when the download ends.
    let scratch = Scratch::new(&state, "export");
    let path = scratch.0.clone();
    let file = tokio::task::spawn_blocking(move || -> anyhow::Result<std::fs::File> {
        let mut zip = ZipWriter::new(std::fs::File::create_new(&path)?);
        let deflate = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(true);
        // Images are compressed already.
        let stored = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(true);
        zip.start_file(MANIFEST, deflate)?;
        zip.write_all(&json)?;
        for (name, disk) in files {
            // A file moved or deleted meanwhile is left out; a rescan will catch up.
            let Ok(mut f) = std::fs::File::open(&disk) else {
                tracing::warn!("export: can't read {}", disk.display());
                continue;
            };
            zip.start_file(name, stored)?;
            std::io::copy(&mut f, &mut zip)?;
        }
        let mut file = zip.finish()?;
        file.rewind()?;
        Ok(file)
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;
    drop(scratch);

    let date = time::OffsetDateTime::now_utc().date();
    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file));
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("application/zip")),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&format!("attachment; filename=\"memeity-{date}.zip\""))
                    .map_err(internal)?,
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

// ---------------------------------------------------------------------------------------
// Import

/// What an import did.
#[derive(Serialize, ToSchema, Default, Debug)]
pub struct ImportReport {
    /// New memes.
    pub memes_created: u64,
    /// Images the library already had: kept as they were, plus the export's tags.
    pub memes_existing: u64,
    pub folders_created: u64,
    pub tags_created: u64,
    pub assets: u64,
    pub templates: u64,
    pub documents: u64,
    /// Items that couldn't be imported, and why. The rest was imported.
    pub errors: Vec<String>,
}

/// Multipart form for `POST /import`.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ImportForm {
    /// A zip made by `GET /export`.
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
}

type Archive = ZipArchive<std::fs::File>;

/// Reads one entry (at most `limit` bytes) off the async threads, handing the archive back.
async fn read_entry(
    archive: Archive,
    name: String,
    limit: u64,
) -> ApiResult<(Archive, Result<Vec<u8>, String>)> {
    tokio::task::spawn_blocking(move || {
        let mut archive = archive;
        let res = (|| {
            let entry = archive
                .by_name(&name)
                .map_err(|_| format!("{name} is missing from the zip"))?;
            let mut out = Vec::new();
            entry
                .take(limit + 1)
                .read_to_end(&mut out)
                .map_err(|e| format!("{name}: {e}"))?;
            if out.len() as u64 > limit {
                return Err(format!("{name} is too large"));
            }
            Ok(out)
        })();
        (archive, res)
    })
    .await
    .map_err(internal)
}

/// Rewrites meme and asset ids in content from the export's to this instance's.
fn remap(content: &mut Content, memes: &HashMap<String, String>, assets: &HashMap<String, String>) {
    for layer in &mut content.layers {
        match &mut layer.kind {
            LayerKind::Image(img) => match &mut img.source {
                Some(ImageSource::Meme { meme }) => {
                    if let Some(new) = memes.get(meme) {
                        *meme = new.clone();
                    }
                }
                Some(ImageSource::Asset { asset }) => {
                    if let Some(new) = assets.get(asset) {
                        *asset = new.clone();
                    }
                }
                None => {}
            },
            LayerKind::Svg(svg) => {
                for (kind, map) in [("memes", memes), ("assets", assets)] {
                    for (old, new) in map {
                        let from = format!("/api/v1/{kind}/{old}/file");
                        if svg.markup.contains(&from) {
                            svg.markup = svg.markup.replace(&from, &format!("/api/v1/{kind}/{new}/file"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Import an export (`GET /export`) from this or another instance, merging it into the
/// library. Runs to completion before answering: allow about a second per hundred memes.
#[utoipa::path(post, operation_id = "import_library", path = "/import", tag = "transfer",
    request_body(content = ImportForm, content_type = "multipart/form-data"),
    responses((status = 200, body = ImportReport), (status = 400, body = Problem, content_type = PROBLEM)))]
pub async fn import(
    State(state): State<AppState>,
    _: Authed,
    mut form: Multipart,
) -> ApiResult<Json<ImportReport>> {
    // Stream the upload to disk; exports can be larger than memory.
    let scratch = Scratch::new(&state, "import");
    let mut got = false;
    while let Some(mut field) = form
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let mut out = tokio::fs::File::create_new(&scratch.0).await.map_err(internal)?;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ApiError::bad_request(e.body_text()))?
        {
            tokio::io::AsyncWriteExt::write_all(&mut out, &chunk)
                .await
                .map_err(internal)?;
        }
        tokio::io::AsyncWriteExt::flush(&mut out)
            .await
            .map_err(internal)?;
        got = true;
        break;
    }
    if !got {
        return Err(ApiError::bad_request("Send the export as a `file` field."));
    }
    let path = scratch.0.clone();
    let archive = tokio::task::spawn_blocking(move || std::fs::File::open(path).map(ZipArchive::new))
        .await
        .map_err(internal)?
        .map_err(internal)?
        .map_err(|_| ApiError::bad_request("That isn't a zip file."))?;
    let (archive, manifest) = read_entry(archive, MANIFEST.into(), MAX_MANIFEST).await?;
    let manifest: Manifest = manifest
        .map_err(|_| ApiError::bad_request("That zip isn't a memeity export (no memeity.json)."))
        .and_then(|b| {
            serde_json::from_slice(&b)
                .map_err(|e| ApiError::bad_request(format!("memeity.json is damaged: {e}")))
        })?;
    if manifest.format != FORMAT || manifest.version != VERSION {
        return Err(ApiError::bad_request(format!(
            "This export is format {} version {}; this server reads {FORMAT} version {VERSION}.",
            manifest.format, manifest.version
        )));
    }
    let report = run_import(&state, archive, manifest).await?;
    drop(scratch);
    Ok(Json(report))
}

async fn run_import(state: &AppState, mut archive: Archive, m: Manifest) -> ApiResult<ImportReport> {
    let mut report = ImportReport::default();

    // Folders, parents first, matched by path.
    let mut folders: HashMap<String, String> = HashMap::new();
    let mut by_path: Vec<&FolderX> = m.folders.iter().collect();
    by_path.sort_by_key(|f| f.path.matches('/').count());
    for f in by_path {
        let mut parent: Option<String> = None;
        let mut path = String::new();
        let mut failed = false;
        for seg in f.path.split('/').filter(|s| !s.is_empty()) {
            let name = names::sanitize(seg);
            path = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            let existing: Option<String> = sqlx::query_scalar("SELECT id FROM folders WHERE path = ?")
                .bind(&path)
                .fetch_optional(&state.db)
                .await?;
            parent = Some(match existing {
                Some(id) => id,
                None => match state.library.create_folder(parent.as_deref(), seg).await {
                    Ok(id) => {
                        report.folders_created += 1;
                        id
                    }
                    Err(e) => {
                        report.errors.push(format!("Folder {}: {}", f.path, e.detail));
                        failed = true;
                        break;
                    }
                },
            });
        }
        if !failed && let Some(id) = parent {
            folders.insert(f.id.clone(), id);
        }
    }

    // Tags, matched by name.
    let mut tag_ids: HashMap<String, String> = HashMap::new();
    for t in &m.tags {
        let Ok(name) = tags::clean_name(&t.name) else {
            report.errors.push(format!("Tag “{}”: not a valid name", t.name));
            continue;
        };
        let existing: Option<String> =
            sqlx::query_scalar("SELECT id FROM tags WHERE name = ? COLLATE NOCASE")
                .bind(&name)
                .fetch_optional(&state.db)
                .await?;
        let id = match existing {
            Some(id) => id,
            None => {
                let color = tags::clean_color(&t.color).unwrap_or_else(|_| tags::PALETTE[0].to_string());
                let id = new_id("t");
                sqlx::query("INSERT INTO tags (id, name, color, created_at) VALUES (?, ?, ?, ?)")
                    .bind(&id)
                    .bind(&name)
                    .bind(&color)
                    .bind(now())
                    .execute(&state.db)
                    .await?;
                report.tags_created += 1;
                id
            }
        };
        tag_ids.insert(t.id.clone(), id);
    }

    // Memes, through the library's import path (disk and database stay in sync).
    let mut memes: HashMap<String, String> = HashMap::new();
    for x in &m.memes {
        let (a, bytes) = read_entry(archive, x.file.clone(), MAX_FILE_BYTES as u64).await?;
        archive = a;
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => {
                report.errors.push(format!("Meme “{}”: {e}", x.title));
                continue;
            }
        };
        let folder = x
            .folder_id
            .as_ref()
            .and_then(|f| folders.get(f))
            .map(String::as_str);
        let ocr = matches!(x.ocr_state.as_str(), "done" | "manual" | "failed")
            .then_some((x.ocr_text.as_str(), x.ocr_state.as_str()));
        let imported = match state
            .library
            .import(bytes, &x.title, folder, x.source_url.as_deref(), ocr)
            .await
        {
            Ok(i) => i,
            Err(e) => {
                report.errors.push(format!("Meme “{}”: {}", x.title, e.detail));
                continue;
            }
        };
        let id = match imported {
            Imported::Created(id) => {
                report.memes_created += 1;
                sqlx::query(
                    "UPDATE memes SET notes = ?, favorite = ?, times_copied = ?, created_at = ? WHERE id = ?",
                )
                .bind(&x.notes)
                .bind(x.favorite)
                .bind(x.times_copied.max(0))
                .bind(x.created_at)
                .bind(&id)
                .execute(&state.db)
                .await?;
                id
            }
            Imported::Duplicate(id) => {
                report.memes_existing += 1;
                id
            }
        };
        for t in x.tags.iter().filter_map(|t| tag_ids.get(t)) {
            sqlx::query("INSERT OR IGNORE INTO meme_tags (meme_id, tag_id) VALUES (?, ?)")
                .bind(&id)
                .bind(t)
                .execute(&state.db)
                .await?;
        }
        search::reindex(&state.db, &id).await?;
        memes.insert(x.id.clone(), id);
    }

    // Assets.
    let mut asset_ids: HashMap<String, String> = HashMap::new();
    for x in &m.assets {
        let (a, bytes) = read_entry(archive, x.file.clone(), MAX_FILE_BYTES as u64).await?;
        archive = a;
        let stored = match bytes {
            Ok(b) => assets::store(state, &x.name, &b).await.map_err(|e| e.detail),
            Err(e) => Err(e),
        };
        match stored {
            Ok(asset) => {
                report.assets += 1;
                asset_ids.insert(x.id.clone(), asset.id);
            }
            Err(e) => report.errors.push(format!("Asset “{}”: {e}", x.name)),
        }
    }

    // Templates and documents, with ids rewritten to this instance's.
    let mut template_ids: HashMap<String, String> = HashMap::new();
    for x in m.templates {
        let mut content = x.content;
        remap(&mut content, &memes, &asset_ids);
        match crate::templates::import(state, &x.name, content).await {
            Ok(id) => {
                report.templates += 1;
                template_ids.insert(x.id, id);
            }
            Err(e) => report.errors.push(format!("Template “{}”: {}", x.name, e.detail)),
        }
    }
    for x in m.documents {
        let mut content = x.content;
        remap(&mut content, &memes, &asset_ids);
        let base = x.base_meme_id.as_ref().and_then(|b| memes.get(b));
        let template = x.template_id.as_ref().and_then(|t| template_ids.get(t));
        let doc = match state
            .editor
            .create(
                &x.title,
                base.map(String::as_str),
                template.map(String::as_str),
                content,
            )
            .await
        {
            Ok(d) => d,
            Err(e) => {
                report
                    .errors
                    .push(format!("Document “{}”: {}", x.title, e.detail));
                continue;
            }
        };
        report.documents += 1;
        // Keep "this meme was made in the editor" when that meme came along and has no
        // document here yet.
        if let Some(made) = x.meme_id.as_ref().and_then(|m| memes.get(m))
            && state.editor.produced(made).await?.is_none()
        {
            state.editor.set_meme(&doc.id, made).await?;
        }
    }
    Ok(report)
}

//! The library: meme files under `<data>/library/`, mirrored in the database (PLAN.md §4).
//!
//! Every change to files or folders goes through [`Library`], which holds one lock so disk
//! and database change together. Changes made outside the app are picked up by
//! [`Library::rescan`] (on startup, on filesystem events, and periodically).

pub mod names;
mod scan;
pub mod thumbs;

pub use scan::ScanReport;

use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::search;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use tokio::sync::{Mutex, Notify};

/// Uploads larger than this are rejected.
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
/// Prefix of temporary files while writing; rescans ignore them (and all dotfiles).
const TMP_PREFIX: &str = ".memeity-tmp-";

pub struct Library {
    pub root: PathBuf,
    trash: PathBuf,
    thumbs: PathBuf,
    /// Images used by documents that aren't memes (`assets` table).
    pub assets: PathBuf,
    db: SqlitePool,
    lock: Mutex<()>,
    /// Notified when jobs are queued (the worker in `jobs` waits on it).
    pub wake: Notify,
}

/// A meme row as stored.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MemeRow {
    pub id: String,
    pub hash: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub file_name: String,
    pub mime: String,
    pub width: i64,
    pub height: i64,
    pub size: i64,
    pub mtime: i64,
    pub ocr_text: String,
    pub ocr_state: String,
    pub notes: String,
    pub source_url: Option<String>,
    pub favorite: bool,
    pub times_copied: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub trashed_at: Option<i64>,
    pub trash_file: Option<String>,
}

pub enum Imported {
    Created(String),
    /// The same image is already in the library (exact duplicate by hash).
    Duplicate(String),
}

pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", hex::encode(rand::random::<[u8; 8]>()))
}

pub fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Checks the bytes are a supported image; returns (mime, width, height).
pub fn probe(bytes: &[u8]) -> ApiResult<(&'static str, u32, u32)> {
    use image::ImageFormat;
    let format = image::guess_format(bytes).ok();
    let mime = match format {
        Some(ImageFormat::Png) => "image/png",
        Some(ImageFormat::Jpeg) => "image/jpeg",
        Some(ImageFormat::WebP) => "image/webp",
        _ => {
            return Err(ApiError::unsupported(
                "Only PNG, JPEG and WebP images are supported.",
            ));
        }
    };
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ApiError::unsupported("Unreadable image."))?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|_| ApiError::unsupported("Unreadable image."))?;
    Ok((mime, w, h))
}

fn mtime_of(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

impl Library {
    pub async fn open(data_dir: &Path, db: SqlitePool) -> anyhow::Result<Self> {
        let lib = Self {
            root: data_dir.join("library"),
            trash: data_dir.join(".memeity/trash"),
            thumbs: data_dir.join(".memeity/thumbs"),
            assets: data_dir.join(".memeity/assets"),
            db,
            lock: Mutex::new(()),
            wake: Notify::new(),
        };
        for dir in [&lib.root, &lib.trash, &lib.thumbs, &lib.assets] {
            tokio::fs::create_dir_all(dir).await?;
        }
        Ok(lib)
    }

    // -----------------------------------------------------------------------------------
    // Lookups

    pub async fn meme(&self, id: &str) -> ApiResult<MemeRow> {
        sqlx::query_as("SELECT * FROM memes WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| ApiError::not_found("No such meme."))
    }

    pub async fn live_meme(&self, id: &str) -> ApiResult<MemeRow> {
        let m = self.meme(id).await?;
        if m.trashed_at.is_some() {
            return Err(ApiError::not_found("That meme is in the trash."));
        }
        Ok(m)
    }

    /// The folder's path relative to `library/` ("" for the root).
    pub async fn folder_path(&self, id: Option<&str>) -> ApiResult<String> {
        let Some(id) = id else { return Ok(String::new()) };
        sqlx::query_scalar("SELECT path FROM folders WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| ApiError::not_found("No such folder."))
    }

    /// A live meme's file contents, read under the lock so a concurrent move can't get in
    /// the way. `None` if the meme is in the trash or gone.
    pub async fn read_live(&self, id: &str) -> ApiResult<Option<Vec<u8>>> {
        let _g = self.lock.lock().await;
        let m = match self.meme(id).await {
            Ok(m) if m.trashed_at.is_none() => m,
            Ok(_) => return Ok(None),
            Err(e) if e.status == axum::http::StatusCode::NOT_FOUND => return Ok(None),
            Err(e) => return Err(e),
        };
        let path = self.file_path(&m).await?;
        Ok(Some(tokio::fs::read(&path).await.map_err(io)?))
    }

    /// Queues OCR for the meme if its text hasn't been read yet, and wakes the worker.
    pub(crate) async fn queue_ocr(&self, id: Option<&str>) -> ApiResult<()> {
        if crate::jobs::queue_ocr(&self.db, id).await? > 0 {
            self.wake.notify_one();
        }
        Ok(())
    }

    fn dir(&self, folder_path: &str) -> PathBuf {
        if folder_path.is_empty() {
            self.root.clone()
        } else {
            self.root.join(folder_path)
        }
    }

    /// Where a live meme's file is on disk.
    pub async fn file_path(&self, m: &MemeRow) -> ApiResult<PathBuf> {
        if let Some(t) = &m.trash_file {
            return Ok(self.trash.join(t));
        }
        Ok(self
            .dir(&self.folder_path(m.folder_id.as_deref()).await?)
            .join(&m.file_name))
    }

    /// A file name in the folder that no live meme and no file uses (`cat (2).png`, …).
    async fn unique_name(
        &self,
        folder_id: Option<&str>,
        stem: &str,
        ext: &str,
        except: Option<&str>,
    ) -> ApiResult<String> {
        let dir = self.dir(&self.folder_path(folder_id).await?);
        for n in 1.. {
            let name = names::candidate(stem, ext, n);
            let taken: Option<String> = sqlx::query_scalar(
                "SELECT id FROM memes WHERE trashed_at IS NULL AND ifnull(folder_id, '') = ifnull(?, '') AND file_name = ? AND id != ifnull(?, '')",
            )
            .bind(folder_id)
            .bind(&name)
            .bind(except)
            .fetch_optional(&self.db)
            .await?;
            let on_disk = tokio::fs::try_exists(dir.join(&name)).await.unwrap_or(true);
            if taken.is_none() && !on_disk {
                return Ok(name);
            }
        }
        unreachable!()
    }

    // -----------------------------------------------------------------------------------
    // Memes

    /// Adds an image to a folder. `title` defaults to the file name's stem. `ocr` is text
    /// already known for a new meme (`(text, state)`, from an export); without it the image is
    /// queued for OCR.
    pub async fn import(
        &self,
        bytes: Vec<u8>,
        title: &str,
        folder_id: Option<&str>,
        source_url: Option<&str>,
        ocr: Option<(&str, &str)>,
    ) -> ApiResult<Imported> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(ApiError::new(
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                "Images can be at most 25 MiB.",
            ));
        }
        let (mime, width, height) = probe(&bytes)?;
        let hash = hash(&bytes);
        let _g = self.lock.lock().await;

        let existing: Option<(String, Option<i64>, Option<String>)> =
            sqlx::query_as("SELECT id, trashed_at, trash_file FROM memes WHERE hash = ?")
                .bind(&hash)
                .fetch_optional(&self.db)
                .await?;
        if let Some((id, None, _)) = &existing {
            return Ok(Imported::Duplicate(id.clone()));
        }

        let title = title.trim();
        let title = if title.is_empty() { "untitled" } else { title };
        let ext = names::ext_for_mime(mime);
        let name = self
            .unique_name(folder_id, &names::sanitize(title), ext, None)
            .await?;
        let path = self.dir(&self.folder_path(folder_id).await?).join(&name);
        let tmp = path.with_file_name(format!("{TMP_PREFIX}{}", hex::encode(rand::random::<[u8; 6]>())));
        tokio::fs::write(&tmp, &bytes).await.map_err(io)?;
        tokio::fs::rename(&tmp, &path).await.map_err(io)?;
        let mtime = mtime_of(&tokio::fs::metadata(&path).await.map_err(io)?);
        let t = now();

        let id = match existing {
            // Uploading something that's in the trash brings it back, with its metadata.
            Some((id, Some(_), trash_file)) => {
                sqlx::query("UPDATE memes SET title = ?, folder_id = ?, file_name = ?, mtime = ?, trashed_at = NULL, trash_file = NULL, updated_at = ? WHERE id = ?")
                    .bind(title).bind(folder_id).bind(&name).bind(mtime).bind(t).bind(&id)
                    .execute(&self.db).await?;
                if let Some(f) = trash_file {
                    let _ = tokio::fs::remove_file(self.trash.join(f)).await;
                }
                id
            }
            _ => {
                let id = new_id("m");
                sqlx::query(
                    "INSERT INTO memes (id, hash, title, folder_id, file_name, mime, width, height, size, mtime, source_url, ocr_text, ocr_state, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&id).bind(&hash).bind(title).bind(folder_id).bind(&name).bind(mime)
                .bind(width as i64).bind(height as i64).bind(bytes.len() as i64).bind(mtime).bind(source_url)
                .bind(ocr.map_or("", |o| o.0)).bind(ocr.map_or("pending", |o| o.1)).bind(t).bind(t)
                .execute(&self.db).await?;
                id
            }
        };
        search::reindex(&self.db, &id).await?;
        self.queue_ocr(Some(&id)).await?;
        Ok(Imported::Created(id))
    }

    /// Renames and/or moves a live meme; the file on disk follows.
    pub async fn relocate(
        &self,
        id: &str,
        title: Option<&str>,
        folder: Option<Option<&str>>,
    ) -> ApiResult<()> {
        let _g = self.lock.lock().await;
        let m = self.live_meme(id).await?;
        let title = title.map(str::trim).unwrap_or(&m.title).to_string();
        if title.is_empty() {
            return Err(ApiError::bad_request("The title can't be empty."));
        }
        let folder_id = folder.unwrap_or(m.folder_id.as_deref()).map(str::to_string);
        if title == m.title && folder_id == m.folder_id {
            return Ok(());
        }
        let (_, ext) = names::split(&m.file_name);
        let from = self.file_path(&m).await?;
        let name = if names::sanitize(&title) == names::sanitize(&m.title) && folder_id == m.folder_id {
            m.file_name.clone()
        } else {
            self.unique_name(folder_id.as_deref(), &names::sanitize(&title), &ext, Some(id))
                .await?
        };
        let to = self
            .dir(&self.folder_path(folder_id.as_deref()).await?)
            .join(&name);
        if from != to {
            tokio::fs::rename(&from, &to).await.map_err(io)?;
        }
        let res = sqlx::query(
            "UPDATE memes SET title = ?, folder_id = ?, file_name = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&title)
        .bind(&folder_id)
        .bind(&name)
        .bind(now())
        .bind(id)
        .execute(&self.db)
        .await;
        if let Err(e) = res {
            let _ = tokio::fs::rename(&to, &from).await;
            return Err(e.into());
        }
        search::reindex(&self.db, id).await?;
        Ok(())
    }

    /// Moves a meme's file to `.memeity/trash/`.
    pub async fn trash(&self, id: &str) -> ApiResult<()> {
        let _g = self.lock.lock().await;
        self.trash_locked(id).await
    }

    async fn trash_locked(&self, id: &str) -> ApiResult<()> {
        let m = self.live_meme(id).await?;
        let from = self.file_path(&m).await?;
        let (_, ext) = names::split(&m.file_name);
        let trash_file = format!("{}.{ext}", m.id);
        tokio::fs::rename(&from, self.trash.join(&trash_file))
            .await
            .map_err(io)?;
        sqlx::query("UPDATE memes SET trashed_at = ?, trash_file = ? WHERE id = ?")
            .bind(now())
            .bind(&trash_file)
            .bind(id)
            .execute(&self.db)
            .await?;
        search::reindex(&self.db, id).await?;
        Ok(())
    }

    /// Puts a trashed meme back in its folder (or the root if the folder is gone).
    pub async fn restore(&self, id: &str) -> ApiResult<()> {
        let _g = self.lock.lock().await;
        let m = self.meme(id).await?;
        if m.trashed_at.is_none() {
            return Err(ApiError::conflict("That meme isn't in the trash."));
        }
        let Some(trash_file) = &m.trash_file else {
            return Err(ApiError::conflict(
                "The file was deleted outside memeity, so it can't be restored. Upload it again to bring the meme back.",
            ));
        };
        let folder_id = match &m.folder_id {
            Some(f) if self.folder_path(Some(f)).await.is_ok() => Some(f.clone()),
            _ => None,
        };
        let (_, ext) = names::split(&m.file_name);
        let name = self
            .unique_name(folder_id.as_deref(), &names::sanitize(&m.title), &ext, None)
            .await?;
        let to = self
            .dir(&self.folder_path(folder_id.as_deref()).await?)
            .join(&name);
        tokio::fs::rename(self.trash.join(trash_file), &to)
            .await
            .map_err(io)?;
        sqlx::query("UPDATE memes SET trashed_at = NULL, trash_file = NULL, folder_id = ?, file_name = ?, updated_at = ? WHERE id = ?")
            .bind(&folder_id).bind(&name).bind(now()).bind(id).execute(&self.db).await?;
        search::reindex(&self.db, id).await?;
        self.queue_ocr(Some(id)).await?;
        Ok(())
    }

    /// Deletes a trashed meme for good: file, thumbnails, metadata.
    pub async fn purge(&self, id: &str) -> ApiResult<()> {
        let _g = self.lock.lock().await;
        let m = self.meme(id).await?;
        if m.trashed_at.is_none() {
            return Err(ApiError::conflict("Move the meme to the trash first."));
        }
        self.purge_locked(&m).await
    }

    async fn purge_locked(&self, m: &MemeRow) -> ApiResult<()> {
        if let Some(f) = &m.trash_file {
            let _ = tokio::fs::remove_file(self.trash.join(f)).await;
        }
        thumbs::remove(&self.thumbs, &m.hash).await;
        sqlx::query("DELETE FROM memes WHERE id = ?")
            .bind(&m.id)
            .execute(&self.db)
            .await?;
        search::reindex(&self.db, &m.id).await?;
        Ok(())
    }

    /// Purges memes trashed before `older_than` (Unix seconds); all of them if `None`.
    pub async fn purge_trash(&self, older_than: Option<i64>) -> ApiResult<u64> {
        let _g = self.lock.lock().await;
        let rows: Vec<MemeRow> =
            sqlx::query_as("SELECT * FROM memes WHERE trashed_at IS NOT NULL AND trashed_at < ?")
                .bind(older_than.unwrap_or(i64::MAX))
                .fetch_all(&self.db)
                .await?;
        for m in &rows {
            self.purge_locked(m).await?;
        }
        Ok(rows.len() as u64)
    }

    /// Replaces the file of a meme that the editor produced (saving a document again). Only
    /// for memes a document made: originals are never rewritten (CLAUDE.md). Its text is read
    /// again unless it was corrected by hand.
    pub async fn replace_edit(&self, id: &str, bytes: Vec<u8>) -> ApiResult<()> {
        let (mime, width, height) = probe(&bytes)?;
        let hash = hash(&bytes);
        {
            let _g = self.lock.lock().await;
            let m = self.live_meme(id).await?;
            if m.hash == hash {
                return Ok(());
            }
            let other: Option<String> = sqlx::query_scalar("SELECT id FROM memes WHERE hash = ? AND id != ?")
                .bind(&hash)
                .bind(id)
                .fetch_optional(&self.db)
                .await?;
            if other.is_some() {
                return Err(ApiError::conflict("Another meme already has exactly this image."));
            }
            if mime != m.mime {
                return Err(ApiError::conflict(
                    "The new image has a different format than the saved one.",
                ));
            }
            let path = self.file_path(&m).await?;
            let tmp = path.with_file_name(format!("{TMP_PREFIX}{}", hex::encode(rand::random::<[u8; 6]>())));
            tokio::fs::write(&tmp, &bytes).await.map_err(io)?;
            tokio::fs::rename(&tmp, &path).await.map_err(io)?;
            let mtime = mtime_of(&tokio::fs::metadata(&path).await.map_err(io)?);
            sqlx::query(
                "UPDATE memes SET hash = ?, width = ?, height = ?, size = ?, mtime = ?, updated_at = ?,
                 ocr_state = CASE WHEN ocr_state = 'manual' THEN 'manual' ELSE 'pending' END WHERE id = ?",
            )
            .bind(&hash)
            .bind(width as i64)
            .bind(height as i64)
            .bind(bytes.len() as i64)
            .bind(mtime)
            .bind(now())
            .bind(id)
            .execute(&self.db)
            .await?;
            thumbs::remove(&self.thumbs, &m.hash).await;
        }
        self.queue_ocr(Some(id)).await
    }

    pub async fn thumbnail(&self, m: &MemeRow, width: u32) -> ApiResult<(Vec<u8>, &'static str)> {
        let path = self.file_path(m).await?;
        thumbs::get(&self.thumbs, &path, &m.hash, width).await
    }

    // -----------------------------------------------------------------------------------
    // Folders

    pub async fn create_folder(&self, parent_id: Option<&str>, name: &str) -> ApiResult<String> {
        let _g = self.lock.lock().await;
        let name = names::sanitize(name);
        let parent = self.folder_path(parent_id).await?;
        let path = if parent.is_empty() {
            name
        } else {
            format!("{parent}/{name}")
        };
        if self.folder_id_by_path(&path).await?.is_some() {
            return Err(ApiError::conflict("A folder with that name already exists here."));
        }
        tokio::fs::create_dir_all(self.dir(&path)).await.map_err(io)?;
        let id = new_id("f");
        sqlx::query("INSERT INTO folders (id, path, created_at) VALUES (?, ?, ?)")
            .bind(&id)
            .bind(&path)
            .bind(now())
            .execute(&self.db)
            .await?;
        Ok(id)
    }

    async fn folder_id_by_path(&self, path: &str) -> ApiResult<Option<String>> {
        Ok(sqlx::query_scalar("SELECT id FROM folders WHERE path = ?")
            .bind(path)
            .fetch_optional(&self.db)
            .await?)
    }

    /// Renames and/or moves a folder (with everything in it).
    pub async fn update_folder(
        &self,
        id: &str,
        name: Option<&str>,
        parent: Option<Option<&str>>,
    ) -> ApiResult<()> {
        let _g = self.lock.lock().await;
        let old = self.folder_path(Some(id)).await?;
        let (old_parent, old_name) = old.rsplit_once('/').unwrap_or(("", &old));
        let name = name.map(names::sanitize).unwrap_or_else(|| old_name.to_string());
        let parent_path = match parent {
            Some(p) => self.folder_path(p).await?,
            None => old_parent.to_string(),
        };
        if parent_path == old || parent_path.starts_with(&format!("{old}/")) {
            return Err(ApiError::bad_request("A folder can't be moved into itself."));
        }
        let new = if parent_path.is_empty() {
            name
        } else {
            format!("{parent_path}/{name}")
        };
        if new == old {
            return Ok(());
        }
        if self.folder_id_by_path(&new).await?.is_some()
            || tokio::fs::try_exists(self.dir(&new)).await.unwrap_or(true)
        {
            return Err(ApiError::conflict(
                "A folder with that name already exists there.",
            ));
        }
        tokio::fs::rename(self.dir(&old), self.dir(&new))
            .await
            .map_err(io)?;
        sqlx::query(
            "UPDATE folders SET path = ? || substr(path, ?) WHERE path = ? OR path LIKE ? ESCAPE '\\'",
        )
        .bind(&new)
        .bind(old.len() as i64 + 1)
        .bind(&old)
        .bind(format!(
            "{}/%",
            old.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
        ))
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Deletes a folder. Non-empty folders need `recursive`: their memes go to the trash.
    pub async fn delete_folder(&self, id: &str, recursive: bool) -> ApiResult<u64> {
        let _g = self.lock.lock().await;
        let path = self.folder_path(Some(id)).await?;
        let like = format!(
            "{}/%",
            path.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
        );
        let folder_ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM folders WHERE path = ? OR path LIKE ? ESCAPE '\\' ORDER BY length(path) DESC",
        )
        .bind(&path)
        .bind(&like)
        .fetch_all(&self.db)
        .await?;
        let mut meme_ids = Vec::new();
        for f in &folder_ids {
            let ids: Vec<String> =
                sqlx::query_scalar("SELECT id FROM memes WHERE folder_id = ? AND trashed_at IS NULL")
                    .bind(f)
                    .fetch_all(&self.db)
                    .await?;
            meme_ids.extend(ids);
        }
        if !recursive && (folder_ids.len() > 1 || !meme_ids.is_empty()) {
            return Err(ApiError::conflict(
                "The folder isn't empty. Pass recursive=true to move its memes to the trash.",
            ));
        }
        // Refuse before changing anything if the tree has files memeity doesn't manage.
        let dir = self.dir(&path);
        let managed = meme_ids.len();
        let on_disk = tokio::task::spawn_blocking(move || count_files(&dir))
            .await
            .map_err(|e| ApiError::from(anyhow::anyhow!(e)))?;
        if on_disk > managed {
            return Err(ApiError::conflict(
                "The folder contains files memeity doesn't manage. Move or delete them first.",
            ));
        }
        for m in &meme_ids {
            self.trash_locked(m).await?;
        }
        for f in &folder_ids {
            sqlx::query("UPDATE memes SET folder_id = NULL WHERE folder_id = ?")
                .bind(f)
                .execute(&self.db)
                .await?;
            sqlx::query("DELETE FROM folders WHERE id = ?")
                .bind(f)
                .execute(&self.db)
                .await?;
        }
        tokio::fs::remove_dir_all(self.dir(&path)).await.map_err(io)?;
        Ok(meme_ids.len() as u64)
    }
}

fn count_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => count_files(&e.path()),
            Ok(_) => 1,
            Err(_) => 1,
        })
        .sum()
}

fn io(e: std::io::Error) -> ApiError {
    ApiError::from(anyhow::Error::from(e).context("filesystem"))
}

//! Reconciling the database with changes made to `library/` outside the app.
//!
//! Matching is by content hash: a moved or renamed file keeps its meme (tags, OCR text,
//! documents); a new file becomes a new meme; a file that disappeared sends its meme to the
//! trash (without a file, so it can only come back if the same image reappears).

use super::{Library, MemeRow, TMP_PREFIX, hash, mtime_of, names, new_id, probe};
use crate::db::now;
use crate::error::{ApiError, ApiResult};
use crate::search;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use utoipa::ToSchema;

/// What a rescan changed.
#[derive(Debug, Default, Serialize, ToSchema, PartialEq)]
pub struct ScanReport {
    /// New files that became memes.
    pub added: u64,
    /// Memes whose file was moved or renamed.
    pub moved: u64,
    /// Memes whose file disappeared (now in the trash).
    pub missing: u64,
    /// Trashed memes whose file reappeared.
    pub restored: u64,
    /// Folders created or removed to match the directories.
    pub folders_changed: u64,
    /// Files skipped: duplicates of another meme, or not a supported image.
    pub skipped: u64,
}

struct DiskFile {
    dir: String,
    name: String,
    size: i64,
    mtime: i64,
}

/// Walks `root`, skipping dotfiles and symlinks. Returns (dirs, files), dirs relative to root.
fn walk(root: &Path) -> (Vec<String>, Vec<DiskFile>) {
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    let mut stack = vec![String::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(if rel.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&rel)
        }) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if meta.is_dir() {
                dirs.push(child.clone());
                stack.push(child);
            } else if meta.is_file() {
                files.push(DiskFile {
                    dir: rel.clone(),
                    name,
                    size: meta.len() as i64,
                    mtime: mtime_of(&meta),
                });
            }
        }
    }
    (dirs, files)
}

impl Library {
    pub async fn rescan(&self) -> ApiResult<ScanReport> {
        let _g = self.lock.lock().await;
        let mut report = ScanReport::default();
        let root = self.root.clone();
        let (dirs, files) = tokio::task::spawn_blocking(move || walk(&root))
            .await
            .map_err(|e| ApiError::from(anyhow::anyhow!(e)))?;

        // Folders: one row per directory.
        let mut folders: HashMap<String, String> =
            sqlx::query_as::<_, (String, String)>("SELECT path, id FROM folders")
                .fetch_all(&self.db)
                .await?
                .into_iter()
                .collect();
        for d in &dirs {
            if !folders.contains_key(d) {
                let id = new_id("f");
                sqlx::query("INSERT INTO folders (id, path, created_at) VALUES (?, ?, ?)")
                    .bind(&id)
                    .bind(d)
                    .bind(now())
                    .execute(&self.db)
                    .await?;
                folders.insert(d.clone(), id);
                report.folders_changed += 1;
            }
        }
        let path_of: HashMap<String, String> =
            folders.iter().map(|(p, id)| (id.clone(), p.clone())).collect();
        let folder_of = |dir: &str| {
            if dir.is_empty() {
                None
            } else {
                folders.get(dir).cloned()
            }
        };

        // Memes: live ones by location, all by hash.
        let rows: Vec<MemeRow> = sqlx::query_as("SELECT * FROM memes").fetch_all(&self.db).await?;
        let location = |m: &MemeRow| {
            (
                m.folder_id
                    .as_ref()
                    .and_then(|f| path_of.get(f).cloned())
                    .unwrap_or_default(),
                m.file_name.clone(),
            )
        };
        let live_at: HashMap<(String, String), &MemeRow> = rows
            .iter()
            .filter(|m| m.trashed_at.is_none())
            .map(|m| (location(m), m))
            .collect();
        let by_hash: HashMap<&str, &MemeRow> = rows.iter().map(|m| (m.hash.as_str(), m)).collect();
        let on_disk: HashSet<(String, String)> =
            files.iter().map(|f| (f.dir.clone(), f.name.clone())).collect();
        let mut seen: HashSet<String> = HashSet::new();
        let mut touched: Vec<String> = Vec::new();
        // Hashes of files that became new memes in this scan (later copies are duplicates).
        let mut added: HashSet<String> = HashSet::new();

        for f in &files {
            let key = (f.dir.clone(), f.name.clone());
            if let Some(m) = live_at.get(&key)
                && m.size == f.size
                && m.mtime == f.mtime
            {
                seen.insert(m.id.clone());
                continue;
            }
            let (stem, ext) = names::split(&f.name);
            if f.name.starts_with(TMP_PREFIX) || names::format_for_ext(&ext).is_none() {
                report.skipped += 1;
                continue;
            }
            let full = self.root.join(&f.dir).join(&f.name);
            let Ok(bytes) = tokio::fs::read(&full).await else {
                continue;
            };
            let Ok((mime, width, height)) = probe(&bytes) else {
                report.skipped += 1;
                continue;
            };
            let h = hash(&bytes);
            if added.contains(&h) {
                report.skipped += 1;
                continue;
            }
            let folder_id = folder_of(&f.dir);
            let t = now();
            // The file at this path now holds different content: its old meme lost its file.
            if let Some(old) = live_at.get(&key)
                && old.hash != h
                && seen.insert(old.id.clone())
            {
                self.mark_missing(&old.id).await?;
                touched.push(old.id.clone());
                report.missing += 1;
            }
            match by_hash.get(h.as_str()) {
                // Same file, only touched.
                Some(m) if m.trashed_at.is_none() && location(m) == key => {
                    sqlx::query("UPDATE memes SET size = ?, mtime = ? WHERE id = ?")
                        .bind(f.size)
                        .bind(f.mtime)
                        .bind(&m.id)
                        .execute(&self.db)
                        .await?;
                    seen.insert(m.id.clone());
                }
                // Another copy of a meme whose file is still where it was: a duplicate.
                Some(m)
                    if m.trashed_at.is_none() && on_disk.contains(&location(m)) || seen.contains(&m.id) =>
                {
                    report.skipped += 1;
                }
                // Moved or renamed outside the app.
                Some(m) if m.trashed_at.is_none() => {
                    let title = if m.file_name == f.name {
                        m.title.clone()
                    } else {
                        stem.to_string()
                    };
                    sqlx::query("UPDATE memes SET folder_id = ?, file_name = ?, title = ?, size = ?, mtime = ?, updated_at = ? WHERE id = ?")
                        .bind(&folder_id).bind(&f.name).bind(&title).bind(f.size).bind(f.mtime).bind(t).bind(&m.id)
                        .execute(&self.db).await?;
                    seen.insert(m.id.clone());
                    touched.push(m.id.clone());
                    report.moved += 1;
                }
                // A trashed meme's image is back.
                Some(m) => {
                    if let Some(tf) = &m.trash_file {
                        let _ = tokio::fs::remove_file(self.trash.join(tf)).await;
                    }
                    sqlx::query("UPDATE memes SET folder_id = ?, file_name = ?, title = ?, size = ?, mtime = ?, trashed_at = NULL, trash_file = NULL, updated_at = ? WHERE id = ?")
                        .bind(&folder_id).bind(&f.name).bind(stem).bind(f.size).bind(f.mtime).bind(t).bind(&m.id)
                        .execute(&self.db).await?;
                    seen.insert(m.id.clone());
                    touched.push(m.id.clone());
                    report.restored += 1;
                }
                None => {
                    let id = new_id("m");
                    sqlx::query(
                        "INSERT INTO memes (id, hash, title, folder_id, file_name, mime, width, height, size, mtime, created_at, updated_at)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    )
                    .bind(&id).bind(&h).bind(stem).bind(&folder_id).bind(&f.name).bind(mime)
                    .bind(width as i64).bind(height as i64).bind(f.size).bind(f.mtime).bind(t).bind(t)
                    .execute(&self.db).await?;
                    seen.insert(id.clone());
                    touched.push(id);
                    added.insert(h);
                    report.added += 1;
                }
            }
        }

        for m in rows
            .iter()
            .filter(|m| m.trashed_at.is_none() && !seen.contains(&m.id))
        {
            self.mark_missing(&m.id).await?;
            touched.push(m.id.clone());
            report.missing += 1;
        }

        // Folders whose directory is gone.
        let dir_set: HashSet<&String> = dirs.iter().collect();
        for (path, id) in &folders {
            if !dir_set.contains(path) {
                sqlx::query("UPDATE memes SET folder_id = NULL WHERE folder_id = ?")
                    .bind(id)
                    .execute(&self.db)
                    .await?;
                sqlx::query("DELETE FROM folders WHERE id = ?")
                    .bind(id)
                    .execute(&self.db)
                    .await?;
                report.folders_changed += 1;
            }
        }

        for id in &touched {
            search::reindex(&self.db, id).await?;
        }
        if report.added + report.restored > 0 {
            self.queue_ocr(None).await?;
        }
        if report != ScanReport::default() {
            tracing::info!(?report, "library rescanned");
        }
        Ok(report)
    }

    /// The file is gone: trash the meme without a file.
    async fn mark_missing(&self, id: &str) -> ApiResult<()> {
        sqlx::query("UPDATE memes SET trashed_at = ?, trash_file = NULL WHERE id = ?")
            .bind(now())
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Rescans on startup, after filesystem events (debounced), and every 10 minutes.
    pub fn watch(self: std::sync::Arc<Self>) {
        use notify::{RecursiveMode, Watcher};
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.is_ok_and(|e| !e.kind.is_access()) {
                let _ = tx.send(());
            }
        });
        let watcher = match watcher {
            Ok(mut w) => match w.watch(&self.root, RecursiveMode::Recursive) {
                Ok(()) => Some(w),
                Err(e) => {
                    tracing::warn!("can't watch the library folder ({e}); relying on periodic rescans");
                    None
                }
            },
            Err(e) => {
                tracing::warn!("no filesystem watcher ({e}); relying on periodic rescans");
                None
            }
        };
        tokio::spawn(async move {
            let _watcher = watcher;
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(600));
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    Some(()) = rx.recv() => {
                        // Debounce bursts (a copy of many files, our own writes).
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        while rx.try_recv().is_ok() {}
                    }
                }
                if let Err(e) = self.rescan().await {
                    tracing::error!("rescan failed: {}", e.detail);
                }
            }
        });
    }
}

//! Search (PLAN.md §2): title + tags + OCR text + notes in an FTS5 trigram index.
//!
//! Query syntax: words and "quoted phrases" must all match (as substrings, case-insensitive);
//! `#tag` filters by tag name. Words shorter than 3 characters fall back to `LIKE`, since
//! trigrams need 3.

use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Rebuilds the index row for one meme (removes it if the meme is gone or trashed).
pub async fn reindex(db: &SqlitePool, id: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM memes_fts WHERE meme_id = ?")
        .bind(id)
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO memes_fts (meme_id, title, tags, ocr_text, notes)
         SELECT m.id, m.title,
                ifnull((SELECT group_concat(t.name, ' ') FROM meme_tags mt JOIN tags t ON t.id = mt.tag_id WHERE mt.meme_id = m.id), ''),
                m.ocr_text, m.notes
         FROM memes m WHERE m.id = ? AND m.trashed_at IS NULL",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Reindexes every meme with the tag (after a tag rename).
pub async fn reindex_tag(db: &SqlitePool, tag_id: &str) -> sqlx::Result<()> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT meme_id FROM meme_tags WHERE tag_id = ?")
        .bind(tag_id)
        .fetch_all(db)
        .await?;
    for id in ids {
        reindex(db, &id).await?;
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub terms: Vec<String>,
    pub tags: Vec<String>,
}

pub fn parse(q: &str) -> Query {
    let mut out = Query::default();
    let mut rest = q.trim();
    while !rest.is_empty() {
        let token;
        if let Some(after) = rest.strip_prefix('"') {
            let end = after.find('"').unwrap_or(after.len());
            token = after[..end].trim().to_string();
            rest = after.get(end + 1..).unwrap_or("");
            if !token.is_empty() {
                out.terms.push(token);
            }
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            token = rest[..end].to_string();
            rest = &rest[end..];
            match token.strip_prefix('#') {
                Some(tag) if !tag.is_empty() => out.tags.push(tag.to_string()),
                _ => out.terms.push(token),
            }
        }
        rest = rest.trim_start();
    }
    out
}

/// Adds `AND …` conditions for the text terms. Returns true if the FTS table is used (so
/// the caller can order by `bm25`).
pub fn push_conditions(qb: &mut QueryBuilder<Sqlite>, query: &Query) -> bool {
    let (long, short): (Vec<&String>, Vec<&String>) =
        query.terms.iter().partition(|t| t.chars().count() >= 3);
    if !long.is_empty() {
        let fts = long
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        qb.push(" AND memes_fts MATCH ").push_bind(fts);
    }
    for t in short {
        let like = format!(
            "%{}%",
            t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
        );
        qb.push(" AND (m.title || ' ' || m.ocr_text || ' ' || m.notes) LIKE ")
            .push_bind(like)
            .push(" ESCAPE '\\'");
    }
    for tag in &query.tags {
        qb.push(" AND EXISTS (SELECT 1 FROM meme_tags mt JOIN tags t ON t.id = mt.tag_id WHERE mt.meme_id = m.id AND t.name = ")
            .push_bind(tag.clone())
            .push(" COLLATE NOCASE)");
    }
    !long.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_terms_phrases_and_tags() {
        assert_eq!(
            parse(r#"  drake "too slow"  #reaction #Work hi  "#),
            Query {
                terms: vec!["drake".into(), "too slow".into(), "hi".into()],
                tags: vec!["reaction".into(), "Work".into()]
            }
        );
        assert_eq!(
            parse(r#""unterminated phrase"#).terms,
            vec!["unterminated phrase"]
        );
        assert_eq!(parse("# alone").terms, vec!["#", "alone"]);
        assert_eq!(parse(""), Query::default());
    }
}

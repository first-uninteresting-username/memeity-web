//! Opaque list cursors (PLAN.md §5: lists use cursor pagination). A cursor encodes an offset.

use crate::error::{ApiError, ApiResult};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The offset in `cursor` (0 without one).
pub fn decode(cursor: Option<&str>) -> ApiResult<i64> {
    match decode_seeded(cursor)? {
        (offset, None) => Ok(offset),
        _ => Err(ApiError::bad_request("Invalid cursor.")),
    }
}

/// The offset and, for a shuffled list, the shuffle's seed in `cursor` (`(0, None)` without
/// one).
pub fn decode_seeded(cursor: Option<&str>) -> ApiResult<(i64, Option<u64>)> {
    let Some(c) = cursor else { return Ok((0, None)) };
    let invalid = || ApiError::bad_request("Invalid cursor.");
    let text = URL_SAFE_NO_PAD
        .decode(c)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or_else(invalid)?;
    let rest = text.strip_prefix("o:").ok_or_else(invalid)?;
    let (offset, seed) = match rest.split_once(":s:") {
        Some((o, s)) => (o, Some(s.parse::<u64>().map_err(|_| invalid())?)),
        None => (rest, None),
    };
    let offset = offset
        .parse::<i64>()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(invalid)?;
    Ok((offset, seed))
}

/// The cursor of the page after `offset`, if there is one.
pub fn next(offset: i64, limit: i64, total: i64) -> Option<String> {
    next_seeded(offset, limit, total, None)
}

/// Like [`next`], keeping a shuffle's seed so the next page continues the same order.
pub fn next_seeded(offset: i64, limit: i64, total: i64, seed: Option<u64>) -> Option<String> {
    (offset + limit < total).then(|| {
        let mut c = format!("o:{}", offset + limit);
        if let Some(s) = seed {
            c.push_str(&format!(":s:{s}"));
        }
        URL_SAFE_NO_PAD.encode(c)
    })
}

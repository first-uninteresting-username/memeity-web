//! Opaque list cursors (PLAN.md §5: lists use cursor pagination). A cursor encodes an offset.

use crate::error::{ApiError, ApiResult};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The offset in `cursor` (0 without one).
pub fn decode(cursor: Option<&str>) -> ApiResult<i64> {
    let Some(c) = cursor else { return Ok(0) };
    URL_SAFE_NO_PAD
        .decode(c)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.strip_prefix("o:").and_then(|n| n.parse::<i64>().ok()))
        .filter(|n| *n >= 0)
        .ok_or_else(|| ApiError::bad_request("Invalid cursor."))
}

/// The cursor of the page after `offset`, if there is one.
pub fn next(offset: i64, limit: i64, total: i64) -> Option<String> {
    (offset + limit < total).then(|| URL_SAFE_NO_PAD.encode(format!("o:{}", offset + limit)))
}

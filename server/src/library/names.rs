//! Turning titles into safe file and folder names, and back.

/// Longest file stem / folder name we create, in characters.
const MAX_NAME: usize = 120;

/// A file or folder name that is safe on Linux, macOS and Windows (the library folder may be
/// synced elsewhere): no path separators, control or reserved characters, no leading dots,
/// no trailing dots or spaces. Never empty.
pub fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' '])
        .trim();
    let short: String = trimmed.chars().take(MAX_NAME).collect();
    let short = short.trim_end_matches(['.', ' ']).to_string();
    if short.is_empty() {
        "untitled".into()
    } else {
        short
    }
}

/// `stem.ext`, or `stem (n).ext` for the n-th candidate (n ≥ 2).
pub fn candidate(stem: &str, ext: &str, n: u32) -> String {
    if n <= 1 {
        format!("{stem}.{ext}")
    } else {
        format!("{stem} ({n}).{ext}")
    }
}

/// Splits `name.ext` into (stem, ext). The extension is lowercased.
pub fn split(file_name: &str) -> (&str, String) {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext.to_ascii_lowercase()),
        _ => (file_name, String::new()),
    }
}

/// Supported image types: (mime, canonical extension).
pub fn format_for_ext(ext: &str) -> Option<(&'static str, &'static str)> {
    match ext {
        "png" => Some(("image/png", "png")),
        "jpg" | "jpeg" => Some(("image/jpeg", "jpg")),
        "webp" => Some(("image/webp", "webp")),
        _ => None,
    }
}

pub fn ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        _ => "webp",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes() {
        assert_eq!(sanitize("this is fine"), "this is fine");
        assert_eq!(sanitize("../../etc/passwd"), "etc passwd");
        assert_eq!(sanitize("a/b\\c:d*e?f\"g<h>i|j"), "a b c d e f g h i j");
        assert_eq!(sanitize("  ...hidden.  "), "hidden");
        assert_eq!(sanitize("tab\there\nnewline"), "tab here newline");
        assert_eq!(sanitize(""), "untitled");
        assert_eq!(sanitize("..."), "untitled");
        assert_eq!(sanitize(&"x".repeat(300)).chars().count(), MAX_NAME);
        assert_eq!(sanitize("ünïcödé 🤣"), "ünïcödé 🤣");
    }

    #[test]
    fn candidates_and_split() {
        assert_eq!(candidate("cat", "png", 1), "cat.png");
        assert_eq!(candidate("cat", "png", 3), "cat (3).png");
        assert_eq!(split("Cat.PNG"), ("Cat", "png".to_string()));
        assert_eq!(split(".hidden"), (".hidden", String::new()));
        assert_eq!(split("a.b.jpg"), ("a.b", "jpg".to_string()));
    }
}

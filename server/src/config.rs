//! Configuration from environment variables (PLAN.md §7).

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    /// `MEMEITY_DATA`: the data volume (library/ and .memeity/). Default `./data`.
    pub data_dir: PathBuf,
    /// `MEMEITY_WEB`: the built SPA to serve. Default `./web/build`.
    pub web_dir: PathBuf,
    /// `MEMEITY_PASSWORD`: sets (or resets) the password at startup. Without it, the first
    /// visitor sets one through `POST /api/v1/auth/setup`.
    pub password: Option<String>,
    /// `MEMEITY_PUBLIC_URL`: the public base URL, for share links and the PWA.
    pub public_url: Option<String>,
    /// `PORT`. Default 8080.
    pub port: u16,
    /// `MEMEITY_MODELS`: the folder with the OCR models (`ocr::MODEL_FILES`). Default
    /// `./models` (fetch them with `scripts/fetch-models.sh`).
    pub models_dir: PathBuf,
    /// `MEMEITY_FONTS`: the bundled fonts (`Anton-Regular.ttf`, `NotoEmoji.ttf`). Default
    /// `./assets/fonts`.
    pub fonts_dir: PathBuf,
    /// `MEMEITY_OCR_THREADS`: CPU threads for OCR. Default 1, so OCR doesn't starve
    /// requests on a small instance.
    pub ocr_threads: usize,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Ok(Self {
            data_dir: var("MEMEITY_DATA").unwrap_or_else(|| "data".into()).into(),
            web_dir: var("MEMEITY_WEB").unwrap_or_else(|| "web/build".into()).into(),
            password: var("MEMEITY_PASSWORD"),
            public_url: var("MEMEITY_PUBLIC_URL").map(|u| u.trim_end_matches('/').to_string()),
            port: var("PORT").map(|p| p.parse()).transpose()?.unwrap_or(8080),
            fonts_dir: var("MEMEITY_FONTS")
                .unwrap_or_else(|| "assets/fonts".into())
                .into(),
            models_dir: var("MEMEITY_MODELS").unwrap_or_else(|| "models".into()).into(),
            ocr_threads: var("MEMEITY_OCR_THREADS")
                .map(|t| t.parse())
                .transpose()?
                .unwrap_or(1)
                .max(1),
        })
    }

    /// Cookies get `Secure` when the instance is served over HTTPS.
    pub fn secure_cookies(&self) -> bool {
        self.public_url
            .as_deref()
            .is_some_and(|u| u.starts_with("https://"))
    }
}

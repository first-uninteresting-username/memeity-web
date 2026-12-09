//! Import from a link (PLAN.md §2): a post on X, Reddit, Bluesky or Imgur → every picture in
//! it, at full size, named after the post.
//!
//! Recognizing links and reading each site's answer is adapted from upstream memeity
//! (<https://github.com/purestellenium/memeity>, `src-tauri/src/social.rs`, GPL-3.0):
//!
//! - **X / Twitter**: X's own embed service (what embedded tweets use); no account, no third
//!   party.
//! - **Reddit**: the post's public JSON. Reddit refuses many servers outright; then the import
//!   fails with a message saying so.
//! - **Bluesky**: its public API.
//! - **Imgur**: single-image links go straight to the image (albums need an API key).
//!
//! Only these sites and their image servers are ever contacted, over HTTPS, redirects
//! included ([`allowed`]), so a link can't make the server fetch anything else.

use crate::AppState;
use crate::auth::Authed;
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::Imported;
use crate::memes::{UploadResult, UploadStatus, load_one};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use utoipa::ToSchema;

const PROBLEM: &str = "application/problem+json";
const MAX_JSON: usize = 8 * 1024 * 1024;
const VIDEO: &str = "That post is a video or a GIF: memeity can only save pictures.";
const NO_IMAGES: &str = "That post doesn't have any pictures.";
const SITES: &str = "memeity can import posts from X, Reddit, Bluesky and Imgur. For anything else, save the picture and upload it.";

/// Hosts a link import may contact (HTTPS only): the sites' APIs and their image servers.
const HOSTS: &[&str] = &[
    "cdn.syndication.twimg.com",
    "pbs.twimg.com",
    "www.reddit.com",
    "reddit.com",
    "old.reddit.com",
    "i.redd.it",
    "preview.redd.it",
    "public.api.bsky.app",
    "cdn.bsky.app",
    "i.imgur.com",
];

pub fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|h| HOSTS.contains(&h.to_ascii_lowercase().as_str()))
}

// ---------------------------------------------------------------------------------------
// Fetching

/// A fetched response: its bytes and where it ended up after redirects.
pub struct Fetched {
    pub bytes: Vec<u8>,
    pub url: Url,
}

type FetchFuture<'a> = Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send + 'a>>;

/// Gets a URL (at most `limit` bytes). Errors are messages for the user. Tests swap in a
/// fake; the server uses [`Http`].
pub trait Fetcher: Send + Sync {
    fn get(&self, url: Url, limit: usize) -> FetchFuture<'_>;
}

pub struct Http(reqwest::Client);

impl Http {
    pub fn new() -> anyhow::Result<Self> {
        // rustls with ring: no cmake or large C build, unlike aws-lc-rs. rustls deprecated it
        // for lacking post-quantum key exchange, which fetching public posts doesn't need. A
        // second call (tests) is a harmless error.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "memeity/",
                env!("CARGO_PKG_VERSION"),
                " (self-hosted meme library)"
            ))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    attempt.error("too many redirects")
                } else if allowed(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()?;
        Ok(Self(client))
    }
}

/// "the site" for messages.
fn site_name(url: &Url) -> &'static str {
    let h = url.host_str().unwrap_or_default();
    if h.ends_with("twimg.com") {
        "X"
    } else if h.contains("redd") {
        "Reddit"
    } else if h.ends_with("bsky.app") {
        "Bluesky"
    } else if h.ends_with("imgur.com") {
        "Imgur"
    } else {
        "The site"
    }
}

impl Fetcher for Http {
    fn get(&self, url: Url, limit: usize) -> FetchFuture<'_> {
        Box::pin(async move {
            if !allowed(&url) {
                return Err(format!(
                    "memeity doesn't fetch from {}.",
                    url.host_str().unwrap_or("there")
                ));
            }
            let site = site_name(&url);
            let mut res = self.0.get(url).send().await.map_err(|e| {
                tracing::info!("link import: {e}");
                format!("Couldn't reach {site}. Try again later.")
            })?;
            let status = res.status();
            if !status.is_success() {
                return Err(match status.as_u16() {
                    404 | 410 => "That post doesn't exist or isn't public.".to_string(),
                    401 | 403 if site == "Reddit" => {
                        "Reddit refused to show this server that post (it blocks many servers). Save the picture and upload it instead.".to_string()
                    }
                    429 => format!("{site} is limiting requests from this server. Try again later."),
                    300..=399 => format!("{site} sent memeity somewhere it doesn't fetch from."),
                    _ => format!("{site} answered {status}."),
                });
            }
            let url = res.url().clone();
            let mut bytes = Vec::new();
            while let Some(chunk) = res
                .chunk()
                .await
                .map_err(|_| format!("{site} stopped sending halfway. Try again."))?
            {
                if bytes.len() + chunk.len() > limit {
                    return Err("That picture is larger than 25 MiB.".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(Fetched { bytes, url })
        })
    }
}

// ---------------------------------------------------------------------------------------
// Recognizing and reading posts

/// What a post holds: its pictures (in order) and a title for them.
#[derive(Debug, PartialEq)]
pub struct Post {
    pub images: Vec<Url>,
    pub title: String,
}

#[derive(Debug, PartialEq)]
enum Site {
    /// Tweet id, and which photo (1-based) if the link pointed at one.
    X {
        id: String,
        photo: Option<usize>,
    },
    /// Post id (base 36), or `None` for a share link to follow first.
    Reddit {
        id: Option<String>,
    },
    Bluesky {
        actor: String,
        rkey: String,
    },
    /// One Imgur image.
    Imgur {
        id: String,
    },
    ImgurAlbum,
}

fn host(url: &Url) -> String {
    let h = url.host_str().unwrap_or_default().to_ascii_lowercase();
    for prefix in ["www.", "mobile.", "m.", "old.", "new."] {
        if let Some(rest) = h.strip_prefix(prefix) {
            return rest.to_string();
        }
    }
    h
}

fn segments(url: &Url) -> Vec<&str> {
    url.path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default()
}

fn id_like(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn recognize(url: &Url) -> Option<Site> {
    let seg = segments(url);
    match host(url).as_str() {
        "x.com" | "twitter.com" | "fxtwitter.com" | "vxtwitter.com" | "fixupx.com" | "fixvx.com" => {
            // /<user>/status/<id>[/photo/<n>], or /i/web/status/<id>
            let at = seg.iter().position(|s| *s == "status" || *s == "statuses")?;
            let id = seg
                .get(at + 1)
                .filter(|s| !s.is_empty() && s.len() <= 25 && s.chars().all(|c| c.is_ascii_digit()))?;
            let photo = match (seg.get(at + 2), seg.get(at + 3)) {
                (Some(&"photo"), Some(n)) => n.parse().ok().filter(|n| *n >= 1),
                _ => None,
            };
            Some(Site::X {
                id: id.to_string(),
                photo,
            })
        }
        "reddit.com" => {
            if let Some(at) = seg.iter().position(|s| *s == "comments") {
                let id = seg.get(at + 1).filter(|s| id_like(s))?;
                return Some(Site::Reddit {
                    id: Some(id.to_string()),
                });
            }
            // /r/<sub>/s/<code>: a share link, which redirects to the post.
            (seg.len() == 4 && seg[0] == "r" && seg[2] == "s").then_some(Site::Reddit { id: None })
        }
        "redd.it" => Some(Site::Reddit {
            id: Some(seg.first().filter(|s| id_like(s))?.to_string()),
        }),
        "bsky.app" => match seg.as_slice() {
            // /profile/<handle or did>/post/<rkey>
            ["profile", actor, "post", rkey, ..] if rkey.len() <= 32 && id_like(rkey) => {
                Some(Site::Bluesky {
                    actor: actor.to_string(),
                    rkey: rkey.to_string(),
                })
            }
            _ => None,
        },
        "imgur.com" => match seg.as_slice() {
            ["a" | "gallery", ..] => Some(Site::ImgurAlbum),
            [id] if id.len() >= 5 && id.len() <= 16 && id.chars().all(|c| c.is_ascii_alphanumeric()) => {
                Some(Site::Imgur { id: id.to_string() })
            }
            _ => None,
        },
        "i.imgur.com" => match seg.as_slice() {
            [file] => {
                let id = file.split('.').next().unwrap_or_default();
                (id.len() >= 5 && id.len() <= 16 && id.chars().all(|c| c.is_ascii_alphanumeric()))
                    .then(|| Site::Imgur { id: id.to_string() })
            }
            _ => None,
        },
        _ => None,
    }
}

/// A post's text as a title: links dropped, whitespace collapsed, cut at a word near 60
/// characters.
fn title_from(text: &str) -> Option<String> {
    let mut out = String::new();
    for w in text
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
    {
        if !out.is_empty() && out.chars().count() + 1 + w.chars().count() > 60 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    let out: String = out.chars().take(80).collect();
    (!out.is_empty()).then_some(out)
}

fn url_of(v: &Value) -> Option<Url> {
    // Reddit's JSON escapes & in URLs unless asked not to; undo it either way.
    Url::parse(&v.as_str()?.replace("&amp;", "&")).ok()
}

/// X's embed service wants a token derived from the tweet id (what its own embed script
/// computes: id / 1e15 * π, in base 36, without zeros or the point).
fn x_token(id: &str) -> String {
    let n = id.parse::<f64>().unwrap_or(0.0) / 1e15 * std::f64::consts::PI;
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let (mut int, mut frac) = (n.trunc() as u64, n.fract());
    let mut s = Vec::new();
    loop {
        s.push(DIGITS[(int % 36) as usize]);
        int /= 36;
        if int == 0 {
            break;
        }
    }
    s.reverse();
    for _ in 0..12 {
        frac *= 36.0;
        let d = frac.trunc() as usize;
        s.push(DIGITS[d.min(35)]);
        frac -= d as f64;
    }
    s.into_iter().map(char::from).filter(|c| *c != '0').collect()
}

fn parse_x(v: &Value, photo: Option<usize>) -> Result<(Vec<Url>, Option<String>), String> {
    let media = v["mediaDetails"].as_array().cloned().unwrap_or_default();
    let mut images: Vec<Url> = media
        .iter()
        .filter(|m| m["type"] == "photo")
        .filter_map(|m| {
            let mut url = url_of(&m["media_url_https"])?;
            url.set_query(Some("name=orig")); // full size, not the 1200 px default
            Some(url)
        })
        .collect();
    if let Some(n) = photo
        && n <= images.len()
    {
        images = vec![images.swap_remove(n - 1)];
    }
    if images.is_empty() {
        return Err(if media.is_empty() {
            NO_IMAGES.into()
        } else {
            VIDEO.into()
        });
    }
    Ok((images, v["text"].as_str().and_then(title_from)))
}

fn is_gif(u: &Url) -> bool {
    u.path().to_ascii_lowercase().ends_with(".gif")
}

fn parse_reddit(v: &Value) -> Result<(Vec<Url>, Option<String>), String> {
    let mut post = &v[0]["data"]["children"][0]["data"];
    if post.is_null() {
        return Err("Couldn't read that Reddit post.".into());
    }
    // A crosspost: the pictures are in the original.
    if let Some(original) = post["crosspost_parent_list"].get(0) {
        post = original;
    }
    let title = post["title"].as_str().and_then(title_from);

    // A gallery, in the order the poster chose. `u` is the still image (GIFs aren't kept).
    if let Some(items) = post["gallery_data"]["items"].as_array() {
        let images: Vec<Url> = items
            .iter()
            .filter_map(|item| url_of(&post["media_metadata"][item["media_id"].as_str()?]["s"]["u"]))
            .collect();
        return if images.is_empty() {
            Err(NO_IMAGES.into())
        } else {
            Ok((images, title))
        };
    }
    if post["is_video"] == true {
        return Err(VIDEO.into());
    }
    // A picture post links straight to it.
    let direct = url_of(&post["url_overridden_by_dest"])
        .or_else(|| url_of(&post["url"]))
        .filter(|u| {
            let path = u.path().to_ascii_lowercase();
            [".jpg", ".jpeg", ".png", ".gif", ".webp"]
                .iter()
                .any(|ext| path.ends_with(ext))
        });
    match direct {
        Some(u) if is_gif(&u) => Err(VIDEO.into()),
        Some(u) => Ok((vec![u], title)),
        // Otherwise its preview, if it has one.
        None => match url_of(&post["preview"]["images"][0]["source"]["url"]) {
            Some(u) => Ok((vec![u], title)),
            None => Err(NO_IMAGES.into()),
        },
    }
}

fn parse_bluesky(v: &Value) -> Result<(Vec<Url>, Option<String>), String> {
    let post = &v["thread"]["post"];
    let embed = &post["embed"];
    let kind = embed["$type"].as_str().unwrap_or_default();
    // Pictures, or pictures alongside a quoted post.
    let images = if kind.starts_with("app.bsky.embed.recordWithMedia") {
        &embed["media"]["images"]
    } else {
        &embed["images"]
    };
    let images: Vec<Url> = images
        .as_array()
        .map(|a| a.iter().filter_map(|i| url_of(&i["fullsize"])).collect())
        .unwrap_or_default();
    if images.is_empty() {
        let video = kind.contains("video")
            || embed["media"]["$type"]
                .as_str()
                .is_some_and(|k| k.contains("video"));
        return Err(if video { VIDEO.into() } else { NO_IMAGES.into() });
    }
    Ok((images, post["record"]["text"].as_str().and_then(title_from)))
}

async fn json(f: &dyn Fetcher, url: Url) -> Result<Value, String> {
    let site = site_name(&url);
    let fetched = f.get(url, MAX_JSON).await?;
    serde_json::from_slice(&fetched.bytes)
        .map_err(|_| format!("{site} sent back something memeity couldn't read."))
}

/// The pictures in the post at `link`. Errors are `(status, message)`.
pub async fn resolve(f: &dyn Fetcher, link: &Url) -> Result<Post, (StatusCode, String)> {
    let bad = |m: &str| (StatusCode::BAD_REQUEST, m.to_string());
    let gateway = |m: String| {
        if m == VIDEO || m == NO_IMAGES {
            (StatusCode::UNPROCESSABLE_ENTITY, m)
        } else {
            (StatusCode::BAD_GATEWAY, m)
        }
    };
    let site = recognize(link).ok_or_else(|| bad(SITES))?;
    let (images, title, fallback) = match site {
        Site::X { id, photo } => {
            let api = Url::parse_with_params(
                "https://cdn.syndication.twimg.com/tweet-result",
                [
                    ("id", id.as_str()),
                    ("token", x_token(&id).as_str()),
                    ("lang", "en"),
                ],
            )
            .expect("valid url");
            let (images, title) = json(f, api)
                .await
                .and_then(|v| parse_x(&v, photo))
                .map_err(gateway)?;
            (images, title, format!("tweet {id}"))
        }
        Site::Reddit { id } => {
            let id = match id {
                Some(id) => id,
                // A share link: where it redirects to says which post.
                None => {
                    let mut u = link.clone();
                    u.set_host(Some("www.reddit.com")).map_err(|_| bad(SITES))?;
                    let fetched = f.get(u, MAX_JSON).await.map_err(gateway)?;
                    match recognize(&fetched.url) {
                        Some(Site::Reddit { id: Some(id) }) => id,
                        _ => return Err(gateway("Couldn't follow that Reddit share link.".into())),
                    }
                }
            };
            let api = Url::parse(&format!("https://www.reddit.com/comments/{id}.json?raw_json=1"))
                .expect("valid url");
            let (images, title) = json(f, api)
                .await
                .and_then(|v| parse_reddit(&v))
                .map_err(gateway)?;
            (images, title, format!("reddit post {id}"))
        }
        Site::Bluesky { actor, rkey } => {
            let api = Url::parse_with_params(
                "https://public.api.bsky.app/xrpc/app.bsky.feed.getPostThread",
                [
                    ("uri", format!("at://{actor}/app.bsky.feed.post/{rkey}").as_str()),
                    ("depth", "0"),
                    ("parentHeight", "0"),
                ],
            )
            .map_err(|_| bad(SITES))?;
            let (images, title) = json(f, api)
                .await
                .and_then(|v| parse_bluesky(&v))
                .map_err(gateway)?;
            (images, title, format!("bluesky post {rkey}"))
        }
        Site::Imgur { id } => {
            // Imgur serves the image whatever extension is asked for; the bytes say what it is.
            let url = Url::parse(&format!("https://i.imgur.com/{id}.png")).expect("valid url");
            (vec![url], None, format!("imgur {id}"))
        }
        Site::ImgurAlbum => {
            return Err(bad(
                "memeity can't read Imgur albums. Open the album and use a link to one picture (i.imgur.com/…).",
            ));
        }
    };
    Ok(Post {
        images,
        title: title.unwrap_or(fallback),
    })
}

// ---------------------------------------------------------------------------------------
// Endpoint

#[derive(Deserialize, ToSchema)]
#[schema(example = json!({ "url": "https://bsky.app/profile/someone.bsky.social/post/3k2a4b5c6d7e8" }))]
pub struct ImportLink {
    /// A post on X, Reddit or Bluesky, or an Imgur image.
    url: String,
    /// Folder for the new memes (default: the top level).
    folder_id: Option<String>,
}

/// Save every picture in a post on X, Reddit, Bluesky or Imgur, at full size, named after the
/// post (the source URL is kept). Pictures are reported one by one like uploads. Videos and
/// GIFs can't be saved. Reddit refuses many servers; then this fails with 502.
#[utoipa::path(post, operation_id = "import_link", path = "/memes/import", tag = "memes", request_body = ImportLink,
    responses(
        (status = 200, body = Vec<UploadResult>),
        (status = 400, body = Problem, content_type = PROBLEM, description = "Not a link memeity can read"),
        (status = 422, body = Problem, content_type = PROBLEM, description = "The post has no pictures (or only video)"),
        (status = 502, body = Problem, content_type = PROBLEM, description = "The site couldn't be reached or refused"),
    ))]
pub async fn import(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<ImportLink>,
) -> ApiResult<Json<Vec<UploadResult>>> {
    let link = Url::parse(req.url.trim()).map_err(|_| ApiError::bad_request("That isn't a link."))?;
    state.library.folder_path(req.folder_id.as_deref()).await?;
    let post = resolve(state.fetcher.as_ref(), &link)
        .await
        .map_err(|(status, m)| ApiError::new(status, m))?;
    let mut results = Vec::new();
    for image in post.images {
        let file_name = image.to_string();
        let fetched = match state.fetcher.get(image, crate::library::MAX_FILE_BYTES).await {
            Ok(f) => f,
            Err(e) => {
                results.push(UploadResult {
                    file_name,
                    status: UploadStatus::Rejected,
                    meme: None,
                    error: Some(e),
                });
                continue;
            }
        };
        let res = state
            .library
            .import(
                fetched.bytes,
                &post.title,
                req.folder_id.as_deref(),
                Some(link.as_str()),
                None,
            )
            .await;
        results.push(match res {
            Ok(Imported::Created(id)) => UploadResult {
                file_name,
                status: UploadStatus::Created,
                meme: Some(load_one(&state, &id).await?),
                error: None,
            },
            Ok(Imported::Duplicate(id)) => UploadResult {
                file_name,
                status: UploadStatus::Duplicate,
                meme: Some(load_one(&state, &id).await?),
                error: None,
            },
            Err(e) if e.status.is_client_error() => UploadResult {
                file_name,
                status: UploadStatus::Rejected,
                meme: None,
                error: Some(e.detail),
            },
            Err(e) => return Err(e),
        });
    }
    Ok(Json(results))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn site(url: &str) -> Option<Site> {
        recognize(&Url::parse(url).unwrap())
    }

    #[test]
    fn recognizes_post_links() {
        let x = |id: &str, photo| Some(Site::X { id: id.into(), photo });
        assert_eq!(
            site("https://x.com/someone/status/1349129669258448897"),
            x("1349129669258448897", None)
        );
        assert_eq!(
            site("https://twitter.com/someone/status/123?s=20&t=abc"),
            x("123", None)
        );
        assert_eq!(
            site("https://mobile.twitter.com/someone/status/123/photo/2"),
            x("123", Some(2))
        );
        assert_eq!(site("https://fxtwitter.com/i/web/status/123"), x("123", None));
        assert_eq!(site("https://x.com/someone"), None);
        assert_eq!(site("https://x.com/someone/status/12a"), None);

        let reddit = |id: Option<&str>| {
            Some(Site::Reddit {
                id: id.map(Into::into),
            })
        };
        assert_eq!(
            site("https://www.reddit.com/r/memes/comments/1ckeihf/when_the/"),
            reddit(Some("1ckeihf"))
        );
        assert_eq!(
            site("https://old.reddit.com/r/memes/comments/1ckeihf"),
            reddit(Some("1ckeihf"))
        );
        assert_eq!(site("https://redd.it/1ckeihf"), reddit(Some("1ckeihf")));
        assert_eq!(site("https://www.reddit.com/r/memes/s/AbCdEf123"), reddit(None));
        assert_eq!(site("https://www.reddit.com/r/memes/"), None);
        assert_eq!(
            site("https://www.reddit.com/comments/a%2F..%2Fb"),
            None,
            "ids stay ids"
        );

        assert_eq!(
            site("https://bsky.app/profile/bsky.app/post/3n2m24be4e223"),
            Some(Site::Bluesky {
                actor: "bsky.app".into(),
                rkey: "3n2m24be4e223".into()
            })
        );
        assert_eq!(
            site("https://imgur.com/AbCdEfG"),
            Some(Site::Imgur { id: "AbCdEfG".into() })
        );
        assert_eq!(
            site("https://i.imgur.com/AbCdEfG.jpeg"),
            Some(Site::Imgur { id: "AbCdEfG".into() })
        );
        assert_eq!(site("https://imgur.com/a/AbCdEfG"), Some(Site::ImgurAlbum));
        assert_eq!(site("https://example.com/status/123"), None);
    }

    #[test]
    fn only_known_hosts_over_https() {
        let ok = |u: &str| allowed(&Url::parse(u).unwrap());
        assert!(ok("https://pbs.twimg.com/media/A.jpg?name=orig"));
        assert!(ok("https://cdn.bsky.app/img/feed_fullsize/plain/did:plc:x/abc"));
        assert!(!ok("http://pbs.twimg.com/media/A.jpg"), "https only");
        assert!(!ok("https://pbs.twimg.com:8443/a"), "default port only");
        assert!(!ok("https://pbs.twimg.com.evil.example/a"));
        assert!(!ok("https://localhost/a"));
        assert!(!ok("https://169.254.169.254/latest/meta-data"));
    }

    #[test]
    fn x_tokens_match_the_embed_script() {
        // The token X's embed service accepted for this tweet (checked against the live service).
        assert_eq!(x_token("1349129669258448897"), "39qeyy97t9wsjr4");
        assert!(
            x_token("20")
                .chars()
                .all(|c| c.is_ascii_alphanumeric() && c != '0')
        );
    }

    #[test]
    fn post_text_becomes_a_tidy_title() {
        assert_eq!(
            title_from("when the code\nworks https://t.co/abc").as_deref(),
            Some("when the code works")
        );
        assert_eq!(title_from("https://t.co/abc"), None);
        assert!(title_from(&"word ".repeat(30)).unwrap().len() <= 60);
    }

    /// Shapes taken from the live services (trimmed to the fields memeity reads).
    #[test]
    fn reads_tweets() {
        let v = json!({
            "__typename": "Tweet",
            "id_str": "1349129669258448897",
            "text": "me at 3am https://t.co/x",
            "mediaDetails": [
                { "type": "photo", "media_url_https": "https://pbs.twimg.com/media/A.jpg" },
                { "type": "photo", "media_url_https": "https://pbs.twimg.com/media/B.jpg" }
            ]
        });
        let (images, title) = parse_x(&v, None).unwrap();
        assert_eq!(images[0].as_str(), "https://pbs.twimg.com/media/A.jpg?name=orig");
        assert_eq!((images.len(), title.as_deref()), (2, Some("me at 3am")));
        assert_eq!(
            parse_x(&v, Some(2)).unwrap().0[0].as_str(),
            "https://pbs.twimg.com/media/B.jpg?name=orig"
        );

        let gif = json!({ "mediaDetails": [{ "type": "animated_gif", "media_url_https": "https://pbs.twimg.com/x.jpg" }] });
        assert_eq!(parse_x(&gif, None).unwrap_err(), VIDEO);
        assert_eq!(
            parse_x(&json!({ "text": "words only" }), None).unwrap_err(),
            NO_IMAGES
        );
    }

    fn reddit(data: Value) -> Value {
        json!([{ "data": { "children": [{ "data": data }] } }])
    }

    #[test]
    fn reads_reddit_posts() {
        let picture =
            reddit(json!({ "title": "Me irl", "url_overridden_by_dest": "https://i.redd.it/abc.jpeg" }));
        let (images, title) = parse_reddit(&picture).unwrap();
        assert_eq!(
            (images[0].as_str(), title.as_deref()),
            ("https://i.redd.it/abc.jpeg", Some("Me irl"))
        );

        let gallery = reddit(json!({
            "title": "two",
            "url": "https://www.reddit.com/gallery/abc",
            "gallery_data": { "items": [{ "media_id": "b" }, { "media_id": "a" }] },
            "media_metadata": {
                "a": { "s": { "u": "https://preview.redd.it/a.jpg?width=1&amp;s=x" } },
                "b": { "s": { "gif": "https://i.redd.it/b.gif", "u": "https://preview.redd.it/b.jpg" } }
            }
        }));
        let urls: Vec<String> = parse_reddit(&gallery)
            .unwrap()
            .0
            .iter()
            .map(|u| u.to_string())
            .collect();
        assert_eq!(
            urls,
            [
                "https://preview.redd.it/b.jpg",
                "https://preview.redd.it/a.jpg?width=1&s=x"
            ],
            "in order, stills"
        );

        let crosspost = reddit(
            json!({ "title": "x", "crosspost_parent_list": [{ "title": "original", "url": "https://i.redd.it/o.png" }] }),
        );
        assert_eq!(parse_reddit(&crosspost).unwrap().1.as_deref(), Some("original"));

        let link = reddit(json!({ "title": "t", "url": "https://example.com/article",
            "preview": { "images": [{ "source": { "url": "https://preview.redd.it/p.jpg" } }] } }));
        assert_eq!(
            parse_reddit(&link).unwrap().0[0].as_str(),
            "https://preview.redd.it/p.jpg"
        );

        assert_eq!(
            parse_reddit(&reddit(json!({ "title": "v", "is_video": true }))).unwrap_err(),
            VIDEO
        );
        assert_eq!(
            parse_reddit(&reddit(json!({ "title": "g", "url": "https://i.redd.it/x.gif" }))).unwrap_err(),
            VIDEO
        );
        assert_eq!(
            parse_reddit(&reddit(
                json!({ "title": "text post", "url": "https://www.reddit.com/r/x/comments/1" })
            ))
            .unwrap_err(),
            NO_IMAGES
        );
    }

    #[test]
    fn reads_bluesky_posts() {
        let v = json!({ "thread": { "post": {
            "uri": "at://did:plc:z72i7hdynmk6r22z27h6tvur/app.bsky.feed.post/3n2m24be4e223",
            "record": { "text": "look at him" },
            "embed": { "$type": "app.bsky.embed.images#view",
                "images": [{ "fullsize": "https://cdn.bsky.app/img/feed_fullsize/plain/did:plc:x/abc" }] }
        } } });
        let (images, title) = parse_bluesky(&v).unwrap();
        assert_eq!((images.len(), title.as_deref()), (1, Some("look at him")));

        let quote = json!({ "thread": { "post": { "record": {}, "embed": {
            "$type": "app.bsky.embed.recordWithMedia#view",
            "media": { "$type": "app.bsky.embed.images#view",
                "images": [{ "fullsize": "https://cdn.bsky.app/a" }, { "fullsize": "https://cdn.bsky.app/b" }] }
        } } } });
        assert_eq!(parse_bluesky(&quote).unwrap().0.len(), 2);

        let video = json!({ "thread": { "post": { "record": {}, "embed": { "$type": "app.bsky.embed.video#view" } } } });
        assert_eq!(parse_bluesky(&video).unwrap_err(), VIDEO);
    }

    /// Developer check against the live sites: `cargo test -p memeity-server live_posts -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_posts() {
        let http = Http::new().unwrap();
        for url in [
            "https://x.com/someone/status/1349129669258448897",
            "https://bsky.app/profile/bsky.app/post/3n2m24be4e223",
            "https://www.reddit.com/r/memes/comments/1ckeihf/",
        ] {
            let found = resolve(&http, &Url::parse(url).unwrap()).await;
            println!("{url}\n  -> {found:?}");
            if let Ok(post) = found {
                let img = http
                    .get(post.images[0].clone(), crate::library::MAX_FILE_BYTES)
                    .await;
                println!("  first image: {:?}", img.map(|f| f.bytes.len()));
            }
        }
    }
}

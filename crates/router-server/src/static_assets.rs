//! The embedded dashboard: `web/dist` folded into the binary.
//!
//! A single binary has no build directory at runtime, so the Vite output is
//! embedded. Unmatched client routes fall back to `index.html`, which is what
//! keeps a hard reload on `/dashboard/keys` working.

use std::borrow::Cow;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use rust_embed::RustEmbed;

const DOCUMENT_POLICY: &str = concat!(
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; ",
    "script-src-attr 'none'; ",
    "img-src 'self' data:; font-src 'self'; connect-src 'self'; ",
    "object-src 'none'; base-uri 'none'; frame-ancestors 'self'; form-action 'self'"
);

/// `web/dist` relative to this crate. `AGENTS.md` states the release build
/// embeds it; `cargo build` for a dev run needs `cd web && npm run build` first.
///
/// `web/dist` is gitignored, so a fresh clone has no folder. `allow_missing`
/// keeps `cargo build`/`cargo test` working there (the release build always
/// builds the frontend first); `serve` then answers with a placeholder instead
/// of failing to compile.
#[derive(RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Assets;

/// Serve one embedded file, or the SPA shell, or a 404.
pub async fn serve(uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

    if let Some(response) = file(path, &headers) {
        return response;
    }
    // An unmatched API path is a 404, not the SPA shell; only client routes
    // get the shell.
    if path == "api"
        || path.starts_with("v1")
        || ["api/", "assets/", "fonts/", "providers/", "icons/"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
    {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }
    // A client-side route (`/dashboard`, `/login`, …) has no file of its own.
    match file("index.html", &headers) {
        Some(response) => response,
        None => missing_shell(),
    }
}

/// The dashboard is not embedded in this build: `web/dist` was absent when the
/// binary was compiled (`cargo build` without `cd web && npm run build`). The
/// routing API is unaffected, so say that rather than returning a bare 404.
fn missing_shell() -> Response {
    const PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>NineRustRouter</title></head><body style=\"font-family:system-ui,sans-serif;\
max-width:40rem;margin:4rem auto;padding:0 1.5rem;line-height:1.6;\">\
<h1>The dashboard is not built</h1>\
<p>This binary was compiled without <code>web/dist</code>. Build the frontend \
(<code>cd web &amp;&amp; npm run build</code>) and rebuild, or run <code>vite dev</code>.</p>\
<p>The routing API (<code>/v1/*</code>) is unaffected and still works.</p>\
</body></html>";
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, DOCUMENT_POLICY),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        PAGE,
    )
        .into_response()
}

fn file(path: &str, headers: &HeaderMap) -> Option<Response> {
    let asset = Assets::get(path)?;
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let etag = weak_etag(&asset.metadata.sha256_hash());
    let mut response =
        revalidated(
            headers,
            &etag,
            cache_control(path),
            mime.as_ref(),
            || match asset.data {
                Cow::Borrowed(data) => Bytes::from_static(data),
                Cow::Owned(data) => Bytes::from(data),
            },
        );
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if path == "index.html" {
        response_headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        response_headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(DOCUMENT_POLICY),
        );
    }
    Some(response)
}

/// A weak validator can match responses served with different encodings.
pub(crate) fn weak_etag(digest: &[u8]) -> String {
    format!("W/\"{}\"", URL_SAFE_NO_PAD.encode(digest))
}

pub(crate) fn revalidated(
    headers: &HeaderMap,
    etag: &str,
    cache_control: &str,
    content_type: &str,
    bytes: impl FnOnce() -> Bytes,
) -> Response {
    let matches = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|tag| {
            let tag = tag.trim();
            tag == "*" || tag.trim_start_matches("W/") == etag.trim_start_matches("W/")
        });
    let builder = Response::builder()
        .header(header::ETAG, etag)
        .header(header::VARY, "accept-encoding")
        .header(header::CACHE_CONTROL, cache_control);
    if matches {
        builder.status(StatusCode::NOT_MODIFIED).body(Body::empty())
    } else {
        builder
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(bytes()))
    }
    .expect("browser asset response headers are valid")
}

/// The `Cache-Control` for an embedded asset.
///
/// Vite fingerprints everything it emits into `assets/` (the hash is in the
/// filename), so those are safe to cache forever: a change produces a new name
/// and a new request. The unhashed files (`favicon.svg`, `providers/*.png`,
/// `icons/`, `fonts/`) can be replaced in place across builds, so they get a
/// day rather than a year. `index.html` must never be cached — it names the
/// current asset hashes, and a stale copy pins the app to a deleted bundle.
fn cache_control(path: &str) -> &'static str {
    if matches!(path, "index.html" | "theme-init.js") {
        "no-cache"
    } else if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=86400"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn dashboard_policy_allows_dynamic_styles_and_local_scripts() {
        let directives: Vec<_> = DOCUMENT_POLICY.split("; ").collect();
        for rule in [
            "script-src 'self'",
            "script-src-attr 'none'",
            "style-src 'self' 'unsafe-inline'",
            "connect-src 'self'",
            "img-src 'self' data:",
            "base-uri 'none'",
        ] {
            assert!(directives.contains(&rule), "missing {rule}");
        }
    }

    #[tokio::test]
    async fn the_document_policy_survives_shell_revalidation() {
        let uri: Uri = "/callback".parse().unwrap();
        let response = serve(uri.clone(), HeaderMap::new()).await;
        assert_eq!(
            response.headers()[header::CONTENT_SECURITY_POLICY],
            DOCUMENT_POLICY
        );
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        if let Some(etag) = response.headers().get(header::ETAG) {
            let mut headers = HeaderMap::new();
            headers.insert(header::IF_NONE_MATCH, etag.clone());
            let response = serve(uri, headers).await;
            assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
            assert_eq!(
                response.headers()[header::CONTENT_SECURITY_POLICY],
                DOCUMENT_POLICY
            );
        }
    }

    #[test]
    fn the_shell_is_embedded_when_dist_is_present() {
        // `web/dist` is gitignored, so a fresh clone builds without it. Only
        // assert the shell when the folder was actually there at build time.
        if Path::new("../../web/dist").exists() {
            assert!(Assets::get("index.html").is_some());
        } else {
            assert!(Assets::get("index.html").is_none());
        }
    }

    #[test]
    fn cache_control_separates_hashed_from_plain_assets() {
        assert_eq!(cache_control("index.html"), "no-cache");
        assert_eq!(
            cache_control("assets/index-43rek8oV.js"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(cache_control("favicon.svg"), "public, max-age=86400");
        assert_eq!(
            cache_control("providers/openai.png"),
            "public, max-age=86400"
        );
    }

    #[tokio::test]
    async fn a_validated_asset_returns_304_without_building_the_body() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::IF_NONE_MATCH,
            "W/\"old\", \"current\"".parse().unwrap(),
        );
        let response = revalidated(&headers, "W/\"current\"", "no-cache", "text/html", || {
            panic!("a 304 has no body")
        });
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(response.headers()[header::ETAG], "W/\"current\"");
        assert_eq!(
            serve("/assets/old.js".parse().unwrap(), HeaderMap::new())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
}

//! The Hub-served web app: the asset table that `build.rs` generates over
//! `apps/web/dist`, the routing rules over it, caching and the security headers.
//!
//! How the app is served:
//! - `/assets/<name>` (every file of dist, the favicon at its root among them) is served
//!   byte-exact with its MIME type; hashed asset names get a year of `immutable` caching, other
//!   files `no-cache`.
//! - `/`, `/login`, `/machines` and any other extension-less path outside `/api`, `/assets`
//!   and `/ws` is the app's `index.html` (the app's own router reads the path).
//! - No directory listing, nothing outside dist: an unknown path is a plain 404.
//!
//! (The module is `web` because `static` is a Rust keyword.)
//! - Every HTML answer carries the CSP of the design (self only; `connect-src` also names the
//!   ws / wss form of the configured public origin), and every response of the
//!   Hub carries nosniff, no-referrer and no-framing headers.

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Response, StatusCode};

/// One embedded file.
pub struct Asset {
    /// Path relative to the app root, `/`-separated, no leading slash.
    pub path: &'static str,
    pub body: &'static [u8],
}

impl Asset {
    /// Its MIME type, by extension.
    pub fn mime(&self) -> &'static str {
        mime_of(self.path)
    }
}

/// Served at every app route when the web app has not been built.
pub const PLACEHOLDER_HTML: &[u8] = b"<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>DSH Remote Computer</title></head>\n<body><h1>Web client not built</h1><p>The Hub binary was built without apps/web/dist. Run <code>pnpm build</code> in <code>apps/web</code>, then rebuild the Hub.</p></body></html>\n";

mod table {
    #[allow(unused_imports)] // referenced by the generated table only when dist is absent
    use super::{Asset, PLACEHOLDER_HTML};
    include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
}

/// Whether the binary carries a built web app (`false`: the placeholder page is served).
pub const BUILT: bool = table::BUILT;

/// MIME type by file extension; octet-stream for anything unknown.
pub fn mime_of(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" | "webmanifest" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        "xml" => "application/xml; charset=utf-8",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Whether a request path is one the app handles (the SPA fallback): extension-less, and not
/// under the Hub's own `/api`, `/assets` or `/ws`.
fn is_app_route(path: &str) -> bool {
    !path.starts_with("api/") && !path.starts_with("assets/") && path != "ws" && !path.contains("..") && !path.contains('\\') && !path.rsplit('/').next().unwrap_or("").contains('.')
}

/// The asset a request path resolves to: an exact file, else `index.html` for an app route.
pub fn resolve(path: &str) -> Option<&'static Asset> {
    let rel = path.trim_start_matches('/');
    let exact = table::ASSETS.iter().find(|a| a.path == rel);
    if exact.is_some() {
        return exact;
    }
    if rel.is_empty() || is_app_route(rel) {
        return table::ASSETS.iter().find(|a| a.path == "index.html");
    }
    None
}

/// Whether a request path is one of the web app's own files, or its root page: the opposite of
/// its page for an address-bar route (the SPA fallback of `resolve`), which is a guess for a
/// human and not an answer to a request of a page.
pub fn has_file(path: &str) -> bool {
    let rel = path.trim_start_matches('/');
    match resolve(path) {
        Some(asset) => rel.is_empty() || asset.path == rel,
        None => false,
    }
}

/// Whether a name carries the content hash Vite gives a built file: `-<8 characters>.<ext>` at its end
/// (`index-COTCxZ-z.js`). A file under `apps/web/public/` keeps the name it was given (`assets/theme-init.js`)
/// and may change under it, so it must not end that way.
fn is_hashed(name: &str) -> bool {
    let Some((stem, _)) = name.rsplit_once('.') else {
        return false;
    };
    let bytes = stem.as_bytes();
    if bytes.len() < 9 || bytes[bytes.len() - 9] != b'-' {
        return false;
    }
    bytes[bytes.len() - 8..].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// Cache policy: hashed assets a year and immutable, everything else (the index, a file Vite copied under
/// its own name) revalidated.
pub fn cache_control(asset: &Asset) -> &'static str {
    if asset.path.starts_with("assets/") && is_hashed(asset.path) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

/// The CSP of the design with `ws_origins` naming the ws and wss forms of the Hub's public
/// origin. Nothing but the Hub's own origin loads.
/// `'wasm-unsafe-eval'` beside `'self'` in `script-src` lets the web client compile the WebAssembly
/// of the shared pairing arithmetic (hash-wasm's Argon2id for the matching-code proof): the
/// live check of 2026-12-02 showed Chrome refusing `WebAssembly.compile` under `script-src 'self'`.
/// It permits WebAssembly only; JavaScript evaluation stays refused.
pub fn csp(ws_origins: &str) -> String {
    format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' blob: data:; \
         connect-src 'self' {ws_origins}; font-src 'self'; object-src 'none'; base-uri 'self'; \
         form-action 'self'; frame-ancestors 'none'"
    )
}

/// Headers on every response of the Hub (API and static alike).
pub fn base_headers(headers: &mut HeaderMap) {
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
}

/// The full response for a request path: the asset with its type, caching and CSP, or a plain 404.
pub fn serve(path: &str, csp: &str) -> Response<Body> {
    let Some(asset) = resolve(path) else {
        return not_found();
    };
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, asset.mime())
        .header(header::CACHE_CONTROL, cache_control(asset));
    if asset.mime().starts_with("text/html") {
        builder = builder.header(header::CONTENT_SECURITY_POLICY, csp);
    }
    let mut response = builder.body(Body::from(asset.body)).expect("static asset headers are valid");
    base_headers(response.headers_mut());
    response
}

fn not_found() -> Response<Body> {
    let mut response = Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from("Not found\n"))
        .expect("static 404 headers are valid");
    base_headers(response.headers_mut());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(path: &str) -> Response<Body> {
        serve(path, &csp("ws://127.0.0.1:50590 wss://127.0.0.1:50590"))
    }

    #[test]
    fn only_a_hashed_name_is_cached_as_immutable() {
        let policy = |path: &'static str| cache_control(&Asset { path, body: &[] });
        assert_eq!(policy("assets/index-COTCxZ-z.js"), "public, max-age=31536000, immutable");
        assert_eq!(policy("assets/index-D4a_b-9x.css"), "public, max-age=31536000, immutable");
        assert_eq!(policy("assets/theme-init.js"), "no-cache");
        assert_eq!(policy("assets/icon-16x16.png"), "no-cache");
        assert_eq!(policy("assets/short-abc.js"), "no-cache");
        assert_eq!(policy("index.html"), "no-cache");
    }

    #[test]
    fn the_pre_paint_theme_script_is_served_to_be_revalidated() {
        let Some(script) = table::ASSETS.iter().find(|a| a.path == "assets/theme-init.js") else {
            assert!(!BUILT, "a built app carries apps/web/public/assets/theme-init.js");
            return;
        };
        assert!(script.body.starts_with(b"// Applies the reader's theme"), "the embedded file is apps/web/public/assets/theme-init.js");
        let response = response("/assets/theme-init.js");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers().get(header::CONTENT_TYPE).unwrap(), "text/javascript; charset=utf-8");
        assert_eq!(response.headers().get(header::CACHE_CONTROL).unwrap(), "no-cache");
    }

    #[test]
    fn mime_types_follow_the_extension() {
        assert_eq!(mime_of("index.html"), "text/html; charset=utf-8");
        assert_eq!(mime_of("assets/index-abc.js"), "text/javascript; charset=utf-8");
        assert_eq!(mime_of("assets/index-abc.css"), "text/css; charset=utf-8");
        assert_eq!(mime_of("a.b/c"), "application/octet-stream");
        assert_eq!(mime_of("noext"), "application/octet-stream");
    }

    #[test]
    fn has_file_is_the_opposite_of_the_address_bar_fallback() {
        assert!(has_file("/"), "the root page");
        assert!(has_file("/index.html"), "a file");
        let asset = table::ASSETS.iter().map(|asset| asset.path).find(|path| path.starts_with("assets/")).unwrap_or("index.html");
        assert!(has_file(&format!("/{asset}")), "{asset}");
        assert!(!has_file("/machines"), "an app route is the web app's guess, not a file");
        assert!(!has_file("/api/v0/whoami"), "no file here");
        assert!(!has_file("/thing.js"), "no file here");
    }

    #[test]
    fn root_and_app_routes_serve_index_with_the_csp_and_the_base_headers() {
        for path in ["/", "/login", "/machines", "/machines/host-1/sessions/s-1"] {
            let response = response(path);
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers().get(header::CONTENT_TYPE).unwrap(), "text/html; charset=utf-8");
            assert_eq!(response.headers().get(header::CACHE_CONTROL).unwrap(), "no-cache");
            let csp = response.headers().get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
            assert!(csp.contains("default-src 'self'") && csp.contains("connect-src 'self' ws://127.0.0.1:50590 wss://127.0.0.1:50590"), "{csp}");
            // WebAssembly yes (the pairing arithmetic), JavaScript evaluation never.
            assert!(csp.contains("script-src 'self' 'wasm-unsafe-eval'") && !csp.contains("'unsafe-eval' '"), "{csp}");
            assert_eq!(response.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
            assert_eq!(response.headers().get(header::REFERRER_POLICY).unwrap(), "no-referrer");
            assert_eq!(response.headers().get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
        }
    }

    #[test]
    fn hub_paths_and_unknown_files_are_404_without_a_csp() {
        for path in ["/api/v0/whoami", "/assets/", "/assets/missing.js", "/ws", "/../etc/passwd", "/favicon.png"] {
            let response = response(path);
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert!(response.headers().get(header::CONTENT_SECURITY_POLICY).is_none(), "{path}");
        }
    }

    #[test]
    fn hashed_assets_are_immutable_and_carry_no_csp() {
        let Some(js) = table::ASSETS.iter().find(|a| is_hashed(a.path) && a.mime().starts_with("text/javascript")) else {
            assert!(!BUILT, "a built app has a script asset");
            return;
        };
        let response = response(&format!("/{}", js.path));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers().get(header::CACHE_CONTROL).unwrap(), "public, max-age=31536000, immutable");
        assert!(response.headers().get(header::CONTENT_SECURITY_POLICY).is_none());
    }

    /// The favicon of the web app (record `docs/implement/web-favicon-2026-12-08.md`): `index.html`
    /// names `apps/web/public/favicon.ico` (the drawing rasterized at 16 to 256 px) and `favicon.svg`
    /// (the drawing, with the theme of the brandmark), and a browser that asks for the conventional
    /// `/favicon.ico` without reading the page finds the same file. The drawing is a monitor with a
    /// bezel whose screen shows an orca: the owner's chosen draft, so the whale's first curve is
    /// checked by name.
    #[test]
    fn the_favicon_is_served_as_a_file_of_the_dist_root() {
        let ico = resolve("/favicon.ico").zip(resolve("/favicon.svg"));
        let Some((ico, svg)) = ico else {
            assert!(!BUILT, "a built app carries apps/web/public/favicon.ico and favicon.svg");
            return;
        };
        assert_eq!(ico.mime(), "image/x-icon");
        assert_eq!(svg.mime(), "image/svg+xml");
        // An icon directory of type 1; the SVG drawing on its 32-unit grid.
        assert!(ico.body.starts_with(&[0, 0, 1, 0]), "favicon.ico opens with an ICONDIR");
        assert!(ico.body.len() > 6 && ico.body[4..6] != [0, 0], "favicon.ico holds at least one image");
        let svg = String::from_utf8_lossy(svg.body);
        assert!(svg.starts_with("<svg") && svg.contains("viewBox=\"0 0 32 32\""), "favicon.svg is the 32-unit drawing");
        assert!(svg.contains("prefers-color-scheme: dark"), "the SVG follows the theme as the brandmark does");
        assert!(svg.contains("M13.35 6.65"), "the screen shows the orca of the owner's draft (the first curve of its body)");
        for path in ["/favicon.ico", "/favicon.svg"] {
            let response = response(path);
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers().get(header::CACHE_CONTROL).unwrap(), "no-cache", "{path}: a file under its own name is revalidated");
            assert!(response.headers().get(header::CONTENT_SECURITY_POLICY).is_none(), "{path}");
            assert!(has_file(path), "{path} is a file, not an app route");
        }
    }

    #[tokio::test]
    async fn the_index_never_carries_an_inline_script_or_style() {
        let response = response("/");
        let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let html = String::from_utf8_lossy(&body).to_ascii_lowercase();
        assert!(!html.contains("<script>") && !html.contains("onload=") && !html.contains("<style"), "index.html must be CSP-clean (external script and stylesheet only)");
    }
}

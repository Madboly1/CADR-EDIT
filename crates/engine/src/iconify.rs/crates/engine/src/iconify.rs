//! Free icons from the public Iconify API (`visual.searchIcons`).
//!
//! Iconify (api.iconify.design) needs no account and no API key: the only thing sent is the
//! search text the user typed, never anything from the project. Found icons download as raw SVG
//! and pass through the same whitelist parser as every other SVG import
//! ([`filmcraft_text::svg::parse`]), so scripts, events and foreign elements are rejected before
//! anything reaches a preview. The command only searches and previews: putting an icon on the
//! timeline is the separate, explicit `graphics.addSvgLayers` step, so the user sees exactly
//! what was fetched before anything is added.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p, u64_p};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

/// Public Iconify API base (no key, no account).
const ICONIFY_API_BASE: &str = "https://api.iconify.design";

/// Most icons one search may return: keeps previews small and the API call bounded.
pub const MAX_ICONS: usize = 8;

/// Largest accepted SVG reply (one icon is normally a few hundred bytes).
const MAX_SVG_BYTES: usize = 256 * 1024;

/// HTTP transport abstraction so tests run fully synthetic with no live network calls.
pub trait IconifyTransport: Send + Sync {
    /// GET `url` and return the response body text. Errors are display-safe messages.
    fn get_text(&self, url: &str) -> std::result::Result<String, String>;
}

/// The HTTPS client for Iconify calls, built like the Gemini one: the pure-Rust
/// `rustls-rustcrypto` provider explicitly (ureq ships no default), OS root certificates.
/// Icon replies are tiny, so calls are capped well below the Gemini audio timeout.
#[cfg(not(target_arch = "wasm32"))]
fn iconify_agent() -> ureq::Agent {
    let provider = Arc::new(rustls_rustcrypto::provider());
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(provider)
                .build(),
        )
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into()
}

/// Default live HTTPS transport backed by `ureq`.
#[cfg(not(target_arch = "wasm32"))]
struct UreqTransport;

#[cfg(not(target_arch = "wasm32"))]
impl IconifyTransport for UreqTransport {
    fn get_text(&self, url: &str) -> std::result::Result<String, String> {
        let agent = iconify_agent();
        let mut resp = agent.get(url).call().map_err(|e| format!("icon request failed: {e}"))?;
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(format!("icon service answered HTTP {status}"));
        }
        resp.body_mut().read_to_string().map_err(|e| format!("failed to read icon reply: {e}"))
    }
}

pub(crate) fn active_transport(s: &Session) -> Result<Arc<dyn IconifyTransport>> {
    if let Some(t) = &s.iconify_transport {
        return Ok(t.clone());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(Arc::new(UreqTransport))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err(EngineError::Other("Iconify HTTPS transport is not available in this build".into()))
    }
}

/// Percent-encode a query value (RFC 3986 unreserved characters pass through).
fn url_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// An Iconify name is `prefix:name`, lowercase letters, digits and dashes only. Anything else is
/// refused so a hostile or broken API reply can never become part of a request URL.
fn valid_icon_name(name: &str) -> bool {
    let Some((prefix, icon)) = name.split_once(':') else { return false };
    let ok = |part: &str| !part.is_empty() && part.len() <= 64 && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok(prefix) && ok(icon)
}

/// Search Iconify for `query`, returning up to `limit` valid icon names in API order.
pub fn search_names(get: &dyn IconifyTransport, query: &str, limit: usize) -> Result<Vec<String>> {
    let q = query.trim();
    if q.is_empty() {
        return Err(bad("visual.searchIcons", "search text is empty"));
    }
    let limit = limit.clamp(1, MAX_ICONS);
    let url = format!("{ICONIFY_API_BASE}/search?query={}&limit={limit}", url_query(q));
    let text = get.get_text(&url).map_err(|e| bad("visual.searchIcons", e))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| bad("visual.searchIcons", format!("icon service sent an unreadable reply: {e}")))?;
    let mut names = Vec::new();
    if let Some(list) = v["icons"].as_array() {
        for item in list {
            if let Some(name) = item.as_str()
                && valid_icon_name(name)
            {
                names.push(name.to_string());
                if names.len() >= limit {
                    break;
                }
            }
        }
    }
    Ok(names)
}

/// One previewed icon: the validated SVG plus its parsed size and shape count.
#[derive(Clone, Debug)]
pub struct IconPreview {
    pub name: String,
    pub svg: String,
    pub width: f32,
    pub height: f32,
    pub shapes: usize,
}

/// Download one icon's raw SVG and validate it through the shared whitelist parser.
pub fn fetch_icon(get: &dyn IconifyTransport, name: &str) -> Result<IconPreview> {
    if !valid_icon_name(name) {
        return Err(bad("visual.searchIcons", format!("invalid icon name `{name}`")));
    }
    let url = format!("{ICONIFY_API_BASE}/{name}.svg");
    let svg = get.get_text(&url).map_err(|e| bad("visual.searchIcons", e))?;
    if svg.len() > MAX_SVG_BYTES {
        return Err(bad("visual.searchIcons", format!("icon `{name}` is larger than expected")));
    }
    // The whitelist parser rejects scripts, events and anything it does not know how to draw.
    let doc = filmcraft_text::svg::parse(&svg).map_err(|e| bad("visual.searchIcons", format!("icon `{name}` is not a usable SVG: {e}")))?;
    if doc.shapes.is_empty() || doc.width <= 0.0 || doc.height <= 0.0 {
        return Err(bad("visual.searchIcons", format!("icon `{name}` has nothing drawable")));
    }
    Ok(IconPreview { name: name.to_string(), svg, width: doc.width, height: doc.height, shapes: doc.shapes.len() })
}

/// `visual.searchIcons {"query":str,"limit":n?}`: search Iconify and preview up to `limit`
/// (default 4, at most [`MAX_ICONS`]) icons as validated SVGs. Preview only, nothing is added
/// to the project and nothing is journaled.
fn search_icons_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let query = str_p(p, "query").unwrap_or("").trim().to_string();
    if query.is_empty() {
        return Err(bad("visual.searchIcons", "search text is empty"));
    }
    let limit = u64_p(p, "limit").unwrap_or(4) as usize;
    let get = active_transport(s)?;
    let names = search_names(get.as_ref(), &query, limit)?;
    let mut results = Vec::new();
    let mut skipped = 0usize;
    let mut first_error: Option<EngineError> = None;
    for name in names {
        match fetch_icon(get.as_ref(), &name) {
            Ok(icon) => results.push(json!({
                "name": icon.name,
                "svg": icon.svg,
                "width": icon.width,
                "height": icon.height,
                "shapes": icon.shapes,
            })),
            Err(e) => {
                if first_error.is_none() {
                    first_error = Some(e);
                }
                skipped += 1;
            }
        }
    }
    if results.is_empty()
        && let Some(e) = first_error
    {
        return Err(e);
    }
    Ok(json!({"query": query, "results": results, "skipped": skipped}))
}

fn spec(id: &'static str, label: &'static str, params: &'static str, enabled: Enabled, run: Run, journal: bool) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: crate::commands::NamedKeys::NONE }
}

pub fn commands() -> Vec<CommandSpec> {
    // `journal: false`: a pure preview query, nothing about the project is recorded.
    vec![spec("visual.searchIcons", "Search Icons (Iconify)", r#"{"query":str,"limit":n?}"#, always, search_icons_cmd, false)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records every requested URL; answers from a queue keyed on order.
    struct MockTransport {
        urls: Mutex<Vec<String>>,
        replies: Mutex<Vec<std::result::Result<String, String>>>,
    }

    impl MockTransport {
        fn new(replies: Vec<std::result::Result<String, String>>) -> Self {
            Self { urls: Mutex::new(Vec::new()), replies: Mutex::new(replies) }
        }
    }

    impl IconifyTransport for MockTransport {
        fn get_text(&self, url: &str) -> std::result::Result<String, String> {
            self.urls.lock().unwrap().push(url.to_string());
            self.replies.lock().unwrap().remove(0)
        }
    }

    const HOME_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="currentColor" d="M10 20v-6h4v6h5v-8h3L12 3 2 12h3v8z"/></svg>"#;

    fn session_with(t: Arc<dyn IconifyTransport>) -> Session {
        let mut s = Session::default();
        s.iconify_transport = Some(t);
        s
    }

    #[test]
    fn search_encodes_the_query_and_bounds_the_limit() {
        let t = MockTransport::new(vec![Ok(r#"{"icons":["mdi:home","mdi:home-outline"]}"#.into())]);
        let names = search_names(&t, "house roof", 4).unwrap();
        assert_eq!(names, ["mdi:home", "mdi:home-outline"]);
        assert_eq!(t.urls.lock().unwrap()[0], "https://api.iconify.design/search?query=house%20roof&limit=4");
        // a huge limit is clamped before the request is made
        let t = MockTransport::new(vec![Ok(r#"{"icons":["mdi:a"]}"#.into())]);
        let _ = search_names(&t, "a", 500).unwrap();
        assert!(t.urls.lock().unwrap()[0].ends_with("&limit=8"));
    }

    #[test]
    fn empty_search_text_is_a_usage_error() {
        let t = MockTransport::new(vec![]);
        assert!(search_names(&t, "   ", 4).is_err());
        assert!(t.urls.lock().unwrap().is_empty(), "no request without a query");
    }

    #[test]
    fn hostile_icon_names_never_reach_a_url() {
        let t = MockTransport::new(vec![Ok(r#"{"icons":["mdi:home","evil:../../x","UPPER:Case","ok:x"]}"#.into())]);
        let names = search_names(&t, "q", 8).unwrap();
        assert_eq!(names, ["mdi:home", "ok:x"]);
        assert!(fetch_icon(&t, "evil:../../x").is_err());
        assert_eq!(t.urls.lock().unwrap().len(), 1, "only the search call was made");
    }

    #[test]
    fn svg_is_whitelist_validated_before_preview() {
        // valid icon parses and reports its size and shape count
        let t = MockTransport::new(vec![Ok(HOME_SVG.into())]);
        let icon = fetch_icon(&t, "mdi:home").unwrap();
        assert_eq!((icon.width, icon.height, icon.shapes), (24.0, 24.0, 1));
        // markup the whitelist parser cannot safely draw is rejected outright
        let t = MockTransport::new(vec![Ok("<html><script>alert(1)</script></html>".into())]);
        assert!(fetch_icon(&t, "mdi:bad").is_err());
        // an svg with nothing drawable is rejected
        let t = MockTransport::new(vec![Ok(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"></svg>"#.into())]);
        assert!(fetch_icon(&t, "mdi:empty").is_err());
    }

    #[test]
    fn network_errors_surface_cleanly() {
        let t = MockTransport::new(vec![Err("icon request failed: offline".into())]);
        let e = search_names(&t, "home", 4).unwrap_err().to_string();
        assert!(e.contains("offline"), "{e}");
    }

    #[test]
    fn command_returns_previews_and_journals_nothing() {
        let replies = vec![
            Ok(r#"{"icons":["mdi:home","mdi:star","mdi:broken"]}"#.into()),
            Ok(HOME_SVG.into()),
            Ok(HOME_SVG.into()),
            Err("icon request failed: boom".into()),
        ];
        let t = Arc::new(MockTransport::new(replies));
        let mut s = session_with(t);
        let v = s.execute("visual.searchIcons", json!({"query": "home", "limit": 4})).unwrap();
        let results = v["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["name"], "mdi:home");
        assert_eq!(v["skipped"], 1);
        assert!(s.journal.is_empty(), "preview queries are never journaled");
        // all icons failed -> the fetch error is what the user sees
        let t = Arc::new(MockTransport::new(vec![Ok(r#"{"icons":["mdi:x"]}"#.into()), Err("icon request failed: HTTP 404".into())]));
        let mut s = session_with(t);
        assert!(s.execute("visual.searchIcons", json!({"query": "x"})).is_err());
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod transport_tests {
    use super::*;
    use std::io::{Read, Write};

    /// The live transport must GET and read the reply (plain HTTP on localhost here: no external
    /// network). Building the client must not panic either.
    #[test]
    fn live_transport_gets_from_a_local_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = c.read(&mut buf).unwrap();
            let body = "<svg/>";
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            c.write_all(resp.as_bytes()).unwrap();
        });
        let text = UreqTransport.get_text(&format!("http://127.0.0.1:{port}/x")).unwrap();
        server.join().unwrap();
        assert_eq!(text, "<svg/>");
    }
}

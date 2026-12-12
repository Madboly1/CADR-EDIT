//! Free visual sources for the Visuals (AI) dialog: stock photos and footage, and AI images.
//!
//! Wikimedia Commons and Openverse are keyless, and Pollinations' classic endpoint needs no
//! account either, so nothing here costs the user anything. Only the search text or the image
//! prompt leaves the machine, never anything from the project. Searching is a preview: it
//! downloads nothing and touches no project. Putting a result in the project is the separate,
//! explicit `visual.fetchMedia` step, which imports the bytes the user saw.
//!
//! Credits are not optional: every candidate carries the source page, the license and the
//! creator that the provider's own API reports, and the dialog shows them next to the result.
//!
//! Map frames are deliberately absent: CARTO's raster basemaps need an API key even on the free
//! tier and require attribution, and OpenStreetMap's own tiles forbid application use, so there is
//! no keyless, compliant tile source. The MAP type reports that instead of shipping one.
//!
//! Downloads are bounded: https only, no IP-literal or local hosts, a hard size cap, and image
//! bytes are decoded by the `image` crate before a map is composed, so a hostile reply cannot
//! become anything but a rejected request.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, f64_p, full_duration, item_p, str_p, u64_p};
use crate::{Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

/// Wikimedia Commons API (free, no key): photos and footage.
const WIKIMEDIA_API: &str = "https://commons.wikimedia.org/w/api.php";
/// Openverse API (free, no key): Creative Commons photos.
const OPENVERSE_API: &str = "https://api.openverse.org/v1/images/";
/// Pollinations (free, no key, rate-limited per IP): image generation from a prompt.
const POLLINATIONS: &str = "https://image.pollinations.ai/prompt/";

/// Identifies the editor to the free services, as their usage policies ask.
const USER_AGENT: &str = "CADR-Studio/1.0 (https://cadr.studio)";

/// Most results one search may return.
pub const MAX_RESULTS: usize = 6;
/// Largest accepted download: a stock photo or a short clip frame set stays well below this.
const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;
/// Default size of a generated image.
const IMAGE_WIDTH: u32 = 1280;
const IMAGE_HEIGHT: u32 = 720;

/// HTTP transport so tests run fully synthetic with no live network calls.
pub trait VisualTransport: Send + Sync {
    /// GET `url` and return the body as text.
    fn get_text(&self, url: &str) -> std::result::Result<String, String>;
    /// GET `url` and return the body as bytes (bounded by [`MAX_DOWNLOAD_BYTES`]).
    fn get_bytes(&self, url: &str) -> std::result::Result<Vec<u8>, String>;
}

#[cfg(not(target_arch = "wasm32"))]
fn visual_agent() -> ureq::Agent {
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
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .build()
        .into()
}

/// Default live HTTPS transport backed by `ureq`.
#[cfg(not(target_arch = "wasm32"))]
struct UreqTransport;

#[cfg(not(target_arch = "wasm32"))]
impl VisualTransport for UreqTransport {
    fn get_text(&self, url: &str) -> std::result::Result<String, String> {
        let agent = visual_agent();
        let mut resp = agent.get(url).header("User-Agent", USER_AGENT).call().map_err(|e| format!("visual request failed: {e}"))?;
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(format!("visual service answered HTTP {status}"));
        }
        resp.body_mut().read_to_string().map_err(|e| format!("failed to read the visual reply: {e}"))
    }

    fn get_bytes(&self, url: &str) -> std::result::Result<Vec<u8>, String> {
        let agent = visual_agent();
        let mut resp = agent.get(url).header("User-Agent", USER_AGENT).call().map_err(|e| format!("download failed: {e}"))?;
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(format!("download answered HTTP {status}"));
        }
        let bytes = resp.body_mut().read_to_vec().map_err(|e| format!("failed to read the download: {e}"))?;
        if bytes.len() > MAX_DOWNLOAD_BYTES {
            return Err(format!("download is larger than {} MB", MAX_DOWNLOAD_BYTES / (1024 * 1024)));
        }
        Ok(bytes)
    }
}

pub(crate) fn active_transport(s: &Session) -> Result<Arc<dyn VisualTransport>> {
    if let Some(t) = &s.visual_transport {
        return Ok(t.clone());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(Arc::new(UreqTransport))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err(crate::EngineError::Other("the visual source transport is not available in this build".into()))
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

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() || host.contains('@') {
        return None;
    }
    Some(host)
}

/// A download URL we are willing to follow: https, a named host (never an IP literal or a
/// machine-local name), and no embedded credentials.
fn safe_download_url(url: &str) -> bool {
    let Some(host) = host_of(url) else { return false };
    let host = host.split(':').next().unwrap_or("");
    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    !(lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".internal") || lower.ends_with(".localhost"))
}

/// One stock candidate: everything the dialog shows, everything the download needs, and the credit
/// the provider's API reports. `license`/`creator` are never invented: when the API omits them the
/// field is empty and the dialog says the credit is unknown instead of implying it is free.
fn candidate(kind: &str, title: &str, provider: &str, url: &str, preview: &str, mime: &str) -> Value {
    json!({
        "type": kind,
        "title": title,
        "provider": provider,
        "url": url,
        "previewUrl": if preview.is_empty() { url } else { preview },
        "mime": mime,
        "license": "",
        "licenseUrl": "",
        "creator": "",
        "sourceUrl": "",
    })
}

/// Strip the HTML that Commons puts in its credit fields, keeping the text.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Clean a Commons file title the way the plugin does: drop the `File:` prefix and extension,
/// turn underscores and dashes into spaces.
fn clean_title(title: &str) -> String {
    let t = title.strip_prefix("File:").or_else(|| title.strip_prefix("file:")).unwrap_or(title);
    let t = match t.rfind('.') {
        Some(i) if i > 0 && t[i + 1..].chars().all(|c| c.is_ascii_alphanumeric()) => &t[..i],
        _ => t,
    };
    t.replace(['_', '-'], " ").trim().to_string()
}

/// Search Wikimedia Commons. `video` picks footage instead of photos.
pub fn wikimedia_search(get: &dyn VisualTransport, query: &str, video: bool, limit: usize) -> Result<Vec<Value>> {
    let terms = if video { format!("filetype:video {query}") } else { format!("filetype:bitmap {query}") };
    let url = format!(
        "{WIKIMEDIA_API}?action=query&generator=search&gsrsearch={}&gsrnamespace=6&gsrlimit=8&prop=imageinfo&iiprop=url|mime|dimensions|extmetadata&iiurlwidth=1280&format=json",
        url_query(&terms)
    );
    let text = get.get_text(&url).map_err(|e| bad("visual.searchStock", e))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| bad("visual.searchStock", format!("the stock service sent an unreadable reply: {e}")))?;
    let mut out = Vec::new();
    if let Some(pages) = v["query"]["pages"].as_object() {
        for page in pages.values() {
            if out.len() >= limit {
                break;
            }
            let Some(info) = page["imageinfo"].as_array().and_then(|a| a.first()) else { continue };
            let mime = info["mime"].as_str().unwrap_or("").to_ascii_lowercase();
            let wanted = if video {
                mime.starts_with("video/") && (mime.contains("webm") || mime.contains("ogg") || mime.contains("mp4"))
            } else {
                mime.contains("jpeg") || mime.contains("jpg") || mime.contains("png") || mime.contains("webp")
            };
            if !wanted {
                continue;
            }
            let full = info["url"].as_str().unwrap_or("");
            let thumb = info["thumburl"].as_str().unwrap_or("");
            // Video keeps the original file; photos use the 1280 preview when there is one.
            let link = if video || thumb.is_empty() { full } else { thumb };
            if link.is_empty() || !safe_download_url(link) {
                continue;
            }
            let preview = if thumb.is_empty() { link } else { thumb };
            let title = clean_title(page["title"].as_str().unwrap_or(""));
            let provider = if video { "Wikimedia Commons • footage" } else { "Wikimedia Commons • photo" };
            let mut cand = candidate(if video { "STOCK_VIDEO" } else { "STOCK_IMAGE" }, &title, provider, link, preview, &mime);
            let meta = &info["extmetadata"];
            let field = |k: &str| meta[k]["value"].as_str().map(strip_tags).unwrap_or_default();
            cand["license"] = json!(field("LicenseShortName"));
            cand["licenseUrl"] = json!(field("LicenseUrl"));
            cand["creator"] = json!(field("Artist"));
            cand["sourceUrl"] = json!(info["descriptionurl"].as_str().unwrap_or(""));
            out.push(cand);
        }
    }
    if video {
        // MP4 first: it is the container the editor imports most reliably.
        out.sort_by_key(|c| if c["mime"].as_str().unwrap_or("").contains("mp4") { 0 } else { 1 });
    }
    Ok(out)
}

/// Search Openverse for Creative Commons photos.
pub fn openverse_search(get: &dyn VisualTransport, query: &str, limit: usize) -> Result<Vec<Value>> {
    let url = format!("{OPENVERSE_API}?q={}&page_size=6&aspect_ratio=wide", url_query(query));
    let text = get.get_text(&url).map_err(|e| bad("visual.searchStock", e))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| bad("visual.searchStock", format!("the stock service sent an unreadable reply: {e}")))?;
    let mut out = Vec::new();
    if let Some(list) = v["results"].as_array() {
        for item in list {
            if out.len() >= limit {
                break;
            }
            let full = item["url"].as_str().unwrap_or("");
            if full.is_empty() || !safe_download_url(full) {
                continue;
            }
            let thumb = item["thumbnail"].as_str().unwrap_or("");
            let title = item["title"].as_str().unwrap_or("").trim().to_string();
            let source = item["source"].as_str().unwrap_or("CC photo");
            let provider = format!("Openverse • {source}");
            let mut cand = candidate("STOCK_IMAGE", &title, &provider, full, thumb, "image/jpeg");
            let version = item["license_version"].as_str().unwrap_or("");
            let license = item["license"].as_str().unwrap_or("");
            cand["license"] = json!(if version.is_empty() { license.to_ascii_uppercase() } else { format!("{} {}", license.to_ascii_uppercase(), version) });
            cand["licenseUrl"] = json!(item["license_url"].as_str().unwrap_or(""));
            cand["creator"] = json!(item["creator"].as_str().unwrap_or(""));
            cand["sourceUrl"] = json!(item["foreign_landing_url"].as_str().unwrap_or(""));
            out.push(cand);
        }
    }
    Ok(out)
}

/// Stock search: Commons first, then Openverse when Commons is thin, like the plugin.
pub fn search_stock(get: &dyn VisualTransport, kind: &str, query: &str, limit: usize) -> Result<Vec<Value>> {
    let q = query.trim();
    if q.is_empty() {
        return Err(bad("visual.searchStock", "search text is empty"));
    }
    let limit = limit.clamp(1, MAX_RESULTS);
    if kind == "STOCK_VIDEO" {
        return wikimedia_search(get, q, true, limit);
    }
    if kind != "STOCK_IMAGE" {
        return Err(bad("visual.searchStock", format!("unknown stock type `{kind}` (STOCK_IMAGE or STOCK_VIDEO)")));
    }
    let mut out = wikimedia_search(get, q, false, limit)?;
    if out.len() < 2 {
        let more = openverse_search(get, q, limit)?;
        for c in more {
            if out.len() >= limit {
                break;
            }
            out.push(c);
        }
    }
    Ok(out)
}

/// The Pollinations URL for a prompt: free, no key, one image per request.
pub fn ai_image_url(prompt: &str, model: &str, width: u32, height: u32) -> Result<String> {
    let p = prompt.trim();
    if p.is_empty() {
        return Err(bad("visual.generateAiImage", "image prompt is empty"));
    }
    let model = if model.trim().is_empty() { "flux" } else { model.trim() };
    if !model.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(bad("visual.generateAiImage", format!("unknown image model `{model}`")));
    }
    let width = width.clamp(256, 1920);
    let height = height.clamp(256, 1920);
    Ok(format!("{POLLINATIONS}{}?width={width}&height={height}&model={model}&nologo=true", url_query(p)))
}

/// Download `url` and import it as a media item, so what the user previewed is what they get.
pub fn fetch_and_import(s: &mut Session, get: &dyn VisualTransport, url: &str, name: &str) -> Result<(u64, usize)> {
    if !safe_download_url(url) {
        return Err(bad("visual.fetchMedia", "only https downloads from a named host are allowed"));
    }
    let bytes = get.get_bytes(url).map_err(|e| bad("visual.fetchMedia", e))?;
    if bytes.is_empty() {
        return Err(bad("visual.fetchMedia", "the download was empty"));
    }
    let len = bytes.len();
    let bytes: Arc<[u8]> = bytes.into();
    let item = crate::commands::import_bytes(s, name, bytes, None)?;
    Ok((item.0, len))
}

fn search_stock_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = str_p(p, "type").unwrap_or("STOCK_IMAGE").to_ascii_uppercase();
    let query = str_p(p, "query").ok_or_else(|| bad("visual.searchStock", "need `query`"))?;
    let limit = u64_p(p, "limit").map_or(MAX_RESULTS, |n| n as usize);
    let transport = active_transport(s)?;
    let results = search_stock(transport.as_ref(), &kind, query, limit)?;
    Ok(json!({ "type": kind, "query": query.trim(), "results": results }))
}

fn generate_ai_image_cmd(_s: &mut Session, p: &Value) -> Result<Value> {
    let prompt = str_p(p, "prompt").ok_or_else(|| bad("visual.generateAiImage", "need `prompt`"))?;
    let model = str_p(p, "model").unwrap_or("flux");
    let width = u64_p(p, "width").map_or(IMAGE_WIDTH, |w| w as u32);
    let height = u64_p(p, "height").map_or(IMAGE_HEIGHT, |h| h as u32);
    let url = ai_image_url(prompt, model, width, height)?;
    Ok(json!({ "url": url, "prompt": prompt.trim(), "model": if model.trim().is_empty() { "flux" } else { model } }))
}

fn fetch_media_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let url = str_p(p, "url").ok_or_else(|| bad("visual.fetchMedia", "need `url`"))?;
    let kind = str_p(p, "type").unwrap_or("STOCK_IMAGE").to_ascii_uppercase();
    let title = str_p(p, "title").unwrap_or("visual").trim();
    let stem: String = title.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').take(48).collect();
    let stem = if stem.trim().is_empty() { "visual".to_string() } else { stem.trim().to_string() };
    let ext = if kind == "STOCK_VIDEO" { "webm" } else { "jpg" };
    let name = format!("{stem}.{ext}");
    let transport = active_transport(s)?;
    let (item, bytes) = match fetch_and_import(s, transport.as_ref(), url, &name) {
        Ok(v) => v,
        Err(e) => {
            // The free image service is rate-limited per IP: say it is busy instead of failing with
            // a raw status, and never fall back to anything that costs money.
            let text = e.to_string();
            if text.contains("HTTP 402") || text.contains("HTTP 429") || text.contains("HTTP 503") {
                return Err(bad("visual.fetchMedia", "the free image service is busy right now; try again in a minute"));
            }
            return Err(e);
        }
    };
    let credit = str_p(p, "credit").unwrap_or("").trim().to_string();
    Ok(json!({ "item": item, "bytes": bytes, "url": url, "credit": credit }))
}

/// Where a scene sits on the timeline: `start` and `end` in seconds, `end` 0 when the plan gave no
/// length for it.
fn scene_window(p: &Value) -> (f64, f64) {
    let start = f64_p(p, "start").unwrap_or(0.0).max(0.0);
    let end = f64_p(p, "end").unwrap_or(0.0);
    (start, if end > start { end } else { 0.0 })
}

/// The video track a visual goes to: the first unlocked one above V1 with nothing in `range`.
/// `None` when every track above V1 is busy there.
fn free_visual_track(s: &Session, range: filmcraft_time::TimeRange) -> Option<(filmcraft_project::TrackId, String)> {
    let seq = s.active_sequence()?;
    let busy = |t: &filmcraft_project::Track| t.locked || t.items.iter().any(|i| i.start < range.end() && range.start < i.end());
    seq.video_tracks.iter().skip(1).find(|t| !busy(t)).map(|t| (t.id, t.name.clone()))
}

/// Where a clip sits: the video track that holds it.
fn clip_track(s: &Session, clip: filmcraft_project::ClipId) -> Option<(filmcraft_project::TrackId, String)> {
    let seq = s.active_sequence()?;
    seq.video_tracks.iter().find(|t| t.items.iter().any(|i| i.id == clip)).map(|t| (t.id, t.name.clone()))
}

/// `visual.placeOnTimeline`: put a visual that is already in the project on the timeline where its
/// scene sits, cut to the scene's own length instead of the whole clip. Nothing is downloaded here.
fn place_on_timeline_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "visual.placeOnTimeline";
    let item = item_p(p, "item").ok_or_else(|| bad(cmd, "need `item`"))?;
    let pi = s.project.item(item).ok_or_else(|| bad(cmd, "no such item"))?.clone();
    let (start, end) = scene_window(p);
    let rate = s.sequence_rate();
    let at = rate.snap_nearest(filmcraft_time::Tick::from_seconds_f64(start));
    // No scene length: the media's own length, as `timeline.place` would use.
    let dur = if end > start { rate.snap_nearest(filmcraft_time::Tick::from_seconds_f64(end)) - at } else { full_duration(s, &pi) };
    if dur <= filmcraft_time::Tick::ZERO {
        return Err(bad(cmd, "the visual has no length to place"));
    }
    let free = free_visual_track(s, filmcraft_time::TimeRange::new(at, dur));
    // A visual never replaces what is already on the timeline: when every track above V1 is busy in
    // the scene's window it goes on a new track on top, and the track and the clip are one undo step.
    let track = free.as_ref().map_or_else(|| json!("new"), |(id, _)| json!(id.0));
    let placed = s.execute("timeline.place", json!({"item": item, "time": at.0, "duration": dur.0, "track": track, "video": true, "audio": false}))?;
    let clip = placed["clips"].as_array().and_then(|c| c.first()).and_then(Value::as_u64).map(filmcraft_project::ClipId);
    let (track_id, name) = free.or_else(|| clip.and_then(|c| clip_track(s, c))).unwrap_or_default();
    Ok(json!({"clips": placed["clips"], "track": name, "trackId": track_id.0, "start": start, "end": if end > start { json!(end) } else { Value::Null }}))
}

fn spec(id: &'static str, label: &'static str, params: &'static str, enabled: Enabled, run: Run, journal: bool) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: crate::commands::NamedKeys::NONE }
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        // Searches are previews: the query text leaves the machine, nothing is downloaded or added.
        spec(
            "visual.searchStock",
            "Search Stock (credit required)",
            r#"{"type":"STOCK_IMAGE"|"STOCK_VIDEO","query":str,"limit":n?}"#,
            always,
            search_stock_cmd,
            false,
        ),
        spec(
            "visual.generateAiImage",
            "AI Image (free, rate-limited, prompt only)",
            r#"{"prompt":str,"model":str?,"width":n?,"height":n?}"#,
            always,
            generate_ai_image_cmd,
            false,
        ),
        // Adding changes the project, so these are journaled like any other edit.
        spec("visual.fetchMedia", "Add Visual to Project", r#"{"url":str,"type":str?,"title":str?,"credit":str?}"#, always, fetch_media_cmd, true),
        spec("visual.placeOnTimeline", "Place Visual on Timeline", r#"{"item":u64,"start":n,"end":n?}"#, always, place_on_timeline_cmd, true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct MockTransport {
        texts: Mutex<Vec<std::result::Result<String, String>>>,
        bytes: Mutex<Vec<std::result::Result<Vec<u8>, String>>>,
        urls: Mutex<Vec<String>>,
    }

    impl MockTransport {
        fn new(texts: Vec<std::result::Result<String, String>>, bytes: Vec<std::result::Result<Vec<u8>, String>>) -> Self {
            Self { texts: Mutex::new(texts), bytes: Mutex::new(bytes), urls: Mutex::new(Vec::new()) }
        }
        fn urls(&self) -> Vec<String> {
            self.urls.lock().unwrap().clone()
        }
    }

    impl VisualTransport for MockTransport {
        fn get_text(&self, url: &str) -> std::result::Result<String, String> {
            self.urls.lock().unwrap().push(url.to_string());
            let mut q = self.texts.lock().unwrap();
            if q.is_empty() {
                return Err("offline".into());
            }
            q.remove(0)
        }
        fn get_bytes(&self, url: &str) -> std::result::Result<Vec<u8>, String> {
            self.urls.lock().unwrap().push(url.to_string());
            let mut q = self.bytes.lock().unwrap();
            if q.is_empty() {
                return Err("offline".into());
            }
            q.remove(0)
        }
    }

    fn sample_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 40, 90, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    const WIKI_PHOTOS: &str = r#"{"query":{"pages":{
        "1":{"title":"File:Cairo Tower at night.jpg","imageinfo":[{"url":"https://upload.wikimedia.org/a.jpg","thumburl":"https://upload.wikimedia.org/a-1280.jpg","mime":"image/jpeg","descriptionurl":"https://commons.wikimedia.org/wiki/File:Cairo_Tower_at_night.jpg","extmetadata":{"LicenseShortName":{"value":"CC BY-SA 4.0"},"LicenseUrl":{"value":"https://creativecommons.org/licenses/by-sa/4.0"},"Artist":{"value":"<a href=\"https://commons.wikimedia.org/wiki/User:Someone\">Someone</a>"}}}]},
        "2":{"title":"File:Cairo skyline.png","imageinfo":[{"url":"https://upload.wikimedia.org/b.png","mime":"image/png"}]},
        "3":{"title":"File:Cairo map.svg","imageinfo":[{"url":"https://upload.wikimedia.org/c.svg","mime":"image/svg+xml"}]}
    }}}"#;

    #[test]
    fn photos_come_back_cleaned_and_filtered() {
        let t = MockTransport::new(vec![Ok(WIKI_PHOTOS.into())], vec![]);
        let found = search_stock(&t, "STOCK_IMAGE", "cairo night", 6).unwrap();
        assert_eq!(found.len(), 2, "the SVG is not a photo: {found:?}");
        assert_eq!(found[0]["title"], "Cairo Tower at night");
        assert_eq!(found[0]["provider"], "Wikimedia Commons • photo");
        assert_eq!(found[0]["license"], "CC BY-SA 4.0", "the license travels with the result");
        assert_eq!(found[0]["creator"], "Someone", "the creator travels with the result, without HTML");
        assert_eq!(found[0]["sourceUrl"], "https://commons.wikimedia.org/wiki/File:Cairo_Tower_at_night.jpg");
        assert_eq!(found[0]["url"], "https://upload.wikimedia.org/a-1280.jpg", "photos use the 1280 preview");
        let url = &t.urls()[0];
        assert!(url.contains("filetype%3Abitmap%20cairo%20night"), "{url}");
        assert!(url.contains("gsrnamespace=6"));
    }

    #[test]
    fn a_thin_commons_result_falls_back_to_openverse() {
        let openverse = r#"{"results":[{"title":"Nile at dusk","url":"https://live.staticflickr.com/1.jpg","thumbnail":"https://live.staticflickr.com/1t.jpg","source":"flickr"}]}"#;
        let t = MockTransport::new(vec![Ok(r#"{"query":{"pages":{}}}"#.into()), Ok(openverse.into())], vec![]);
        let found = search_stock(&t, "STOCK_IMAGE", "nile dusk", 6).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["provider"], "Openverse • flickr");
        assert_eq!(found[0]["previewUrl"], "https://live.staticflickr.com/1t.jpg");
    }

    #[test]
    fn footage_search_asks_for_video_and_keeps_only_video_mimes() {
        let reply = r#"{"query":{"pages":{
            "1":{"title":"File:Cairo traffic.webm","imageinfo":[{"url":"https://upload.wikimedia.org/t.webm","thumburl":"https://upload.wikimedia.org/t.jpg","mime":"video/webm"}]},
            "2":{"title":"File:Cairo still.jpg","imageinfo":[{"url":"https://upload.wikimedia.org/s.jpg","mime":"image/jpeg"}]}
        }}}"#;
        let t = MockTransport::new(vec![Ok(reply.into())], vec![]);
        let found = search_stock(&t, "STOCK_VIDEO", "cairo traffic", 6).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["type"], "STOCK_VIDEO");
        assert_eq!(found[0]["url"], "https://upload.wikimedia.org/t.webm", "footage downloads the file itself");
        assert!(t.urls()[0].contains("filetype%3Avideo"));
    }

    #[test]
    fn an_unknown_type_or_empty_query_is_a_usage_error() {
        let t = MockTransport::new(vec![], vec![]);
        assert!(search_stock(&t, "STOCK_MAGIC", "x", 4).is_err());
        assert!(search_stock(&t, "STOCK_IMAGE", "   ", 4).is_err());
        assert!(t.urls().is_empty(), "no request without a usable query");
    }

    #[test]
    fn only_named_https_hosts_can_be_downloaded() {
        assert!(safe_download_url("https://upload.wikimedia.org/a.jpg"));
        assert!(!safe_download_url("http://upload.wikimedia.org/a.jpg"), "plain http is refused");
        assert!(!safe_download_url("https://127.0.0.1/a.jpg"), "an IP literal is refused");
        assert!(!safe_download_url("https://localhost/a.jpg"));
        assert!(!safe_download_url("https://user:pw@host.example/a.jpg"), "credentials in the URL are refused");
        assert!(!safe_download_url("file:///etc/passwd"));
    }

    #[test]
    fn ai_image_urls_carry_the_prompt_and_stay_free() {
        let url = ai_image_url("a Cairo street at night", "flux", 1280, 720).unwrap();
        assert_eq!(url, "https://image.pollinations.ai/prompt/a%20Cairo%20street%20at%20night?width=1280&height=720&model=flux&nologo=true");
        assert!(ai_image_url("   ", "flux", 1280, 720).is_err());
        assert!(ai_image_url("x", "flux;rm -rf", 1280, 720).is_err(), "the model name is not free text");
    }

    #[test]
    fn a_fetched_visual_is_imported_and_nothing_is_added_without_the_call() {
        let png = sample_png();
        let t = MockTransport::new(vec![], vec![Ok(png.clone())]);
        let mut s = Session { visual_transport: Some(Arc::new(t)), ..Default::default() };
        let v = s.execute("visual.fetchMedia", json!({"url": "https://upload.wikimedia.org/a.png", "type": "STOCK_IMAGE", "title": "Cairo tower"})).unwrap();
        assert!(v["item"].as_u64().is_some());
        assert_eq!(v["bytes"].as_u64().unwrap() as usize, png.len());
        assert!(s.journal.iter().any(|(cmd, _)| cmd.as_str() == "visual.fetchMedia"), "adding is journaled");
    }

    #[test]
    fn openverse_results_carry_the_license_and_creator() {
        let reply = r#"{"results":[{"title":"Nile","url":"https://live.staticflickr.com/1.jpg","thumbnail":"https://live.staticflickr.com/1_t.jpg","source":"flickr","license":"by","license_version":"4.0","license_url":"https://creativecommons.org/licenses/by/4.0","creator":"A Person","foreign_landing_url":"https://flickr.com/photos/x/1"}]}"#;
        let t = MockTransport::new(vec![Ok(reply.into())], vec![]);
        let found = openverse_search(&t, "nile", 4).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["license"], "BY 4.0");
        assert_eq!(found[0]["creator"], "A Person");
        assert_eq!(found[0]["sourceUrl"], "https://flickr.com/photos/x/1");
    }

    fn demo() -> Session {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        s
    }

    fn seconds(t: filmcraft_time::Tick) -> f64 {
        t.0 as f64 / filmcraft_time::TICKS_PER_SECOND as f64
    }

    #[test]
    fn a_visual_lands_at_the_scene_length_on_a_free_track_above_v1() {
        let mut s = demo();
        let item = s.active_sequence().unwrap().video_tracks[0].items[0].item;
        // 30 s in: past every demo clip, so the tracks above V1 are free there
        let r = s.execute("visual.placeOnTimeline", json!({"item": item.0, "start": 30.0, "end": 33.0})).unwrap();
        assert_eq!(r["track"], "Video 2", "B-roll goes above the first video track when there is room");
        let q = s.active_sequence().unwrap();
        let clip = q.video_tracks[1].items.iter().find(|c| (seconds(c.start) - 30.0).abs() < 0.05).expect("the visual sits at the scene start on V2");
        assert!((seconds(clip.duration) - 3.0).abs() < 0.05, "cut to the scene, not to the whole media: {}", seconds(clip.duration));
    }

    #[test]
    fn a_busy_track_is_skipped_and_a_new_track_takes_the_visual() {
        let mut s = demo();
        let item = s.active_sequence().unwrap().video_tracks[0].items[0].item;
        // the demo's overlay covers 6..10 on V2, so 6..9 has to skip it
        let r = s.execute("visual.placeOnTimeline", json!({"item": item.0, "start": 6.0, "end": 9.0})).unwrap();
        assert_eq!(r["track"], "Video 3");
        let before = s.active_sequence().unwrap().video_tracks.len();
        let r2 = s.execute("visual.placeOnTimeline", json!({"item": item.0, "start": 6.0, "end": 9.0})).unwrap();
        let q = s.active_sequence().unwrap();
        assert_eq!(q.video_tracks.len(), before + 1, "every track above the first is busy: the visual gets a new track");
        assert_eq!(r2["track"], q.video_tracks[before].name, "and the answer names the track it went to");
        let there = q.video_tracks[2].items.iter().filter(|c| (seconds(c.start) - 6.0).abs() < 0.05).count();
        assert_eq!(there, 1, "the visual placed before is still there, not replaced");
        let on_new = q.video_tracks[before].items.iter().filter(|c| (seconds(c.start) - 6.0).abs() < 0.05).count();
        assert_eq!(on_new, 1, "the new visual sits on the new track");
    }

    #[test]
    fn a_sequence_with_only_v1_gets_a_new_track_instead_of_losing_the_edit() {
        let mut s = demo();
        let first = s.active_sequence().unwrap().video_tracks[0].items[0].clone();
        s.execute("sequence.deleteTracks", json!({"video": "V3"})).unwrap();
        s.execute("sequence.deleteTracks", json!({"video": "V2"})).unwrap();
        assert_eq!(s.active_sequence().unwrap().video_tracks.len(), 1, "only the first video track is left");
        let v1_before = s.active_sequence().unwrap().video_tracks[0].items.clone();
        let start = seconds(first.start) + 0.5;
        let r = s.execute("visual.placeOnTimeline", json!({"item": first.item.0, "start": start, "end": start + 2.0})).unwrap();
        let q = s.active_sequence().unwrap();
        assert_eq!(q.video_tracks.len(), 2, "the visual gets a track of its own instead of overwriting the edit");
        assert_eq!(r["track"], q.video_tracks[1].name);
        let v1_after = &q.video_tracks[0].items;
        assert_eq!(v1_after.len(), v1_before.len(), "no clip on the first track is replaced");
        assert!(
            v1_after.iter().zip(v1_before.iter()).all(|(a, b)| a.start == b.start && a.duration == b.duration),
            "and every clip on it is still where it was"
        );
        assert_eq!(q.video_tracks[1].items.len(), 1, "the visual sits alone on the new track");
    }

    #[test]
    fn one_undo_takes_the_new_track_and_the_visual_away() {
        let mut s = demo();
        let item = s.active_sequence().unwrap().video_tracks[0].items[0].item;
        let first = s.execute("visual.placeOnTimeline", json!({"item": item.0, "start": 6.0, "end": 9.0})).unwrap();
        let first_track = first["track"].as_str().expect("the first add names its track").to_string();
        let before = s.active_sequence().unwrap().video_tracks.len();
        let second = s.execute("visual.placeOnTimeline", json!({"item": item.0, "start": 6.0, "end": 9.0})).unwrap();
        let q = s.active_sequence().unwrap();
        assert_eq!(q.video_tracks.len(), before + 1, "the second add gets a track of its own");
        assert_eq!(second["track"], q.video_tracks[before].name);
        assert_eq!(q.video_tracks[before].items.len(), 1, "and the visual sits alone on it");
        s.execute("edit.undo", json!({})).unwrap();
        let q = s.active_sequence().unwrap();
        assert_eq!(q.video_tracks.len(), before, "one undo takes the added track away");
        let kept = q.video_tracks.iter().find(|t| t.name == first_track).expect("the first visual's track is still there");
        assert_eq!(kept.items.iter().filter(|c| (seconds(c.start) - 6.0).abs() < 0.05).count(), 1, "and the visual with it: the one placed before stays");
    }

    #[test]
    fn there_is_no_map_command_while_no_keyless_compliant_tile_source_exists() {
        let ids: Vec<&str> = commands().iter().map(|c| c.id).collect();
        assert!(ids.contains(&"visual.searchStock"));
        assert!(ids.contains(&"visual.generateAiImage"));
        assert!(!ids.iter().any(|id| id.contains("Map")), "maps are off: {ids:?}");
    }

    #[test]
    fn a_search_preview_is_never_journaled() {
        let t = MockTransport::new(vec![Ok(WIKI_PHOTOS.into())], vec![]);
        let mut s = Session { visual_transport: Some(Arc::new(t)), ..Default::default() };
        let v = s.execute("visual.searchStock", json!({"type": "STOCK_IMAGE", "query": "cairo"})).unwrap();
        assert_eq!(v["results"].as_array().unwrap().len(), 2);
        assert!(s.journal.is_empty(), "a preview leaves no trace in the journal");
    }
}

//! Free visual sources for the Visuals (AI) dialog: stock photos and footage, maps and AI images.
//!
//! Every source here is free and keyless, so nothing costs the user anything and no account is
//! needed: Wikimedia Commons and Openverse for stock, OpenStreetMap for maps, Pollinations for AI
//! images. Only the search text (or the map label, or the image prompt) leaves the machine, never
//! anything from the project. Searching is a preview: it downloads nothing and touches no project.
//! Putting a result in the project is the separate, explicit `visual.fetchMedia` / `visual.addMap`
//! step, which imports the bytes the user saw.
//!
//! Downloads are bounded: https only, no IP-literal or local hosts, a hard size cap, and image
//! bytes are decoded by the `image` crate before a map is composed, so a hostile reply cannot
//! become anything but a rejected request.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p, u64_p};
use crate::{Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

/// Wikimedia Commons API (free, no key): photos and footage.
const WIKIMEDIA_API: &str = "https://commons.wikimedia.org/w/api.php";
/// Openverse API (free, no key): Creative Commons photos.
const OPENVERSE_API: &str = "https://api.openverse.org/v1/images/";
/// Nominatim (OpenStreetMap): free geocoding, needs a real User-Agent and light use.
const NOMINATIM_API: &str = "https://nominatim.openstreetmap.org/search";
/// CARTO basemap tiles (free raster styles, PNG).
const CARTO_DARK: &str = "https://a.basemaps.cartocdn.com/dark_all";
const CARTO_VOYAGER: &str = "https://a.basemaps.cartocdn.com/rastertiles/voyager";
/// Pollinations (free, no key): image generation from a prompt.
const POLLINATIONS: &str = "https://image.pollinations.ai/prompt/";

/// Identifies the editor to the free services, as their usage policies ask.
const USER_AGENT: &str = "CADR-Studio/1.0 (https://cadr.studio)";

/// Most results one search may return.
pub const MAX_RESULTS: usize = 6;
/// Largest accepted download: a stock photo or a short clip frame set stays well below this.
const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;
/// Map frame the tiles are composed into.
const MAP_WIDTH: u32 = 1280;
const MAP_HEIGHT: u32 = 720;
/// One map tile is 256 px square on every raster basemap.
const TILE: i64 = 256;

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

/// One stock candidate: everything the dialog shows and everything the download needs.
fn candidate(kind: &str, title: &str, provider: &str, url: &str, preview: &str, mime: &str) -> Value {
    json!({
        "type": kind,
        "title": title,
        "provider": provider,
        "url": url,
        "previewUrl": if preview.is_empty() { url } else { preview },
        "mime": mime,
    })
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
        "{WIKIMEDIA_API}?action=query&generator=search&gsrsearch={}&gsrnamespace=6&gsrlimit=8&prop=imageinfo&iiprop=url|mime|dimensions&iiurlwidth=1280&format=json",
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
            let link = if video {
                full
            } else if thumb.is_empty() {
                full
            } else {
                thumb
            };
            if link.is_empty() || !safe_download_url(link) {
                continue;
            }
            let preview = if thumb.is_empty() { link } else { thumb };
            let title = clean_title(page["title"].as_str().unwrap_or(""));
            let provider = if video { "Wikimedia Commons • Free footage" } else { "Wikimedia Commons • HD photo" };
            out.push(candidate(if video { "STOCK_VIDEO" } else { "STOCK_IMAGE" }, &title, provider, link, preview, &mime));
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
            out.push(candidate("STOCK_IMAGE", &title, &provider, full, thumb, "image/jpeg"));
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

/// Web-Mercator tile coordinates for a position at a zoom level.
fn tile_x(lon: f64, zoom: u32) -> f64 {
    (lon + 180.0) / 360.0 * f64::from(1u32 << zoom)
}

fn tile_y(lat: f64, zoom: u32) -> f64 {
    let r = lat.clamp(-85.0, 85.0).to_radians();
    (1.0 - ((r.tan() + 1.0 / r.cos()).ln() / std::f64::consts::PI)) / 2.0 * f64::from(1u32 << zoom)
}

/// Zoom that frames a place spanning `span_deg` degrees across the 1280 px frame.
pub fn zoom_for_span(span_deg: f64) -> u32 {
    let s = span_deg.max(0.002);
    let z = (900.0 * 360.0 / (f64::from(TILE as u32) * s)).log2();
    (z.round() as i32).clamp(2, 15) as u32
}

/// Geocode a place name. Returns `(label, lat, lon, zoom)`.
pub fn geocode(get: &dyn VisualTransport, query: &str) -> Result<(String, f64, f64, u32)> {
    let q = query.trim();
    if q.is_empty() {
        return Err(bad("visual.searchMap", "place name is empty"));
    }
    let url = format!("{NOMINATIM_API}?format=json&limit=1&q={}", url_query(q));
    let text = get.get_text(&url).map_err(|e| bad("visual.searchMap", e))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| bad("visual.searchMap", format!("the map service sent an unreadable reply: {e}")))?;
    let hit = v.as_array().and_then(|a| a.first()).ok_or_else(|| bad("visual.searchMap", format!("no place found for `{q}`")))?;
    let lat: f64 = hit["lat"].as_str().and_then(|s| s.trim().parse().ok()).ok_or_else(|| bad("visual.searchMap", "the map service sent no position"))?;
    let lon: f64 = hit["lon"].as_str().and_then(|s| s.trim().parse().ok()).ok_or_else(|| bad("visual.searchMap", "the map service sent no position"))?;
    let label = hit["display_name"].as_str().unwrap_or(q).split(',').next().unwrap_or(q).trim().to_string();
    // The bounding box says how much of the world the place covers; a city is a few tenths of a
    // degree, a country several.
    let span = hit["boundingbox"]
        .as_array()
        .and_then(|b| {
            let nums: Vec<f64> = b.iter().filter_map(|x| x.as_str().and_then(|s| s.trim().parse().ok())).collect();
            if nums.len() == 4 { Some((nums[0] - nums[1]).abs().max((nums[2] - nums[3]).abs())) } else { None }
        })
        .unwrap_or(0.4);
    Ok((label, lat, lon, zoom_for_span(span)))
}

/// Compose a map frame from free raster tiles around `(lat, lon)`.
pub fn compose_map(get: &dyn VisualTransport, style: &str, lat: f64, lon: f64, zoom: u32) -> Result<Vec<u8>> {
    let base = match style {
        "voyager" => CARTO_VOYAGER,
        "dark" | "" => CARTO_DARK,
        other => return Err(bad("visual.searchMap", format!("unknown map style `{other}` (dark or voyager)"))),
    };
    let zoom = zoom.clamp(2, 15);
    let world = 1i64 << zoom;
    let centre_x = tile_x(lon, zoom) * TILE as f64;
    let centre_y = tile_y(lat, zoom) * TILE as f64;
    let left = (centre_x - f64::from(MAP_WIDTH) / 2.0).floor() as i64;
    let top = (centre_y - f64::from(MAP_HEIGHT) / 2.0).floor() as i64;
    let mut canvas = vec![0u8; (MAP_WIDTH as usize) * (MAP_HEIGHT as usize) * 4];
    for px in canvas.chunks_exact_mut(4) {
        px.copy_from_slice(&[17, 20, 26, 255]);
    }
    let tx0 = left.div_euclid(TILE);
    let tx1 = (left + i64::from(MAP_WIDTH) - 1).div_euclid(TILE);
    let ty0 = top.div_euclid(TILE);
    let ty1 = (top + i64::from(MAP_HEIGHT) - 1).div_euclid(TILE);
    let mut loaded = 0usize;
    for ty in ty0..=ty1 {
        if ty < 0 || ty >= world {
            continue;
        }
        for tx in tx0..=tx1 {
            let wx = tx.rem_euclid(world);
            let url = format!("{base}/{zoom}/{wx}/{ty}.png");
            let Ok(bytes) = get.get_bytes(&url) else { continue };
            let Ok(tile) = filmcraft_media::still::decode_raster("tile.png", &bytes) else { continue };
            loaded += 1;
            blit_rgba(&mut canvas, MAP_WIDTH, MAP_HEIGHT, &tile.rgba, tile.width, tile.height, tx * TILE - left, ty * TILE - top);
        }
    }
    if loaded == 0 {
        return Err(bad("visual.searchMap", "the map tiles could not be loaded; try again or pick another place"));
    }
    encode_png_rgba(MAP_WIDTH, MAP_HEIGHT, &canvas)
}

/// Copy a decoded tile into the frame at `(dx, dy)`, clipping whatever falls outside it.
fn blit_rgba(canvas: &mut [u8], cw: u32, ch: u32, tile: &[u8], tw: u32, th: u32, dx: i64, dy: i64) {
    if tile.len() < (tw as usize) * (th as usize) * 4 {
        return;
    }
    for ty in 0..th as i64 {
        let y = dy + ty;
        if y < 0 || y >= i64::from(ch) {
            continue;
        }
        for tx in 0..tw as i64 {
            let x = dx + tx;
            if x < 0 || x >= i64::from(cw) {
                continue;
            }
            let si = ((ty as u32 * tw + tx as u32) * 4) as usize;
            let di = ((y as u32 * cw + x as u32) * 4) as usize;
            let a = tile[si + 3];
            if a == 0 {
                continue;
            }
            if a == 255 {
                canvas[di..di + 4].copy_from_slice(&tile[si..si + 4]);
            } else {
                let sa = u32::from(a);
                for c in 0..3 {
                    let dst = u32::from(canvas[di + c]);
                    let src = u32::from(tile[si + c]);
                    canvas[di + c] = ((src * sa + dst * (255 - sa)) / 255) as u8;
                }
                canvas[di + 3] = 255;
            }
        }
    }
}

/// CRC-32 (the PNG chunk checksum).
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// Adler-32 (the zlib checksum).
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc_input);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// Encode RGBA pixels as a PNG without pulling in an image crate: the pixel data travels in
/// stored (uncompressed) deflate blocks, so the file is bigger than a compressed one but needs no
/// encoder dependency. It is written once and imported locally.
pub fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() != expected {
        return Err(bad("visual.searchMap", "the map frame buffer does not match its size"));
    }
    let mut raw = Vec::with_capacity((height as usize) * (1 + width as usize * 4));
    for y in 0..height as usize {
        raw.push(0u8); // filter: none
        let start = y * width as usize * 4;
        raw.extend_from_slice(&rgba[start..start + width as usize * 4]);
    }
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65_535 * 5 + 8);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut i = 0usize;
    while i < raw.len() {
        let n = (raw.len() - i).min(65_535);
        let last = i + n >= raw.len();
        z.push(u8::from(last));
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[i..i + n]);
        i += n;
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = Vec::with_capacity(z.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &z);
    png_chunk(&mut out, b"IEND", &[]);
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

fn search_map_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let query = str_p(p, "query").ok_or_else(|| bad("visual.searchMap", "need `query`"))?;
    let style = str_p(p, "style").unwrap_or("dark");
    let transport = active_transport(s)?;
    let (label, lat, lon, auto_zoom) = geocode(transport.as_ref(), query)?;
    let zoom = u64_p(p, "zoom").map_or(auto_zoom, |z| (z as u32).clamp(2, 15));
    let png = compose_map(transport.as_ref(), style, lat, lon, zoom)?;
    Ok(json!({
        "label": label,
        "lat": lat,
        "lon": lon,
        "zoom": zoom,
        "style": if style.is_empty() { "dark" } else { style },
        "width": MAP_WIDTH,
        "height": MAP_HEIGHT,
        "pngBase64": B64.encode(&png),
    }))
}

fn add_map_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let lat = p["lat"].as_f64().ok_or_else(|| bad("visual.addMap", "need `lat`"))?;
    let lon = p["lon"].as_f64().ok_or_else(|| bad("visual.addMap", "need `lon`"))?;
    let zoom = u64_p(p, "zoom").map_or(10, |z| (z as u32).clamp(2, 15));
    let style = str_p(p, "style").unwrap_or("dark");
    let label = str_p(p, "label").unwrap_or("map").trim().to_string();
    let transport = active_transport(s)?;
    let png = compose_map(transport.as_ref(), style, lat, lon, zoom)?;
    let safe_label: String = label.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').take(48).collect();
    let name = format!("Map {}.png", if safe_label.trim().is_empty() { "frame".to_string() } else { safe_label.trim().to_string() });
    let bytes: Arc<[u8]> = png.into();
    let item = crate::commands::import_bytes(s, &name, bytes, None)?;
    Ok(json!({ "item": item.0, "label": label, "lat": lat, "lon": lon, "zoom": zoom }))
}

fn generate_ai_image_cmd(_s: &mut Session, p: &Value) -> Result<Value> {
    let prompt = str_p(p, "prompt").ok_or_else(|| bad("visual.generateAiImage", "need `prompt`"))?;
    let model = str_p(p, "model").unwrap_or("flux");
    let width = u64_p(p, "width").map_or(MAP_WIDTH, |w| w as u32);
    let height = u64_p(p, "height").map_or(MAP_HEIGHT, |h| h as u32);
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
    let (item, bytes) = fetch_and_import(s, transport.as_ref(), url, &name)?;
    Ok(json!({ "item": item, "bytes": bytes, "url": url }))
}

fn spec(id: &'static str, label: &'static str, params: &'static str, enabled: Enabled, run: Run, journal: bool) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: crate::commands::NamedKeys::NONE }
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        // Searches are previews: the query text leaves the machine, nothing is downloaded or added.
        spec("visual.searchStock", "Search Stock (free)", r#"{"type":"STOCK_IMAGE"|"STOCK_VIDEO","query":str,"limit":n?}"#, always, search_stock_cmd, false),
        spec("visual.searchMap", "Find a Place (map frame)", r#"{"query":str,"style":"dark"|"voyager"?,"zoom":n?}"#, always, search_map_cmd, false),
        spec(
            "visual.generateAiImage",
            "AI Image (free, prompt only)",
            r#"{"prompt":str,"model":str?,"width":n?,"height":n?}"#,
            always,
            generate_ai_image_cmd,
            false,
        ),
        // Adding changes the project, so these are journaled like any other edit.
        spec("visual.fetchMedia", "Add Visual to Project", r#"{"url":str,"type":str?,"title":str?}"#, always, fetch_media_cmd, true),
        spec("visual.addMap", "Add Map Frame to Project", r#"{"lat":n,"lon":n,"zoom":n?,"style":str?,"label":str?}"#, always, add_map_cmd, true),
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

    fn tile_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(TILE as u32, TILE as u32, image::Rgba([10, 40, 90, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    const WIKI_PHOTOS: &str = r#"{"query":{"pages":{
        "1":{"title":"File:Cairo Tower at night.jpg","imageinfo":[{"url":"https://upload.wikimedia.org/a.jpg","thumburl":"https://upload.wikimedia.org/a-1280.jpg","mime":"image/jpeg"}]},
        "2":{"title":"File:Cairo skyline.png","imageinfo":[{"url":"https://upload.wikimedia.org/b.png","mime":"image/png"}]},
        "3":{"title":"File:Cairo map.svg","imageinfo":[{"url":"https://upload.wikimedia.org/c.svg","mime":"image/svg+xml"}]}
    }}}"#;

    #[test]
    fn photos_come_back_cleaned_and_filtered() {
        let t = MockTransport::new(vec![Ok(WIKI_PHOTOS.into())], vec![]);
        let found = search_stock(&t, "STOCK_IMAGE", "cairo night", 6).unwrap();
        assert_eq!(found.len(), 2, "the SVG is not a photo: {found:?}");
        assert_eq!(found[0]["title"], "Cairo Tower at night");
        assert_eq!(found[0]["provider"], "Wikimedia Commons • HD photo");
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
    fn geocoding_reads_the_position_and_frames_the_place() {
        let reply = r#"[{"lat":"30.0444","lon":"31.2357","display_name":"Cairo, Egypt","boundingbox":["30.2","29.9","31.4","31.1"]}]"#;
        let t = MockTransport::new(vec![Ok(reply.into())], vec![]);
        let (label, lat, lon, zoom) = geocode(&t, "cairo").unwrap();
        assert_eq!(label, "Cairo");
        assert!((lat - 30.0444).abs() < 1e-6 && (lon - 31.2357).abs() < 1e-6);
        assert!((5..=15).contains(&zoom), "zoom {zoom}");
        assert!(t.urls()[0].contains("nominatim.openstreetmap.org/search?format=json"));
    }

    #[test]
    fn a_map_frame_is_composed_from_the_tiles_around_the_centre() {
        let tiles = (0..64).map(|_| Ok(tile_png())).collect();
        let t = MockTransport::new(vec![], tiles);
        let png = compose_map(&t, "dark", 30.0444, 31.2357, 12).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (MAP_WIDTH, MAP_HEIGHT));
        let urls = t.urls();
        assert!(!urls.is_empty());
        assert!(urls.iter().all(|u| u.starts_with("https://a.basemaps.cartocdn.com/dark_all/12/") && u.ends_with(".png")), "{urls:?}");
        assert!(urls.len() >= 12, "a 1280x720 frame needs a grid of tiles, got {}", urls.len());
    }

    #[test]
    fn no_tile_at_all_is_an_error_not_a_blank_frame() {
        let t = MockTransport::new(vec![], vec![Err("offline".into())]);
        assert!(compose_map(&t, "dark", 0.0, 0.0, 3).is_err());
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
        let png = tile_png();
        let t = MockTransport::new(vec![], vec![Ok(png.clone())]);
        let mut s = Session::default();
        s.visual_transport = Some(Arc::new(t));
        let v = s.execute("visual.fetchMedia", json!({"url": "https://upload.wikimedia.org/a.png", "type": "STOCK_IMAGE", "title": "Cairo tower"})).unwrap();
        assert!(v["item"].as_u64().is_some());
        assert_eq!(v["bytes"].as_u64().unwrap() as usize, png.len());
        assert!(s.journal.iter().any(|(cmd, _)| cmd.as_str() == "visual.fetchMedia"), "adding is journaled");
    }

    #[test]
    fn a_search_preview_is_never_journaled() {
        let t = MockTransport::new(vec![Ok(WIKI_PHOTOS.into())], vec![]);
        let mut s = Session::default();
        s.visual_transport = Some(Arc::new(t));
        let v = s.execute("visual.searchStock", json!({"type": "STOCK_IMAGE", "query": "cairo"})).unwrap();
        assert_eq!(v["results"].as_array().unwrap().len(), 2);
        assert!(s.journal.is_empty(), "a preview leaves no trace in the journal");
    }
}

//! Adobe Premiere Pro project (`.prproj`) reader: container and structure.
//!
//! A `.prproj` is a gzip-compressed `<PremiereData>` document: a flat list of objects, each keyed
//! by a numeric `ObjectID` or a GUID `ObjectUID`, that point at each other with `ObjectRef` and
//! `ObjectURef`. The same object appears twice — once as a reference stub (`<Sequence ObjectURef="…"/>`)
//! and once as the definition carrying the attributes and children — so a reader has to tell the two
//! apart before it counts anything.
//!
//! The structure this module follows, as Premiere writes it:
//!
//! ```text
//! Project (ObjectID)                       Project (ObjectRef) is an empty stub, listed first
//! ├─ RootProjectItem ObjectURef → RootProjectItem ObjectUID → ProjectItem / ProjectItemContainer
//! └─ …settings objects
//! Sequence (ObjectUID)                     Sequence (ObjectURef) entries are references
//! └─ TrackGroups → TrackGroup Index=0|1 → Second ObjectRef
//!    → AudioTrackGroup | VideoTrackGroup (ObjectID)
//!       └─ TrackGroup → Tracks → Track ObjectURef (one per track)
//!          → VideoClipTrack | AudioClipTrack (ObjectUID)
//!             └─ ClipTrack → ClipItems → TrackItems → TrackItem ObjectRef
//!                → VideoClipTrackItem | AudioClipTrackItem (ObjectID)
//! ```
//!
//! This module reads the container and counts the structure. It does not build a
//! [`crate::Imported`] fragment yet: mapping clip items, effect components and time bases onto the
//! project model is the next step, and it needs a real Premiere project to be checked against.
//! Until then an importer that claimed to have read a project would be guessing, so this reader
//! answers three questions honestly — is this a Premiere project, is it intact, and what is inside
//! it — and leaves the mapping to the caller.
//!
//! The document is hostile input: gzip is capped at [`MAX_BYTES`], the object index and every
//! reported list are bounded, reference following has a budget, and every failure is an actionable
//! [`Error`].

use std::collections::{BTreeSet, HashMap};
use std::io::Read as _;

use roxmltree::{Document, Node};

use filmcraft_project::{ItemId, Label, Marker, MarkerId, MarkerKind, TrackKind};
use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick};

use crate::common::{Builder, MediaSpec, empty_sequence, settings_for};
use crate::{Error, ImportOptions, Imported, Report, Result};

/// Largest decompressed project accepted. Real projects are tens of megabytes; the cap keeps a
/// corrupt or hostile file from exhausting memory.
pub const MAX_BYTES: usize = 512 * 1024 * 1024;

/// Objects a project may define before the reader gives up.
const MAX_OBJECTS: usize = 500_000;

/// Reference hops the structure walk may take in one document. A cycle in a corrupt project would
/// otherwise spin forever; real projects need a handful of hops per track.
const MAX_HOPS: usize = 200_000;

/// Distinct element names one report list keeps.
const MAX_LISTED: usize = 64;

/// What a `.prproj` contains, as far as this reader understands it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrprojDocument {
    /// The `Version` attribute of the `<PremiereData>` root, when present.
    pub version: Option<String>,
    /// The project's own name (`Project`'s `Name`), when present.
    pub name: Option<String>,
    /// Media items in the project (`ClipProjectItem` definitions).
    pub clip_items: usize,
    /// Source clips behind those items (`MasterClip` definitions).
    pub master_clips: usize,
    /// Sequences, in document order.
    pub sequences: Vec<PrprojSequence>,
    /// Element names under `Project` this reader does not map yet, deduplicated.
    pub unsupported: Vec<String>,
}

/// One sequence in a `.prproj`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrprojSequence {
    /// The sequence's `Name`, or `Sequence <ObjectUID>` when it has none.
    pub name: String,
    /// Video tracks the sequence's track group references.
    pub video_tracks: usize,
    /// Audio tracks the sequence's track group references.
    pub audio_tracks: usize,
    /// Video and audio clip track items on those tracks.
    pub clip_items: usize,
    /// Element names inside the sequence this reader does not map yet, deduplicated.
    pub unsupported: Vec<String>,
}

/// Whether `bytes` begin like a Premiere project: the gzip magic, or a `<PremiereData>` document.
///
/// Cheap and allocation-free, for picking an importer before reading the whole file.
pub fn looks_like(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let text = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let text = text.iter().skip_while(|c| c.is_ascii_whitespace()).copied().collect::<Vec<u8>>();
    text.starts_with(b"<PremiereData") || text.starts_with(b"<?xml")
}

/// Read a Premiere project's structure.
///
/// Accepts the gzipped document Premiere writes and, for tests and hand-edited projects, the same
/// XML uncompressed.
pub fn read(bytes: &[u8]) -> Result<PrprojDocument> {
    let text = decompress(bytes)?;
    let doc = Document::parse(&text).map_err(|e| Error::Parse { format: "prproj", message: format!("not valid XML: {e}") })?;
    let root = doc.root_element();
    if root.tag_name().name() != "PremiereData" {
        return Err(Error::Parse { format: "prproj", message: "not a Premiere Pro project (expected a <PremiereData> document)".into() });
    }
    let index = Index::build(&doc)?;
    if index.objects.is_empty() {
        return Err(Error::Parse { format: "prproj", message: "the Premiere project has no objects".into() });
    }
    // Premiere lists `<Project ObjectRef="…"/>` first and the definition later; the stub has no
    // children and no name, so only the definition is the project.
    let Some(project) = doc.descendants().find(|n| is_definition(*n) && n.tag_name().name() == "Project") else {
        return Err(Error::Parse { format: "prproj", message: "the Premiere project has no <Project> object".into() });
    };

    let mut out = PrprojDocument { version: root.attribute("Version").map(str::to_string), name: child_text(project, "Name"), ..Default::default() };

    let mut unsupported = BTreeSet::new();
    for child in project.children().filter(Node::is_element) {
        if !PROJECT_CHILDREN.contains(&child.tag_name().name()) && unsupported.len() < MAX_LISTED {
            unsupported.insert(child.tag_name().name().to_string());
        }
    }
    out.unsupported = unsupported.into_iter().collect();

    for node in doc.descendants().filter(Node::is_element) {
        match node.tag_name().name() {
            "ClipProjectItem" if is_definition(node) => out.clip_items += 1,
            "MasterClip" if is_definition(node) => out.master_clips += 1,
            _ => {}
        }
    }

    let mut budget = MAX_HOPS;
    let mut seen = BTreeSet::new();
    for node in doc.descendants().filter(Node::is_element) {
        if node.tag_name().name() != "Sequence" || !is_definition(node) {
            continue;
        }
        let id = object_id(node).unwrap_or_default().to_string();
        if !id.is_empty() && !seen.insert(id.clone()) {
            continue;
        }
        out.sequences.push(sequence_census(node, &id, &index, &mut budget));
    }

    Ok(out)
}

/// Elements Premiere writes directly under `Project`; anything else is named in the report.
const PROJECT_CHILDREN: &[&str] = &[
    "Node",
    "Name",
    "RootProjectItem",
    "ProjectSettings",
    "MovieCompileSettings",
    "StillCompileSettings",
    "AudioCompileSettings",
    "CustomCompileSettings",
    "VideoPreviewCompileSettings",
    "ScratchDiskSettings",
    "IngestSettings",
    "ProjectWorkspace",
    "NextSequenceID",
    "NextID",
    "Properties",
];

/// Elements Premiere writes directly under `Sequence`; anything else is named in the report.
const SEQUENCE_CHILDREN: &[&str] = &["Node", "Name", "ID", "TrackGroups", "PersistentGroupContainer", "PreviewFormatIdentifier", "Properties"];

/// Whether an element defines an object (`ObjectID`/`ObjectUID`) rather than referring to one.
fn is_definition(node: Node<'_, '_>) -> bool {
    node.attribute("ObjectID").is_some() || node.attribute("ObjectUID").is_some()
}

/// The identifier an element defines, preferring the GUID Premiere uses for project items.
fn object_id<'a, 'input>(node: Node<'a, 'input>) -> Option<&'a str> {
    node.attribute("ObjectUID").or_else(|| node.attribute("ObjectID"))
}

/// Every object definition in the document, by both its numeric id and its GUID.
struct Index<'a, 'input> {
    objects: HashMap<&'a str, Node<'a, 'input>>,
}

impl<'a, 'input> Index<'a, 'input> {
    fn build(doc: &'a Document<'input>) -> Result<Self> {
        let mut objects: HashMap<&str, Node<'a, 'input>> = HashMap::new();
        // Only the top-level table: nested definitions (column lists and view state) reuse ids,
        // and an id inside one of them does not point at a top-level object.
        for node in doc.root_element().children().filter(Node::is_element) {
            for id in [node.attribute("ObjectID"), node.attribute("ObjectUID")].into_iter().flatten() {
                if objects.len() >= MAX_OBJECTS && !objects.contains_key(id) {
                    return Err(Error::Parse { format: "prproj", message: format!("the project has more than {MAX_OBJECTS} objects") });
                }
                objects.entry(id).or_insert(node);
            }
        }
        Ok(Self { objects })
    }

    /// Follow a reference element to the object it names, when the document defines one.
    fn follow(&self, node: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
        let id = node.attribute("ObjectRef").or_else(|| node.attribute("ObjectURef"))?;
        self.objects.get(id).copied()
    }

    /// The object an element names, or the element itself when it is already a definition.
    fn resolve(&self, node: Node<'a, 'input>) -> Node<'a, 'input> {
        self.follow(node).unwrap_or(node)
    }
}

/// Count one sequence's tracks and clip items by following its references.
fn sequence_census(node: Node<'_, '_>, id: &str, index: &Index<'_, '_>, budget: &mut usize) -> PrprojSequence {
    let mut out = PrprojSequence {
        name: child_text(node, "Name").unwrap_or_else(|| if id.is_empty() { "Sequence".to_string() } else { format!("Sequence {id}") }),
        ..Default::default()
    };
    let mut unsupported = BTreeSet::new();
    for child in node.children().filter(Node::is_element) {
        if !SEQUENCE_CHILDREN.contains(&child.tag_name().name()) && unsupported.len() < MAX_LISTED {
            unsupported.insert(child.tag_name().name().to_string());
        }
    }
    let Some(groups) = child(node, "TrackGroups") else {
        out.unsupported = unsupported.into_iter().collect();
        return out;
    };
    for group in groups.children().filter(Node::is_element) {
        if group.tag_name().name() != "TrackGroup" {
            if unsupported.len() < MAX_LISTED {
                unsupported.insert(group.tag_name().name().to_string());
            }
            continue;
        }
        let Some(second) = child(group, "Second") else { continue };
        let Some(target) = index.follow(second) else { continue };
        *budget = budget.saturating_sub(1);
        if *budget == 0 {
            break;
        }
        let tracks = count_tracks(target, index, &mut out.clip_items, budget);
        match target.tag_name().name() {
            "VideoTrackGroup" => out.video_tracks += tracks,
            "AudioTrackGroup" => out.audio_tracks += tracks,
            other => {
                out.clip_items = out.clip_items.saturating_sub(count_items_only(target, index));
                if unsupported.len() < MAX_LISTED {
                    unsupported.insert(other.to_string());
                }
            }
        }
    }
    out.unsupported = unsupported.into_iter().collect();
    out
}

/// Count the tracks a track group references, adding their clip items to `items`.
fn count_tracks(group: Node<'_, '_>, index: &Index<'_, '_>, items: &mut usize, budget: &mut usize) -> usize {
    let Some(track_group) = child(group, "TrackGroup") else { return 0 };
    let Some(tracks) = child(track_group, "Tracks") else { return 0 };
    let mut count = 0;
    for track in tracks.children().filter(Node::is_element) {
        if track.tag_name().name() != "Track" {
            continue;
        }
        count += 1;
        *budget = budget.saturating_sub(1);
        if *budget == 0 {
            break;
        }
        let object = index.resolve(track);
        *items += count_items_only(object, index);
    }
    count
}

/// Clip track items on one track: `ClipTrack → ClipItems → TrackItems → TrackItem → *ClipTrackItem`.
fn count_items_only(track: Node<'_, '_>, index: &Index<'_, '_>) -> usize {
    let Some(clip_track) = child(track, "ClipTrack") else { return 0 };
    let Some(clip_items) = child(clip_track, "ClipItems") else { return 0 };
    let Some(track_items) = child(clip_items, "TrackItems") else { return 0 };
    track_items
        .children()
        .filter(Node::is_element)
        .filter(|n| n.tag_name().name() == "TrackItem")
        .map(|n| index.resolve(n))
        .filter(|n| matches!(n.tag_name().name(), "VideoClipTrackItem" | "AudioClipTrackItem"))
        .count()
}

/// The first direct child element called `tag`.
fn child<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == tag)
}

/// The text of a direct child element called `tag`, trimmed.
fn child_text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    let text = child(node, tag)?.text()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Decompress the gzip container when there is one, and refuse anything larger than [`MAX_BYTES`].
fn decompress(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        let mut decoder = flate2::read::GzDecoder::new(bytes);
        // Read one byte past the cap so a document that is exactly at the cap still succeeds.
        let mut limited = (&mut decoder).take(MAX_BYTES as u64 + 1);
        limited.read_to_end(&mut out).map_err(|e| Error::Parse { format: "prproj", message: format!("the gzipped project could not be decompressed: {e}") })?;
        if out.len() > MAX_BYTES {
            return Err(Error::Parse { format: "prproj", message: format!("the project is larger than {MAX_BYTES} bytes once decompressed") });
        }
        String::from_utf8(out).map_err(|_| Error::Parse { format: "prproj", message: "the decompressed project is not UTF-8 text".into() })
    } else {
        let text = String::from_utf8_lossy(bytes).into_owned();
        Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
    }
}

// ---------------------------------------------------------------------------------------------
// Import: the timeline a project holds
// ---------------------------------------------------------------------------------------------

/// Read a Premiere project into a project fragment: one sequence per `Sequence`, with its clips
/// placed where the project puts them.
///
/// Times are Premiere's own ticks, which are [`TICKS_PER_SECOND`], so a stored value is a
/// [`Tick`] unchanged and no rounding happens anywhere. Everything the reader cannot represent —
/// transitions, effect components, time remapping, nested sequences, caption tracks — is named in
/// the report instead of being guessed at.
pub fn import(bytes: &[u8], opts: &ImportOptions) -> Result<(Imported, Report)> {
    let text = decompress(bytes)?;
    let doc = Document::parse(&text).map_err(|e| Error::Parse { format: "prproj", message: format!("not valid XML: {e}") })?;
    let root = doc.root_element();
    if root.tag_name().name() != "PremiereData" {
        return Err(Error::Parse { format: "prproj", message: "not a Premiere Pro project (expected a <PremiereData> document)".into() });
    }
    let index = Index::build(&doc)?;
    let mut report = Report::default();
    let name = opts
        .name
        .clone()
        .or_else(|| doc.descendants().find(|n| is_definition(*n) && n.tag_name().name() == "Project").and_then(|p| child_text(p, "Name")))
        .unwrap_or_else(|| "Premiere project".to_string());
    let mut defs: HashMap<String, Node<'_, '_>> = HashMap::new();
    for node in doc.descendants().filter(Node::is_element) {
        if node.tag_name().name() == "Sequence"
            && is_definition(node)
            && let Some(id) = object_id(node)
        {
            defs.entry(id.to_string()).or_insert(node);
        }
    }
    let mut b = Builder::new(&name);
    let mut seen = BTreeSet::new();
    for node in doc.descendants().filter(Node::is_element) {
        if node.tag_name().name() != "Sequence" || !is_definition(node) {
            continue;
        }
        let id = object_id(node).unwrap_or_default().to_string();
        if !id.is_empty() && !seen.insert(id.clone()) {
            continue;
        }
        if let Some(seq) = import_sequence(node, &index, &mut b, opts, &mut report, &defs) {
            b.top.push(seq);
        }
    }
    if b.p.items.is_empty() {
        return Err(Error::Parse { format: "prproj", message: "the project has no sequence that could be read".into() });
    }
    Ok((Imported { project: b.p, sequences: b.top }, report))
}

/// The first descendant element called `tag`: Premiere nests a class's layers differently between
/// releases, so a path is matched by name inside the object rather than by depth.
fn first_desc<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    node.descendants().find(|n| n.is_element() && n.tag_name().name() == tag)
}

/// An integer stored in a direct or nested child element.
fn first_i64(node: Node<'_, '_>, tag: &str) -> Option<i64> {
    first_desc(node, tag)?.text()?.trim().parse().ok()
}

/// A boolean child: Premiere writes `true`/`false` and, in older projects, `1`/`0`.
fn first_bool(node: Node<'_, '_>, tag: &str) -> bool {
    matches!(first_desc(node, tag).and_then(|n| n.text()).map(str::trim), Some("true" | "1"))
}

/// `FrameRate` is stored as ticks per frame; the rate is a second divided by it.
fn rate_from_frame_ticks(ticks: i64) -> Option<FrameRate> {
    if ticks <= 0 {
        return None;
    }
    let divisor = gcd(TICKS_PER_SECOND, ticks);
    Some(FrameRate::new(TICKS_PER_SECOND / divisor, ticks / divisor))
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs().max(1) } else { gcd(b, a % b) }
}

/// A sequence's frame rate and picture size, from its video track group.
fn sequence_format(node: Node<'_, '_>, index: &Index<'_, '_>) -> Option<(FrameRate, u32, u32)> {
    let groups = child(node, "TrackGroups")?;
    for group in groups.children().filter(Node::is_element) {
        if group.tag_name().name() != "TrackGroup" {
            continue;
        }
        let target = index.follow(child(group, "Second")?)?;
        if target.tag_name().name() != "VideoTrackGroup" {
            continue;
        }
        let rate = first_i64(target, "FrameRate").and_then(rate_from_frame_ticks)?;
        let rect = first_desc(target, "FrameRect").and_then(|n| n.text()).map(str::to_string);
        let numbers: Vec<i64> = rect.as_deref().unwrap_or("").split(',').filter_map(|p| p.trim().parse().ok()).collect();
        let (width, height) = match numbers.as_slice() {
            [_, _, w, h] if *w > 0 && *h > 0 => (*w as u32, *h as u32),
            _ => (1920, 1080),
        };
        return Some((rate, width, height));
    }
    None
}

/// One clip as the project stores it.
struct PlacedItem {
    media: String,
    name: String,
    start: Tick,
    duration: Tick,
    source_in: Tick,
    speed: f64,
    reversed: bool,
    link: Option<String>,
    /// The label colour the project gives the clip, when it has one.
    label: Option<Label>,
    /// The markers on the clip.
    markers: Vec<Marker>,
    /// The sequence this clip stands for, when it is a nested sequence rather than media.
    nested: Option<String>,
    /// The clip's effect chain, mapped onto the project's effects when it is placed.
    components: Vec<Component>,
    /// The speed ramp's keyframes: time in ticks and speed as a percentage.
    speed_keys: Vec<(i64, f64)>,
}

/// Report a line the interface can also say in another language: `code` names what happened and
/// `subject` names what it happened to. The English message stays as it is for logs and tests.
fn warn_coded(report: &mut Report, code: &str, subject: impl Into<String>, message: impl Into<String>) {
    report.push_coded(crate::Level::Warning, code, subject, message);
}

/// Read one track item into a [`PlacedItem`], or say why it cannot be placed.
fn read_item(node: Node<'_, '_>, index: &Index<'_, '_>, b: &mut Builder, report: &mut Report) -> Option<PlacedItem> {
    let item = index.resolve(node);
    let track_item = first_desc(item, "TrackItem").unwrap_or(item);
    let start = first_i64(track_item, "Start").unwrap_or(0);
    let end = first_i64(track_item, "End").unwrap_or(start);
    if end <= start {
        return None;
    }
    // Premiere writes the SubClip beside the TrackItem layer, not inside it.
    let sub = first_desc(item, "SubClip").map(|n| index.resolve(n));
    let name = sub.and_then(|s| child_text(s, "Name")).or_else(|| child_text(track_item, "Name")).unwrap_or_else(|| "Clip".to_string());
    let Some(sub) = sub else {
        warn_coded(report, "prproj.clip.no_subclip", &name, format!("\"{name}\" has no clip behind it; skipped"));
        return None;
    };
    let Some(clip) = child(sub, "Clip").map(|n| index.resolve(n)) else {
        warn_coded(report, "prproj.clip.no_clip", &name, format!("\"{name}\" has no clip; skipped"));
        return None;
    };
    if let Some(nested) = nested_sequence_id(clip, index).filter(|_| is_nested_sequence(clip, index)) {
        return Some(PlacedItem {
            media: String::new(),
            name,
            start: Tick(start),
            duration: Tick(end - start),
            source_in: Tick(first_i64(clip, "InPoint").unwrap_or(0)),
            speed: 1.0,
            reversed: false,
            link: object_id(sub).map(str::to_string),
            label: label_of(clip),
            markers: read_markers(clip, index, b),
            nested: Some(nested),
            components: read_components(item, index),
            speed_keys: read_speed_keyframes(clip, index),
        });
    }
    let Some(media) = clip_media_path(clip, index) else {
        warn_coded(report, "prproj.clip.no_media", &name, format!("\"{name}\" is not backed by a media file (a generator or an unread source); skipped"));
        return None;
    };
    let speed = child_text(clip, "PlaybackSpeed").and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0).unwrap_or(1.0);
    let in_point = first_i64(clip, "InPoint").unwrap_or(0);
    let source_in = if (speed - 1.0).abs() < f64::EPSILON { in_point } else { (in_point as f64 / speed) as i64 };
    let link = object_id(sub).map(str::to_string);
    Some(PlacedItem {
        media,
        name,
        start: Tick(start),
        duration: Tick(end - start),
        source_in: Tick(source_in),
        speed,
        reversed: first_bool(clip, "PlayBackwards"),
        link,
        label: label_of(clip),
        markers: read_markers(clip, index, b),
        nested: None,
        components: read_components(item, index),
        speed_keys: read_speed_keyframes(clip, index),
    })
}

/// A clip's speed ramp: `TimeRemapping` → a `Keyframes` component param whose entries are
/// `time,value,…` — the time in ticks along the clip and the value a speed percentage.
fn read_speed_keyframes(clip: Node<'_, '_>, index: &Index<'_, '_>) -> Vec<(i64, f64)> {
    let Some(param) = first_desc(clip, "TimeRemapping").map(|n| index.resolve(n)).and_then(|t| first_desc(t, "Keyframes")).map(|n| index.resolve(n)) else {
        return Vec::new();
    };
    let Some(text) = first_desc(param, "Keyframes").and_then(|n| n.text()) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in text.split(';') {
        let mut fields = entry.split(',');
        let (Some(time), Some(value)) = (fields.next(), fields.next()) else { continue };
        let (Ok(time), Ok(value)) = (time.trim().parse::<i64>(), value.trim().parse::<f64>()) else { continue };
        out.push((time, value));
    }
    out
}

/// The media file behind a clip: `Clip/Source` → media source → `Media/FilePath`.
///
/// `None` covers the three sources that are not a file: a nested sequence, a generator (bars,
/// black, an adjustment layer, whose `FilePath` is a number), and a source the project does not
/// define. Each is named in the report by the caller.
fn clip_media_path(clip: Node<'_, '_>, index: &Index<'_, '_>) -> Option<String> {
    let source = first_desc(clip, "Source").map(|n| index.resolve(n))?;
    if first_desc(source, "SequenceSource").is_some() {
        return None;
    }
    let media = first_desc(source, "Media").map(|n| index.resolve(n))?;
    // A linked file has `FilePath`; a project that never linked one keeps only the path relative
    // to the project, and an unlinked import keeps the name it was brought in under.
    if let Some(path) = child_text(media, "FilePath").filter(|p| p.contains(['/', '\\'])) {
        return Some(path);
    }
    child_text(media, "RelativePath").or_else(|| child_text(media, "Title"))
}

/// Whether a clip's source is another sequence of the project.
fn is_nested_sequence(clip: Node<'_, '_>, index: &Index<'_, '_>) -> bool {
    first_desc(clip, "Source").map(|n| index.resolve(n)).and_then(|source| first_desc(source, "SequenceSource")).is_some()
}

/// Markers on a sequence or a clip item: `MarkerOwner` → `Markers` → `Marker` pairs, where each
/// pair's `Second` names a `Marker` object holding a `DVAMarker` JSON blob.
fn read_markers(node: Node<'_, '_>, index: &Index<'_, '_>, b: &mut Builder) -> Vec<Marker> {
    let Some(list) = first_desc(node, "MarkerOwner").and_then(|owner| first_desc(owner, "Markers")).map(|m| index.resolve(m)) else { return Vec::new() };
    // The reference points at a `Markers` object that wraps the list (sometimes in another
    // `Markers`), so the entries are found by name inside it rather than at a fixed depth.
    let mut out = Vec::new();
    for pair in list.descendants().filter(|n| n.is_element() && n.tag_name().name() == "Marker" && child(*n, "Second").is_some()) {
        let Some(object) = child(pair, "Second").and_then(|n| index.follow(n)) else { continue };
        let Some(blob) = first_desc(object, "DVAMarker").and_then(|n| n.text()).and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()) else {
            continue;
        };
        let Some(marker) = blob.get("DVAMarker") else { continue };
        let ticks = |key: &str| marker.get(key).and_then(|v| v.get("ticks")).and_then(serde_json::Value::as_i64);
        let start = ticks("mStartTime").unwrap_or(0);
        out.push(Marker {
            url: String::new(),
            author: String::new(),
            custom_color: None,
            id: MarkerId(b.alloc()),
            start: Tick(start),
            duration: Tick(ticks("mDuration").unwrap_or(0).max(0)),
            name: marker.get("mName").and_then(serde_json::Value::as_str).unwrap_or("").to_string(),
            comment: marker.get("mComment").and_then(serde_json::Value::as_str).unwrap_or("").to_string(),
            kind: marker_kind(marker.get("mType").and_then(serde_json::Value::as_str)),
            color: marker_color(marker).unwrap_or(Label::Green),
        });
    }
    out.sort_by_key(|m| m.start);
    out
}

/// A marker's kind from the name Premiere stores for it.
fn marker_kind(name: Option<&str>) -> MarkerKind {
    match name {
        Some("Chapter") => MarkerKind::Chapter,
        Some("Segmentation") => MarkerKind::Segmentation,
        Some("WebLink") => MarkerKind::WebLink,
        Some("FlashCue") => MarkerKind::FlashCue,
        _ => MarkerKind::Comment,
    }
}

/// A marker's colour: Premiere keeps it on a colour cue's `mValue` JSON, not on the marker itself.
fn marker_color(marker: &serde_json::Value) -> Option<Label> {
    fn find(value: &serde_json::Value) -> Option<i64> {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(index) = map.get("color").and_then(serde_json::Value::as_i64) {
                    return Some(index);
                }
                map.values().find_map(find)
            }
            serde_json::Value::Array(items) => items.iter().find_map(find),
            serde_json::Value::String(text) => serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| find(&v)),
            _ => None,
        }
    }
    find(marker).and_then(|index| usize::try_from(index).ok()).and_then(|index| Label::ALL.get(index).copied())
}

/// A clip's label colour: Premiere stores the index in the item's node properties.
fn label_of(node: Node<'_, '_>) -> Option<Label> {
    let text = first_desc(node, "asl.clip.label.name").or_else(|| first_desc(node, "Column.PropertyText.Label"))?.text()?.trim().to_string();
    // `BE.Prefs.LabelColors.3` names the colour by index; a project item stores the bare index.
    let index = text.rsplit('.').next()?.parse::<i64>().ok()?;
    usize::try_from(index).ok().and_then(|index| Label::ALL.get(index).copied())
}

/// Every clip item in a sequence, whatever track it is on.
fn sequence_clip_items<'a, 'i>(node: Node<'a, 'i>, index: &Index<'a, 'i>) -> Vec<Node<'a, 'i>> {
    let mut out = Vec::new();
    let Some(groups) = child(node, "TrackGroups") else { return out };
    for group in groups.children().filter(Node::is_element) {
        if group.tag_name().name() != "TrackGroup" {
            continue;
        }
        let Some(target) = child(group, "Second").and_then(|n| index.follow(n)) else { continue };
        let Some(tracks) = child(target, "TrackGroup").and_then(|g| child(g, "Tracks")) else { continue };
        for track in tracks.children().filter(Node::is_element).filter(|n| n.tag_name().name() == "Track") {
            let object = index.resolve(track);
            let Some(items) = child(object, "ClipTrack").and_then(|c| child(c, "ClipItems")).and_then(|c| child(c, "TrackItems")) else { continue };
            out.extend(items.children().filter(Node::is_element).filter(|n| n.tag_name().name() == "TrackItem"));
        }
    }
    out
}

/// The sequence a nested clip item points at.
fn nested_sequence_id(clip: Node<'_, '_>, index: &Index<'_, '_>) -> Option<String> {
    let source = first_desc(clip, "Source").map(|n| index.resolve(n))?;
    let sequence = first_desc(source, "SequenceSource").and_then(|s| first_desc(s, "Sequence"))?;
    sequence.attribute("ObjectURef").or_else(|| sequence.attribute("ObjectRef")).map(str::to_string)
}

/// How deep a nested sequence may go before the reader stops: each level is a real recursion.
const MAX_NEST_DEPTH: usize = 8;

/// Read one sequence: its tracks and the clips on them.
fn import_sequence<'a, 'i>(
    node: Node<'a, 'i>,
    index: &Index<'a, 'i>,
    b: &mut Builder,
    opts: &ImportOptions,
    report: &mut Report,
    defs: &HashMap<String, Node<'a, 'i>>,
) -> Option<ItemId> {
    let name = child_text(node, "Name").unwrap_or_else(|| "Sequence".to_string());
    let Some((rate, width, height)) = sequence_format(node, index) else {
        warn_coded(report, "prproj.sequence.no_video_tracks", &name, format!("sequence \"{name}\" has no video track group; skipped"));
        return None;
    };
    let settings = settings_for(rate, width, height, false);
    let id = b.reserve_sequence(&name, settings.clone(), None);
    let mut seq = empty_sequence(settings.clone());
    let mut links: HashMap<String, u64> = HashMap::new();
    if let Some(groups) = child(node, "TrackGroups") {
        for group in groups.children().filter(Node::is_element) {
            if group.tag_name().name() != "TrackGroup" {
                continue;
            }
            let Some(target) = child(group, "Second").and_then(|n| index.follow(n)) else { continue };
            let kind = match target.tag_name().name() {
                "VideoTrackGroup" => TrackKind::Video,
                "AudioTrackGroup" => TrackKind::Audio,
                other => {
                    warn_coded(
                        report,
                        "prproj.sequence.track_group_not_imported",
                        other.to_string(),
                        format!("sequence \"{name}\" has a {other}, which is not imported"),
                    );
                    continue;
                }
            };
            import_tracks(target, kind, &mut seq, &settings, b, index, opts, report, &mut links, defs);
        }
    }
    seq.markers = read_markers(node, index, b);
    b.put_sequence(id, seq);
    Some(id)
}

/// One component of a clip's effect chain, as the project stores it.
struct Component {
    /// The effect key: `adbe motion` reads as `motion`.
    key: String,
    /// The name to show when the effect has no equivalent here.
    name: String,
    /// Parameter values by lowercase parameter name.
    params: HashMap<String, String>,
}

/// A clip's effect chain: `ClipTrackItem/ComponentOwner/Components`, each entry a component whose
/// parameters are `*ComponentParam` objects with a `Name` and a `CurrentValue`.
fn read_components(item: Node<'_, '_>, index: &Index<'_, '_>) -> Vec<Component> {
    let Some(components) = first_desc(item, "ComponentOwner").and_then(|owner| first_desc(owner, "Components")) else { return Vec::new() };
    let mut out = Vec::new();
    for pair in components.children().filter(Node::is_element) {
        let object = index.resolve(child(pair, "Second").and_then(|n| index.follow(n)).unwrap_or(pair));
        let raw = first_desc(object, "MatchName").and_then(|n| n.text()).map(str::to_string).or_else(|| child_text(object, "Name")).unwrap_or_default();
        let raw = raw.trim().to_ascii_lowercase();
        let key = raw.strip_prefix("ae.").unwrap_or(&raw).strip_prefix("adbe ").unwrap_or(&raw).trim().to_string();
        let name = child_text(object, "Name").unwrap_or_else(|| key.clone());
        let mut params = HashMap::new();
        for node in object.descendants().filter(Node::is_element) {
            if !node.tag_name().name().ends_with("ComponentParam") {
                continue;
            }
            let param = index.resolve(node);
            let Some(param_name) = child_text(param, "Name") else { continue };
            let Some(value) = child_text(param, "CurrentValue").or_else(|| child_text(param, "StartKeyframe")) else { continue };
            params.insert(param_name.trim().to_ascii_lowercase(), value);
        }
        out.push(Component { key, name, params });
    }
    out
}

/// A point parameter's value, stored as `x:y`.
fn point_value(text: &str) -> Option<filmcraft_geom::Vec2> {
    let (x, y) = text.trim().split_once(':')?;
    Some(filmcraft_geom::Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn number_value(text: &str) -> Option<f64> {
    text.trim().trim_end_matches('.').parse().ok()
}

/// Set one parameter of an intrinsic effect the clip already carries.
fn set_param(clip: &mut filmcraft_project::TrackItem, effect: &str, id: &str, value: filmcraft_project::ParamValue) {
    if let Some(instance) = clip.effects.iter_mut().find(|e| e.effect == effect) {
        instance.params.insert(id.to_string(), filmcraft_project::Param::new(value));
    }
}

/// Apply the clip's effect controls: Motion and Opacity map onto the intrinsics every clip has.
/// A component with no equivalent is named in the report instead of being dropped silently.
fn apply_components(clip: &mut filmcraft_project::TrackItem, components: &[Component], frame: (u32, u32), report: &mut Report) {
    for component in components {
        match component.key.as_str() {
            "motion" => {
                // Premiere's Position is in pixels from the frame's centre; the project stores it
                // from the frame's top-left.
                let (w, h) = (frame.0 as f64, frame.1 as f64);
                if let Some(p) = component.params.get("position").and_then(|v| point_value(v)) {
                    set_param(clip, "motion", "position", filmcraft_project::ParamValue::Vec2(filmcraft_geom::Vec2::new(w / 2.0 + p.x, h / 2.0 + p.y)));
                }
                if let Some(v) = component.params.get("scale").and_then(|v| number_value(v)) {
                    set_param(clip, "motion", "scale", filmcraft_project::ParamValue::Float(v));
                }
                if let Some(v) = component.params.get("rotation").and_then(|v| number_value(v)) {
                    set_param(clip, "motion", "rotation", filmcraft_project::ParamValue::Float(v));
                }
                if let Some(p) = component.params.get("anchor point").and_then(|v| point_value(v)) {
                    set_param(clip, "motion", "anchor", filmcraft_project::ParamValue::Vec2(p));
                }
                if let Some(v) = component.params.get("uniform scale") {
                    set_param(clip, "motion", "uniform_scale", filmcraft_project::ParamValue::Bool(matches!(v.trim(), "true" | "1")));
                }
                if let Some(v) = component.params.get("anti-flicker filter").and_then(|v| number_value(v)) {
                    set_param(clip, "motion", "anti_flicker", filmcraft_project::ParamValue::Float(v));
                }
            }
            "opacity" => {
                if let Some(v) = component.params.get("opacity").and_then(|v| number_value(v)) {
                    set_param(clip, "opacity", "opacity", filmcraft_project::ParamValue::Float(v));
                }
            }
            _ => {
                let name = component.name.trim();
                if !name.is_empty() {
                    warn_coded(report, "prproj.effect.unsupported", name.to_string(), format!("effect \"{name}\" is not supported and was skipped"));
                }
            }
        }
    }
}

/// A transition on a track: `ClipTrack/TransitionItems/TrackItems/TrackItem` → a transition object
/// whose component chain names the effect (Cross Dissolve, Dip to Black, …) and carries its range.
fn read_transition(node: Node<'_, '_>, index: &Index<'_, '_>, b: &mut Builder, report: &mut Report) -> Option<filmcraft_project::Transition> {
    let object = index.resolve(node);
    let start = first_i64(object, "Start").unwrap_or(0);
    let end = first_i64(object, "End").unwrap_or(start);
    if end <= start {
        return None;
    }
    // The transition names itself in `DisplayName` (and in a match name such as
    // `AE.ADBE Cross Dissolve New`); older projects only carry the component chain.
    let named = child_text(object, "DisplayName").or_else(|| match_name(object));
    let components = read_components(object, index);
    let name = named
        .or_else(|| components.iter().find(|c| filmcraft_project::effect::find_effect_by_name(&c.name).is_some_and(|d| !d.intrinsic)).map(|c| c.name.clone()));
    let Some(name) = name else {
        warn_coded(report, "prproj.transition.no_name", "", "a transition has no readable name and was skipped");
        return None;
    };
    let Some(def) = filmcraft_project::effect::find_effect_by_name(&name).filter(|d| !d.intrinsic) else {
        warn_coded(report, "prproj.transition.unsupported", name.to_string(), format!("transition \"{name}\" is not supported and was skipped"));
        return None;
    };
    // `Alignment` is where the cut sits inside the transition's range.
    let alignment = first_i64(object, "Alignment").unwrap_or((end - start) / 2);
    let align = match alignment {
        a if a <= (end - start) / 4 => filmcraft_project::TransitionAlign::StartAtCut,
        a if a >= (end - start) * 3 / 4 => filmcraft_project::TransitionAlign::EndAtCut,
        _ => filmcraft_project::TransitionAlign::CenterAtCut,
    };
    Some(filmcraft_project::Transition {
        id: filmcraft_project::TransitionId(b.alloc()),
        effect: def.instance(),
        start: Tick(start),
        duration: Tick(end - start),
        from: None,
        to: None,
        align,
        reverse: false,
    })
}

/// A transition's match name with Premiere's prefixes and the `New` suffix removed.
fn match_name(node: Node<'_, '_>) -> Option<String> {
    let raw = first_desc(node, "MatchName")?.text()?.trim().to_string();
    let name = raw.strip_prefix("AE.").unwrap_or(&raw).strip_prefix("ADBE ").unwrap_or(&raw).trim_end_matches(" New").trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Attach a transition to the clips it sits between on its track.
fn link_transition(track: &mut filmcraft_project::Track, t: &mut filmcraft_project::Transition) {
    let (cut, end) = (t.start, t.end());
    t.from = track.items.iter().filter(|i| i.end() >= cut && i.start < cut).max_by_key(|i| i.start).map(|i| i.id);
    t.to = track.items.iter().filter(|i| i.start >= cut && i.start < end).min_by_key(|i| i.start).map(|i| i.id);
}

/// Place one clip on a track: its media item, its position, and what travels with it.
#[allow(clippy::too_many_arguments)]
fn place(
    b: &mut Builder,
    kind: TrackKind,
    track: &mut filmcraft_project::Track,
    settings: &filmcraft_project::SequenceSettings,
    opts: &ImportOptions,
    links: &mut HashMap<String, u64>,
    p: &PlacedItem,
    start: Tick,
    duration: Tick,
    source_in: Tick,
    report: &mut Report,
) {
    let key = format!("file:{}", p.media);
    let path = crate::common::resolve_path(&p.media, opts.base_dir.as_deref());
    let spec = MediaSpec { duration: None, video: Some((settings.width, settings.height, settings.frame_rate)), audio: None, start_tc: None, kind: None };
    let item = b.file_media(&key, &p.name, &path, &spec, None);
    let mut clip = b.clip(item, kind, &p.name, start, duration, source_in);
    clip.speed = p.speed;
    clip.reverse = p.reversed;
    if let Some(label) = p.label {
        clip.label = label;
    }
    clip.markers = p.markers.clone();
    apply_components(&mut clip, &p.components, (settings.width, settings.height), report);
    if !p.speed_keys.is_empty() {
        if let Some(instance) = clip.effects.iter_mut().find(|e| e.effect == "time_remap") {
            let mut param = filmcraft_project::Param::new(filmcraft_project::ParamValue::Float(p.speed_keys[0].1));
            for (time, value) in &p.speed_keys {
                param.keyframes.push(filmcraft_project::Keyframe::new(Tick(*time), filmcraft_project::ParamValue::Float(*value)));
            }
            instance.params.insert("speed".to_string(), param);
        }
        warn_coded(
            report,
            "prproj.speed_ramp.linear",
            "",
            "a speed ramp was imported as linear speed keyframes; Premiere's easing between them is not carried",
        );
    }
    if let Some(key) = &p.link {
        let next = links.len() as u64 + 1;
        clip.link = Some(*links.entry(key.clone()).or_insert(next));
    }
    track.items.push(clip);
}

/// Place a nested sequence's clips on the timeline: each clip lands where the project puts it in
/// the nested sequence, trimmed to the in and out points the outer clip shows, and the sequence is
/// named in the report so it is clear what was flattened.
#[allow(clippy::too_many_arguments)]
fn flatten<'a, 'i>(
    p: &PlacedItem,
    defs: &HashMap<String, Node<'a, 'i>>,
    index: &Index<'a, 'i>,
    b: &mut Builder,
    opts: &ImportOptions,
    report: &mut Report,
    seq: &mut filmcraft_project::Sequence,
    kind: TrackKind,
    track: usize,
    settings: &filmcraft_project::SequenceSettings,
    links: &mut HashMap<String, u64>,
    depth: usize,
) {
    let Some(id) = p.nested.as_deref() else { return };
    if depth >= MAX_NEST_DEPTH {
        warn_coded(
            report,
            "prproj.nest.too_deep",
            &p.name,
            format!("nested sequence \"{}\" is more than {MAX_NEST_DEPTH} levels deep; its clips were not placed", p.name),
        );
        return;
    }
    let Some(inner) = defs.get(id).copied() else {
        warn_coded(report, "prproj.nest.undefined", &p.name, format!("\"{}\" is a nested sequence the project does not define; skipped", p.name));
        return;
    };
    warn_coded(report, "prproj.nest.flattened", &p.name, format!("nested sequence \"{}\" was flattened onto the timeline", p.name));
    let (window_start, window_end) = (p.source_in.0, p.source_in.0 + p.duration.0);
    let offset = p.start.0 - p.source_in.0;
    let mut items = Vec::new();
    for node in sequence_clip_items(inner, index) {
        let Some(mut c) = read_item(node, index, b, report) else { continue };
        let (start, end) = (c.start.0, c.start.0 + c.duration.0);
        let (s, e) = (start.max(window_start), end.min(window_end));
        if e <= s {
            continue;
        }
        c.start = Tick(offset + s);
        c.duration = Tick(e - s);
        c.source_in = Tick(c.source_in.0 + (s - start));
        items.push(c);
    }
    for c in items.iter().filter(|c| c.nested.is_some()) {
        flatten(c, defs, index, b, opts, report, seq, kind, track, settings, links, depth + 1);
    }
    let target = &mut seq.tracks_mut(kind)[track];
    for c in items.iter().filter(|c| c.nested.is_none()) {
        place(b, kind, target, settings, opts, links, c, c.start, c.duration, c.source_in, report);
    }
}

/// Read one track group's tracks into `seq`.
#[allow(clippy::too_many_arguments)]
fn import_tracks<'a, 'i>(
    group: Node<'a, 'i>,
    kind: TrackKind,
    seq: &mut filmcraft_project::Sequence,
    settings: &filmcraft_project::SequenceSettings,
    b: &mut Builder,
    index: &Index<'a, 'i>,
    opts: &ImportOptions,
    report: &mut Report,
    links: &mut HashMap<String, u64>,
    defs: &HashMap<String, Node<'a, 'i>>,
) {
    let Some(tracks) = child(group, "TrackGroup").and_then(|g| child(g, "Tracks")) else { return };
    let mut number = 0usize;
    for track in tracks.children().filter(Node::is_element) {
        if track.tag_name().name() != "Track" {
            continue;
        }
        let object = index.resolve(track);
        let mut placed = Vec::new();
        let mut transition_nodes = Vec::new();
        if let Some(clip_items) = child(object, "ClipTrack").and_then(|c| child(c, "ClipItems")).and_then(|c| child(c, "TrackItems")) {
            for item in clip_items.children().filter(Node::is_element).filter(|n| n.tag_name().name() == "TrackItem") {
                // A transition attached to a clip is a `HeadTransition`/`TailTransition` beside
                // it; the two clips it joins both name it, so the same object is collected twice.
                let clip = index.resolve(item);
                for tag in ["HeadTransition", "TailTransition"] {
                    if let Some(t) = first_desc(clip, tag).and_then(|n| index.follow(n)) {
                        transition_nodes.push(t);
                    }
                }
                if let Some(p) = read_item(item, index, b, report) {
                    placed.push(p);
                }
            }
        }
        if let Some(items) = child(object, "ClipTrack").and_then(|c| child(c, "TransitionItems")).and_then(|c| child(c, "TrackItems")) {
            for item in items.children().filter(Node::is_element).filter(|n| n.tag_name().name() == "TrackItem") {
                transition_nodes.push(index.resolve(item));
            }
        }
        // One transition object is named by the track list and by both clips it joins: read each
        // object once.
        let mut transitions = Vec::new();
        let mut seen_transitions = BTreeSet::new();
        for node in transition_nodes {
            if !seen_transitions.insert(object_id(node).unwrap_or_default().to_string()) {
                continue;
            }
            if let Some(t) = read_transition(node, index, b, report) {
                transitions.push(t);
            }
        }
        number += 1;
        if !b.ensure_tracks(seq, kind, number) {
            warn_coded(
                report,
                "prproj.sequence.too_many_tracks",
                format!("{kind:?}"),
                format!("the sequence has more than {} {kind:?} tracks; the extra tracks were not imported", number - 1),
            );
            return;
        }
        for p in placed.iter().filter(|p| p.nested.is_some()) {
            flatten(p, defs, index, b, opts, report, seq, kind, number - 1, settings, links, 0);
        }
        let track = &mut seq.tracks_mut(kind)[number - 1];
        for p in placed.iter().filter(|p| p.nested.is_none()) {
            place(b, kind, track, settings, opts, links, p, p.start, p.duration, p.source_in, report);
        }
        for mut t in transitions {
            link_transition(track, &mut t);
            track.transitions.push(t);
        }
        track.sort();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// A project in the shape Premiere writes: a reference stub for the project, a real project
    /// object, a sequence referencing a video and an audio track group, and track items behind
    /// references. Every value here is invented for the test.
    const PROJECT: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" Version="33">
    <Name>Holiday</Name>
    <RootProjectItem ObjectURef="root-item"/>
    <ProjectSettings ObjectRef="3"/>
  </Project>
  <RootProjectItem ObjectUID="root-item" ClassID="c-root" Version="1">
    <ProjectItem Version="1"><Name>Holiday</Name></ProjectItem>
  </RootProjectItem>
  <ClipProjectItem ObjectUID="clip-a" ClassID="c-clip" Version="1"><Name>beach.mp4</Name></ClipProjectItem>
  <MasterClip ObjectID="40" ClassID="c-master" Version="1"><Name>beach.mp4</Name></MasterClip>
  <Sequence ObjectUID="seq-1" ClassID="c-seq" Version="11">
    <Name>Cut 1</Name>
    <TrackGroups Version="1">
      <TrackGroup Version="1" Index="0"><First/><Second ObjectRef="174"/></TrackGroup>
      <TrackGroup Version="1" Index="1"><First/><Second ObjectRef="175"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <Sequence ObjectURef="seq-1"/>
  <AudioTrackGroup ObjectID="174" ClassID="c-audio-group" Version="6">
    <TrackGroup Version="1"><Tracks Version="1"><Track Index="0" ObjectURef="a0"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoTrackGroup ObjectID="175" ClassID="c-video-group" Version="10">
    <TrackGroup Version="1">
      <Tracks Version="1"><Track Index="0" ObjectURef="v0"/><Track Index="1" ObjectURef="v1"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <AudioClipTrack ObjectUID="a0" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="22"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoClipTrack ObjectUID="v0" Version="1">
    <ClipTrack Version="2">
      <ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="13"/><TrackItem Index="1" ObjectRef="14"/></TrackItems></ClipItems>
      <TransitionItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="21"/></TrackItems></TransitionItems>
    </ClipTrack>
  </VideoClipTrack>
  <VideoClipTrack ObjectUID="v1" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"/></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13" ClassID="c-item" Version="5"/>
  <VideoClipTrackItem ObjectID="14" ClassID="c-item" Version="5"/>
  <AudioClipTrackItem ObjectID="22" ClassID="c-item" Version="5"/>
  <VideoTransition ObjectID="21" ClassID="c-transition" Version="1"/>
</PremiereData>
"#;

    fn gzip(text: &str) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(text.as_bytes()).expect("writing to a Vec cannot fail");
        encoder.finish().expect("finishing a Vec encoder cannot fail")
    }

    #[test]
    fn reads_a_gzipped_project() {
        let doc = read(&gzip(PROJECT)).expect("a gzipped project is read");
        assert_eq!(doc.version.as_deref(), Some("3"));
        assert_eq!(doc.name.as_deref(), Some("Holiday"), "the definition's name, not the stub's");
        assert_eq!(doc.clip_items, 1, "one ClipProjectItem definition");
        assert_eq!(doc.master_clips, 1, "one MasterClip definition");
        assert_eq!(doc.sequences.len(), 1, "the Sequence reference is not a second sequence");
        let seq = &doc.sequences[0];
        assert_eq!(seq.name, "Cut 1");
        assert_eq!(seq.video_tracks, 2);
        assert_eq!(seq.audio_tracks, 1);
        assert_eq!(seq.clip_items, 3, "two video clip items and one audio clip item, transitions excluded");
        assert!(seq.unsupported.is_empty(), "every element in the fixture is mapped: {:?}", seq.unsupported);
    }

    #[test]
    fn reads_the_same_project_uncompressed() {
        let compressed = read(&gzip(PROJECT)).expect("gzipped");
        let plain = read(PROJECT.as_bytes()).expect("plain XML");
        assert_eq!(compressed, plain);
    }

    #[test]
    fn detects_a_project_without_reading_it() {
        assert!(looks_like(&gzip(PROJECT)));
        assert!(looks_like(PROJECT.as_bytes()));
        assert!(looks_like(format!("\u{feff}  {PROJECT}").as_bytes()));
        assert!(!looks_like(b"TITLE: an EDL\n"));
        assert!(!looks_like(b"<xmeml version=\"5\"></xmeml>"));
    }

    #[test]
    fn refuses_a_document_that_is_not_a_project() {
        let err = read(b"<xmeml version=\"5\"></xmeml>").expect_err("not a PremiereData document");
        assert!(err.to_string().contains("PremiereData"), "{err}");
        let err = read(b"not xml at all").expect_err("not XML");
        assert!(err.to_string().contains("not valid XML"), "{err}");
    }

    #[test]
    fn refuses_a_truncated_gzip_stream() {
        let mut bytes = gzip(PROJECT);
        bytes.truncate(bytes.len() / 2);
        let err = read(&bytes).expect_err("a truncated gzip stream is an error");
        assert!(err.to_string().contains("decompressed"), "{err}");
    }

    #[test]
    fn refuses_a_project_without_a_project_object() {
        let err = read(b"<PremiereData Version=\"3\"><Project ObjectRef=\"9\"/><Bin ObjectID=\"2\"/></PremiereData>").expect_err("only a stub");
        assert!(err.to_string().contains("<Project>"), "{err}");
        let err = read(b"<PremiereData Version=\"3\"></PremiereData>").expect_err("no objects");
        assert!(err.to_string().contains("no objects"), "{err}");
    }

    #[test]
    fn names_the_elements_it_does_not_map() {
        let xml = r#"<PremiereData Version="3"><Project ObjectID="1"><Name>P</Name>
            <SomeFutureThing ObjectID="2"/><RootProjectItem ObjectURef="r"/></Project>
            <Sequence ObjectUID="s"><Name>S</Name><FutureTrackThing ObjectID="9"/></Sequence>
        </PremiereData>"#;
        let doc = read(xml.as_bytes()).expect("read");
        assert_eq!(doc.unsupported, vec!["SomeFutureThing".to_string()]);
        assert_eq!(doc.sequences[0].unsupported, vec!["FutureTrackThing".to_string()]);
    }

    #[test]
    fn a_sequence_without_a_name_falls_back_to_its_object_id() {
        let xml = r#"<PremiereData Version="3"><Project ObjectID="1"><Name>P</Name></Project>
            <Sequence ObjectUID="77"/></PremiereData>"#;
        let doc = read(xml.as_bytes()).expect("read");
        assert_eq!(doc.sequences[0].name, "Sequence 77");
    }

    /// A project with a real timeline: one video and one audio clip item sharing a source, an
    /// in point, and a media file path behind the clip. Every value here is invented.
    const TIMELINE: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" Version="33"><Name>Holiday</Name></Project>
  <ClipProjectItem ObjectUID="clip-a" Version="1"><Name>beach.mp4</Name><MasterClip ObjectRef="40"/></ClipProjectItem>
  <MasterClip ObjectID="40" Version="1"><Clips><Clip ObjectRef="51"/></Clips></MasterClip>
  <MediaSource ObjectID="42" Version="1"><Media ObjectRef="43"/></MediaSource>
  <Media ObjectID="43" Version="1"><FilePath>/media/beach.mp4</FilePath></Media>
  <Sequence ObjectUID="seq-1" Version="11">
    <Name>Cut 1</Name>
    <TrackGroups Version="1">
      <TrackGroup Version="1" Index="0"><Second ObjectRef="174"/></TrackGroup>
      <TrackGroup Version="1" Index="1"><Second ObjectRef="175"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <AudioTrackGroup ObjectID="174" Version="6">
    <TrackGroup Version="1"><Tracks Version="1"><Track Index="0" ObjectURef="a0"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoTrackGroup ObjectID="175" Version="10">
    <TrackGroup Version="1">
      <FrameRate>10584000000</FrameRate>
      <FrameRect>0,0,1920,1080</FrameRect>
      <Tracks Version="1"><Track Index="0" ObjectURef="v0"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectUID="v0" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="13"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectUID="a0" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="22"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoClipTrackItem ObjectID="13" Version="5">
    <ClipTrackItem Version="5"><TrackItem Version="5">
      <Start>254016000000</Start><End>762048000000</End>
      <SubClip ObjectRef="50"/>
    </TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <AudioClipTrackItem ObjectID="22" Version="5">
    <ClipTrackItem Version="5"><TrackItem Version="5">
      <Start>254016000000</Start><End>762048000000</End>
      <SubClip ObjectRef="50"/>
    </TrackItem></ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="50" Version="1"><Name>beach.mp4</Name><Clip ObjectRef="51"/></SubClip>
  <Clip ObjectID="51" Version="1"><InPoint>508032000000</InPoint><OutPoint>1016064000000</OutPoint><Source ObjectRef="42"/></Clip>
</PremiereData>
"#;

    #[test]
    fn imports_the_timeline_it_reads() {
        use filmcraft_project::{ItemKind, MediaRef};
        use filmcraft_time::Tick;

        let (imported, report) = import(TIMELINE.as_bytes(), &ImportOptions::default()).expect("a timeline is imported");
        assert_eq!(imported.sequences.len(), 1, "one sequence");
        assert!(report.entries.is_empty(), "nothing in the fixture is unsupported: {:?}", report.entries);

        let seq_item = imported.project.item(imported.sequences[0]).expect("the sequence item");
        assert_eq!(seq_item.name, "Cut 1");
        let ItemKind::Sequence(seq) = &seq_item.kind else { panic!("not a sequence") };
        assert_eq!((seq.settings.width, seq.settings.height), (1920, 1080));
        assert_eq!(seq.settings.frame_rate, filmcraft_time::FrameRate::new(24, 1));
        assert_eq!(seq.tracks(filmcraft_project::TrackKind::Video).len(), 1);
        assert_eq!(seq.tracks(filmcraft_project::TrackKind::Audio).len(), 1);

        let video = &seq.tracks(filmcraft_project::TrackKind::Video)[0].items[0];
        assert_eq!(video.start, Tick(254_016_000_000), "one second in");
        assert_eq!(video.duration, Tick(508_032_000_000), "two seconds long");
        assert_eq!(video.source_in, Tick(508_032_000_000), "from two seconds into the source");
        assert_eq!(video.name, "beach.mp4");
        let media = imported.project.item(video.item).expect("the media item");
        assert!(matches!(&media.kind, ItemKind::Media(m) if matches!(&m.media, MediaRef::File { path } if path == "/media/beach.mp4")));

        let audio = &seq.tracks(filmcraft_project::TrackKind::Audio)[0].items[0];
        assert_eq!(audio.item, video.item, "the audio and video clips share one media item");
        assert_eq!(audio.link, video.link, "and are linked to each other");
        assert!(audio.link.is_some());
    }

    /// A sequence holding a nested sequence and a generator: the nested sequence's clips are
    /// flattened onto the timeline (named in the report), the generator is named and skipped.
    #[test]
    fn flattens_a_nested_sequence_and_names_a_generator() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1"><Name>P</Name></Project>
  <Sequence ObjectUID="seq-1"><Name>Main</Name>
    <TrackGroups><TrackGroup Index="1"><Second ObjectRef="175"/></TrackGroup></TrackGroups>
  </Sequence>
  <Sequence ObjectUID="seq-2"><Name>Inner</Name>
    <TrackGroups><TrackGroup Index="1"><Second ObjectRef="185"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="175">
    <TrackGroup><FrameRate>10160640000</FrameRate><FrameRect>0,0,1280,720</FrameRect>
      <Tracks><Track Index="0" ObjectURef="v0"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoTrackGroup ObjectID="185">
    <TrackGroup><FrameRate>10160640000</FrameRate><FrameRect>0,0,1280,720</FrameRect>
      <Tracks><Track Index="0" ObjectURef="w0"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectUID="v0">
    <ClipTrack><ClipItems><TrackItems>
      <TrackItem Index="0" ObjectRef="13"/>
      <TrackItem Index="1" ObjectRef="14"/>
    </TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrack ObjectUID="w0">
    <ClipTrack><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="15"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13">
    <ClipTrackItem><TrackItem><Start>254016000000</Start><End>508032000000</End><SubClip ObjectRef="50"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="50"><Name>Inner</Name><Clip ObjectRef="51"/></SubClip>
  <Clip ObjectID="51"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="52"/></Clip>
  <MediaSource ObjectID="52"><SequenceSource><Sequence ObjectURef="seq-2"/></SequenceSource></MediaSource>
  <VideoClipTrackItem ObjectID="14">
    <ClipTrackItem><TrackItem><Start>508032000000</Start><End>762048000000</End><SubClip ObjectRef="60"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="60"><Name>Black Video</Name><Clip ObjectRef="61"/></SubClip>
  <Clip ObjectID="61"><Source ObjectRef="62"/></Clip>
  <MediaSource ObjectID="62"><Media ObjectRef="63"/></MediaSource>
  <Media ObjectID="63"><FilePath>4</FilePath></Media>
  <VideoClipTrackItem ObjectID="15">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End><SubClip ObjectRef="70"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="70"><Name>inner.mp4</Name><Clip ObjectRef="71"/></SubClip>
  <Clip ObjectID="71"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="72"/></Clip>
  <MediaSource ObjectID="72"><Media ObjectRef="73"/></MediaSource>
  <Media ObjectID="73"><FilePath>/media/inner.mp4</FilePath></Media>
</PremiereData>
"#;
        let (imported, report) = import(xml.as_bytes(), &ImportOptions::default()).expect("the sequences are imported");
        let messages: Vec<&str> = report.entries.iter().map(|e| e.message.as_str()).collect();
        assert!(messages.iter().any(|m| m.contains("Inner") && m.contains("flattened")), "{messages:?}");
        assert!(messages.iter().any(|m| m.contains("Black Video") && m.contains("not backed by a media file")), "{messages:?}");

        let main = imported.sequences.iter().map(|id| imported.project.item(*id).expect("sequence")).find(|i| i.name == "Main").expect("Main");
        let filmcraft_project::ItemKind::Sequence(seq) = &main.kind else { panic!("not a sequence") };
        let clips = &seq.tracks(filmcraft_project::TrackKind::Video)[0].items;
        assert_eq!(clips.len(), 1, "the nested sequence's one clip is placed");
        assert_eq!(clips[0].name, "inner.mp4");
        assert_eq!(clips[0].start, filmcraft_time::Tick(254_016_000_000), "one second in, where the nested clip sits");
        assert_eq!(clips[0].duration, filmcraft_time::Tick(254_016_000_000));
        assert_eq!(seq.settings.frame_rate, filmcraft_time::FrameRate::new(25, 1));
    }

    /// A project with a sequence marker and a clip marker, and a clip whose label is set.
    #[test]
    fn imports_markers_and_the_clip_label() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1"><Name>P</Name></Project>
  <Sequence ObjectUID="seq-1"><Name>Main</Name>
    <MarkerOwner><Markers><Marker Index="0"><Second ObjectRef="900"/></Marker></Markers></MarkerOwner>
    <TrackGroups><TrackGroup Index="1"><Second ObjectRef="175"/></TrackGroup></TrackGroups>
  </Sequence>
  <Marker ObjectID="900"><DVAMarker>{"DVAMarker":{"mName":"First cut","mStartTime":{"ticks":254016000000},"mComment":"check the colour","mType":"Chapter"}}</DVAMarker></Marker>
  <VideoTrackGroup ObjectID="175">
    <TrackGroup><FrameRate>10160640000</FrameRate><FrameRect>0,0,1920,1080</FrameRect>
      <Tracks><Track Index="0" ObjectURef="v0"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectUID="v0">
    <ClipTrack><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="13"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End><SubClip ObjectRef="50"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="50"><Name>beach.mp4</Name><Clip ObjectRef="51"/></SubClip>
  <Marker ObjectID="901"><DVAMarker>{"DVAMarker":{"mName":"beat","mStartTime":{"ticks":0},"mDuration":{"ticks":254016000000},"mType":"Comment"}}</DVAMarker></Marker>
  <Clip ObjectID="51"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="42"/>
    <Node><Properties><asl.clip.label.name>BE.Prefs.LabelColors.13</asl.clip.label.name></Properties></Node>
    <MarkerOwner><Markers><Marker Index="0"><Second ObjectRef="901"/></Marker></Markers></MarkerOwner>
  </Clip>
  <MediaSource ObjectID="42"><Media ObjectRef="43"/></MediaSource>
  <Media ObjectID="43"><FilePath>/media/beach.mp4</FilePath></Media>
</PremiereData>
"#;
        let (imported, _report) = import(xml.as_bytes(), &ImportOptions::default()).expect("import");
        let item = imported.project.item(imported.sequences[0]).expect("sequence");
        let filmcraft_project::ItemKind::Sequence(seq) = &item.kind else { panic!("not a sequence") };
        assert_eq!(seq.markers.len(), 1, "the sequence marker");
        assert_eq!(seq.markers[0].name, "First cut");
        assert_eq!(seq.markers[0].comment, "check the colour");
        assert_eq!(seq.markers[0].start, filmcraft_time::Tick(254_016_000_000));
        assert_eq!(seq.markers[0].kind, filmcraft_project::MarkerKind::Chapter);

        let clip = &seq.tracks(filmcraft_project::TrackKind::Video)[0].items[0];
        assert_eq!(clip.label, filmcraft_project::Label::Green, "index 13 is Premiere's Green");
        assert_eq!(clip.markers.len(), 1, "the clip marker");
        assert_eq!(clip.markers[0].name, "beat");
        assert_eq!(clip.markers[0].duration, filmcraft_time::Tick(254_016_000_000));
    }

    /// A clip carrying Motion and Opacity components, and one the project has no equivalent for.
    #[test]
    fn imports_motion_and_opacity_from_the_component_chain() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1"><Name>P</Name></Project>
  <Sequence ObjectUID="seq-1"><Name>Main</Name>
    <TrackGroups><TrackGroup Index="1"><Second ObjectRef="175"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="175">
    <TrackGroup><FrameRate>10160640000</FrameRate><FrameRect>0,0,1920,1080</FrameRect>
      <Tracks><Track Index="0" ObjectURef="v0"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectUID="v0">
    <ClipTrack><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="13"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>254016000000</End><SubClip ObjectRef="50"/></TrackItem>
      <ComponentOwner><Components>
        <Component Index="0"><Second ObjectRef="80"/></Component>
        <Component Index="1"><Second ObjectRef="90"/></Component>
        <Component Index="2"><Second ObjectRef="95"/></Component>
      </Components></ComponentOwner>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <VideoComponent ObjectID="80">
    <Name>Motion</Name><MatchName>ADBE Motion</MatchName>
    <Params>
      <VideoComponentParam ObjectID="81"><Name>Position</Name><CurrentValue>100:50</CurrentValue></VideoComponentParam>
      <VideoComponentParam ObjectID="82"><Name>Scale</Name><CurrentValue>50.</CurrentValue></VideoComponentParam>
      <VideoComponentParam ObjectID="83"><Name>Rotation</Name><CurrentValue>10.</CurrentValue></VideoComponentParam>
    </Params>
  </VideoComponent>
  <VideoComponent ObjectID="90">
    <Name>Opacity</Name><MatchName>ADBE Opacity</MatchName>
    <Params><VideoComponentParam ObjectID="91"><Name>Opacity</Name><CurrentValue>40.</CurrentValue></VideoComponentParam></Params>
  </VideoComponent>
  <VideoComponent ObjectID="95">
    <Name>Lumetri Color</Name><MatchName>ADBE Lumetri</MatchName>
  </VideoComponent>
  <SubClip ObjectID="50"><Name>beach.mp4</Name><Clip ObjectRef="51"/></SubClip>
  <Clip ObjectID="51"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="42"/></Clip>
  <MediaSource ObjectID="42"><Media ObjectRef="43"/></MediaSource>
  <Media ObjectID="43"><FilePath>/media/beach.mp4</FilePath></Media>
</PremiereData>
"#;
        let (imported, report) = import(xml.as_bytes(), &ImportOptions::default()).expect("import");
        let item = imported.project.item(imported.sequences[0]).expect("sequence");
        let filmcraft_project::ItemKind::Sequence(seq) = &item.kind else { panic!("not a sequence") };
        let clip = &seq.tracks(filmcraft_project::TrackKind::Video)[0].items[0];
        let motion = clip.effects.iter().find(|e| e.effect == "motion").expect("motion");
        let position = motion.params.get("position").expect("position").value.as_vec2().expect("a point");
        assert_eq!((position.x, position.y), (1060.0, 590.0), "the frame centre plus Premiere's offset");
        assert_eq!(motion.params.get("scale").expect("scale").value.as_f64(), Some(50.0));
        assert_eq!(motion.params.get("rotation").expect("rotation").value.as_f64(), Some(10.0));
        let opacity = clip.effects.iter().find(|e| e.effect == "opacity").expect("opacity");
        assert_eq!(opacity.params.get("opacity").expect("opacity").value.as_f64(), Some(40.0));
        let messages: Vec<&str> = report.entries.iter().map(|e| e.message.as_str()).collect();
        assert!(messages.iter().any(|m| m.contains("Lumetri Color")), "{messages:?}");
    }

    /// A speed ramp: the clip's TimeRemapping points at a Speed param with keyframes.
    #[test]
    fn imports_a_speed_ramp() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1"><Name>P</Name></Project>
  <Sequence ObjectUID="seq-1"><Name>Main</Name>
    <TrackGroups><TrackGroup Index="1"><Second ObjectRef="175"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="175">
    <TrackGroup><FrameRate>10160640000</FrameRate><FrameRect>0,0,1920,1080</FrameRect>
      <Tracks><Track Index="0" ObjectURef="v0"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectUID="v0">
    <ClipTrack><ClipItems><TrackItems><TrackItem Index="0" ObjectRef="13"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>254016000000</End><SubClip ObjectRef="50"/></TrackItem>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <TimeRemapping ObjectID="60"><Keyframes ObjectRef="61"/></TimeRemapping>
  <TimeComponentParam ObjectID="61">
    <IsTimeVarying>true</IsTimeVarying>
    <ParameterControlType>21</ParameterControlType>
    <Name>Speed</Name>
    <StartKeyframe>-91445760000000000,0.0,0,0,0,0,0,0</StartKeyframe>
    <Keyframes>0,0.0,6,0,0,0,0,0;3342850560000,13.16,7,0,0,0,0,0;38446691694421,105.4,6,0,0,0,0,0;</Keyframes>
  </TimeComponentParam>
  <SubClip ObjectID="50"><Name>ramp.mp4</Name><Clip ObjectRef="51"/></SubClip>
  <Clip ObjectID="51"><Source ObjectRef="42"/><TimeRemapping ObjectRef="60"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  <MediaSource ObjectID="42"><Media ObjectRef="43"/></MediaSource>
  <Media ObjectID="43"><FilePath>/media/ramp.mp4</FilePath></Media>
</PremiereData>
"#;
        let (imported, report) = import(xml.as_bytes(), &ImportOptions::default()).expect("import");
        let item = imported.project.item(imported.sequences[0]).expect("sequence");
        let filmcraft_project::ItemKind::Sequence(seq) = &item.kind else { panic!("not a sequence") };
        let clip = &seq.tracks(filmcraft_project::TrackKind::Video)[0].items[0];
        let remap = clip.effects.iter().find(|e| e.effect == "time_remap").expect("a time remap effect");
        let speed = remap.params.get("speed").expect("speed");
        let times: Vec<i64> = speed.keyframes.iter().map(|k| k.time.0).collect();
        assert_eq!(times, vec![0, 3_342_850_560_000, 38_446_691_694_421], "keyframe times in ticks");
        let values: Vec<Option<f64>> = speed.keyframes.iter().map(|k| k.value.as_f64()).collect();
        assert_eq!(values, vec![Some(0.0), Some(13.16), Some(105.4)], "speed as a percentage");
        let messages: Vec<&str> = report.entries.iter().map(|e| e.message.as_str()).collect();
        assert!(messages.iter().any(|m| m.contains("speed ramp")), "{messages:?}");
        let codes: Vec<&str> = report.entries.iter().map(|e| e.code.as_str()).collect();
        assert!(codes.contains(&"prproj.speed_ramp.linear"), "the line carries a code the interface can translate: {codes:?}");
    }

    /// Two clips with a cross dissolve across their cut.
    #[test]
    fn imports_a_cross_dissolve_between_two_clips() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1"><Name>P</Name></Project>
  <Sequence ObjectUID="seq-1"><Name>Main</Name>
    <TrackGroups><TrackGroup Index="1"><Second ObjectRef="175"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="175">
    <TrackGroup><FrameRate>10160640000</FrameRate><FrameRect>0,0,1920,1080</FrameRect>
      <Tracks><Track Index="0" ObjectURef="v0"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectUID="v0">
    <ClipTrack>
      <ClipItems><TrackItems>
        <TrackItem Index="0" ObjectRef="13"/>
        <TrackItem Index="1" ObjectRef="14"/>
      </TrackItems></ClipItems>
      <TransitionItems><TrackItems><TrackItem Index="0" ObjectRef="30"/></TrackItems></TransitionItems>
    </ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End><SubClip ObjectRef="50"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="14">
    <ClipTrackItem><TrackItem><Start>254016000000</Start><End>508032000000</End><SubClip ObjectRef="60"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <VideoTransition ObjectID="30">
    <Start>228614400000</Start><End>279417600000</End>
    <ComponentOwner><Components><Component Index="0"><Second ObjectRef="31"/></Component></Components></ComponentOwner>
  </VideoTransition>
  <VideoComponent ObjectID="31">
    <Name>Cross Dissolve</Name><MatchName>ADBE Cross Dissolve</MatchName>
  </VideoComponent>
  <SubClip ObjectID="50"><Name>a.mp4</Name><Clip ObjectRef="51"/></SubClip>
  <Clip ObjectID="51"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="42"/></Clip>
  <SubClip ObjectID="60"><Name>b.mp4</Name><Clip ObjectRef="61"/></SubClip>
  <Clip ObjectID="61"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="44"/></Clip>
  <MediaSource ObjectID="42"><Media ObjectRef="43"/></MediaSource>
  <Media ObjectID="43"><FilePath>/media/a.mp4</FilePath></Media>
  <MediaSource ObjectID="44"><Media ObjectRef="45"/></MediaSource>
  <Media ObjectID="45"><FilePath>/media/b.mp4</FilePath></Media>
</PremiereData>
"#;
        let (imported, report) = import(xml.as_bytes(), &ImportOptions::default()).expect("import");
        assert!(report.entries.is_empty(), "{:?}", report.entries);
        let item = imported.project.item(imported.sequences[0]).expect("sequence");
        let filmcraft_project::ItemKind::Sequence(seq) = &item.kind else { panic!("not a sequence") };
        let track = &seq.tracks(filmcraft_project::TrackKind::Video)[0];
        assert_eq!(track.transitions.len(), 1, "the dissolve");
        let t = &track.transitions[0];
        assert_eq!(t.effect.effect, "cross_dissolve");
        assert_eq!(t.start, filmcraft_time::Tick(228_614_400_000));
        assert_eq!(t.duration, filmcraft_time::Tick(50_803_200_000), "a fifth of a second, twenty frames at 25");
        assert_eq!(Some(track.items[0].id), t.from, "the outgoing clip");
        assert_eq!(Some(track.items[1].id), t.to, "the incoming clip");
    }

    #[test]
    fn a_broken_reference_is_skipped_rather_than_fatal() {
        // The sequence points at a track group that the document does not define, and a track
        // points at a clip track it does not define: the census reports zero rather than failing.
        let xml = r#"<PremiereData Version="3"><Project ObjectID="1"><Name>P</Name></Project>
            <Sequence ObjectUID="s"><Name>S</Name>
              <TrackGroups><TrackGroup Index="1"><Second ObjectRef="404"/></TrackGroup></TrackGroups>
            </Sequence>
            <VideoTrackGroup ObjectID="175"><TrackGroup><Tracks><Track Index="0" ObjectURef="missing"/></Tracks></TrackGroup></VideoTrackGroup>
        </PremiereData>"#;
        let doc = read(xml.as_bytes()).expect("read");
        assert_eq!(doc.sequences.len(), 1);
        assert_eq!(doc.sequences[0].video_tracks, 0);
        assert_eq!(doc.sequences[0].clip_items, 0);
    }
}

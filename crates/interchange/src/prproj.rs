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

use crate::{Error, Result};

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
        for node in doc.descendants().filter(Node::is_element) {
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

//! Adobe Premiere Pro project (`.prproj`) reader: container and structure.
//!
//! A `.prproj` is a gzip-compressed `<PremiereData>` object graph — the same serialisation the
//! `.prfpset` reader in the engine reads — whose root object is a `Project` instead of a preset
//! bin tree. Objects carry an `ObjectID` attribute and point at each other with `ObjectRef`, so a
//! project is a graph rather than a strict tree: bins hold `ClipProjectItem`s, a `Sequence` holds
//! track groups, tracks hold `TrackItems`, and each track item points back at the clip it plays.
//!
//! This module reads the container and reports the project's structure. It does not build a
//! [`crate::Imported`] fragment yet: mapping Premiere's clip items, effect components and time
//! bases onto the project model is the next step, and it needs a real Premiere project to be
//! checked against. Until then an importer that claimed to have read a project would be guessing,
//! so this reader answers three questions honestly — is this a Premiere project, is it intact, and
//! what is inside it — and leaves the mapping to the caller.
//!
//! The document is hostile input: gzip is capped at [`MAX_BYTES`], the object index and the
//! reported lists are bounded, the tree walk is depth-limited, and every failure is an actionable
//! [`Error`].

use std::collections::{BTreeSet, HashMap};
use std::io::Read as _;

use roxmltree::{Document, Node};

use crate::{Error, Result};

/// Largest decompressed project accepted. Real projects are tens of megabytes; the cap keeps a
/// corrupt or hostile file from exhausting memory.
pub const MAX_BYTES: usize = 512 * 1024 * 1024;

/// Objects with an `ObjectID` a project may hold before the reader gives up.
const MAX_OBJECTS: usize = 500_000;

/// How deep the structure walk goes. Premiere nests bins and sequence contents a few levels deep;
/// a document nested far beyond that is corrupt.
const MAX_DEPTH: usize = 128;

/// Distinct element names one list in the report keeps.
const MAX_LISTED: usize = 64;

/// What a `.prproj` contains, as far as this reader understands it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrprojDocument {
    /// The `Version` attribute of the `<PremiereData>` root, when present.
    pub version: Option<String>,
    /// The project's own name (`Project`'s `Name`), when present.
    pub name: Option<String>,
    /// Bins in the project's bin tree, including the root bin.
    pub bins: usize,
    /// Clip items (media) in the project's bin tree.
    pub clip_items: usize,
    /// Sequences, in document order.
    pub sequences: Vec<PrprojSequence>,
    /// Element names under `Project` this reader does not map yet, deduplicated.
    pub unsupported: Vec<String>,
}

/// One sequence in a `.prproj`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrprojSequence {
    /// The sequence's `Name`, or `Sequence <ObjectID>` when it has none.
    pub name: String,
    /// Video tracks, including any the sequence does not use.
    pub video_tracks: usize,
    /// Audio tracks, including any the sequence does not use.
    pub audio_tracks: usize,
    /// Video and audio clip track items across all tracks.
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
    let objects = index_objects(&doc)?;
    if objects.is_empty() {
        return Err(Error::Parse { format: "prproj", message: "the Premiere project has no objects".into() });
    }
    let Some(project) = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Project") else {
        return Err(Error::Parse { format: "prproj", message: "the Premiere project has no <Project> object".into() });
    };

    let mut out = PrprojDocument { version: root.attribute("Version").map(str::to_string), name: child_text(project, "Name"), ..Default::default() };

    // The bin tree: every Bin under the project, and the clip items they hold.
    let mut bins = BTreeSet::new();
    let mut unsupported = BTreeSet::new();
    walk_bins(project, 0, &mut bins, &mut out.clip_items, &mut unsupported);
    out.bins = bins.len();
    out.unsupported = unsupported.into_iter().collect();

    // Sequences: the first object for each ObjectID, in document order.
    let mut seen = BTreeSet::new();
    for node in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "Sequence") {
        let id = node.attribute("ObjectID").unwrap_or_default().to_string();
        if !id.is_empty() && !seen.insert(id.clone()) {
            continue;
        }
        out.sequences.push(sequence_census(node, &id));
    }

    Ok(out)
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

/// Index every object that carries an `ObjectID`, refusing a document that holds too many.
fn index_objects<'a, 'input>(doc: &'a Document<'input>) -> Result<HashMap<&'a str, Node<'a, 'input>>> {
    let mut objects: HashMap<&str, Node<'a, 'input>> = HashMap::new();
    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        let Some(id) = node.attribute("ObjectID") else { continue };
        if objects.len() >= MAX_OBJECTS {
            return Err(Error::Parse { format: "prproj", message: format!("the project has more than {MAX_OBJECTS} objects") });
        }
        objects.entry(id).or_insert(node);
    }
    Ok(objects)
}

/// Walk a bin's children: bins recurse, clip items are counted, everything else is named once.
fn walk_bins(node: Node<'_, '_>, depth: usize, bins: &mut BTreeSet<String>, clip_items: &mut usize, unsupported: &mut BTreeSet<String>) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Bin" => {
                let id = child.attribute("ObjectID").unwrap_or_default().to_string();
                bins.insert(if id.is_empty() { format!("bin@{depth}:{}", bins.len()) } else { id });
                walk_bins(child, depth + 1, bins, clip_items, unsupported);
            }
            "ClipProjectItem" => *clip_items += 1,
            "Children" => walk_bins(child, depth + 1, bins, clip_items, unsupported),
            // Objects the bin walk passes over; sequences are counted by `read`.
            "Name" | "Sequence" | "Start" | "End" => {}
            name if unsupported.len() < MAX_LISTED => {
                unsupported.insert(name.to_string());
            }
            _ => {}
        }
    }
}

/// Count one sequence's tracks and clip items, and name what this reader does not map.
fn sequence_census(node: Node<'_, '_>, id: &str) -> PrprojSequence {
    let mut out = PrprojSequence {
        name: child_text(node, "Name").unwrap_or_else(|| if id.is_empty() { "Sequence".to_string() } else { format!("Sequence {id}") }),
        ..Default::default()
    };
    let mut unsupported = BTreeSet::new();
    for descendant in node.descendants().filter(Node::is_element) {
        match descendant.tag_name().name() {
            "VideoTrack" => out.video_tracks += 1,
            "AudioTrack" => out.audio_tracks += 1,
            "VideoClipTrackItem" | "AudioClipTrackItem" => out.clip_items += 1,
            "VideoTrackGroup" | "AudioTrackGroup" | "TrackItems" | "TrackItem" | "Children" | "Name" | "Sequence" | "ClipProjectItem" | "Start" | "End" => {}
            name if unsupported.len() < MAX_LISTED => {
                unsupported.insert(name.to_string());
            }
            _ => {}
        }
    }
    out.unsupported = unsupported.into_iter().collect();
    out
}

/// The text of a direct child element called `tag`, trimmed.
fn child_text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    let child = node.children().find(|n| n.is_element() && n.tag_name().name() == tag)?;
    let text = child.text()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// A minimal project in the shape Premiere writes: a bin holding one clip item, and a
    /// sequence with one video track and one audio track playing two clip track items.
    const PROJECT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="38">
  <Project ObjectID="1" ClassID="a-project">
    <Name>Birthday</Name>
    <Children>
      <Bin ObjectID="2" ClassID="a-bin">
        <Name>Footage</Name>
        <Children>
          <ClipProjectItem ObjectID="3" ClassID="a-clip">
            <Name>beach.mp4</Name>
            <Media ObjectRef="4"/>
          </ClipProjectItem>
        </Children>
      </Bin>
      <Sequence ObjectID="10" ClassID="a-sequence">
        <Name>Birthday cut</Name>
        <Children>
          <VideoTrackGroup ObjectID="11">
            <Children>
              <VideoTrack ObjectID="12">
                <TrackItems>
                  <VideoClipTrackItem ObjectID="13"><Start>0</Start><End>90</End><ClipProjectItem ObjectRef="3"/></VideoClipTrackItem>
                  <VideoClipTrackItem ObjectID="14"><Start>90</Start><End>180</End></VideoClipTrackItem>
                </TrackItems>
              </VideoTrack>
            </Children>
          </VideoTrackGroup>
          <AudioTrackGroup ObjectID="20">
            <Children>
              <AudioTrack ObjectID="21">
                <TrackItems>
                  <AudioClipTrackItem ObjectID="22"><Start>0</Start><End>180</End></AudioClipTrackItem>
                </TrackItems>
              </AudioTrack>
            </Children>
          </AudioTrackGroup>
        </Children>
      </Sequence>
    </Children>
  </Project>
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
        assert_eq!(doc.version.as_deref(), Some("38"));
        assert_eq!(doc.name.as_deref(), Some("Birthday"));
        assert_eq!(doc.bins, 1, "one bin below the project");
        assert_eq!(doc.clip_items, 1, "one clip item in the bin");
        assert_eq!(doc.sequences.len(), 1);
        let seq = &doc.sequences[0];
        assert_eq!(seq.name, "Birthday cut");
        assert_eq!(seq.video_tracks, 1);
        assert_eq!(seq.audio_tracks, 1);
        assert_eq!(seq.clip_items, 3, "two video and one audio track item");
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
        let err = read(b"<PremiereData Version=\"38\"><Bin ObjectID=\"2\"/></PremiereData>").expect_err("no <Project>");
        assert!(err.to_string().contains("<Project>"), "{err}");
        let err = read(b"<PremiereData Version=\"38\"></PremiereData>").expect_err("no objects");
        assert!(err.to_string().contains("no objects"), "{err}");
    }

    #[test]
    fn names_the_elements_it_does_not_map() {
        let xml = r#"<PremiereData Version="38"><Project ObjectID="1"><Name>P</Name>
            <Children><SomeFutureThing ObjectID="2"/><Bin ObjectID="3"><Children/></Bin></Children>
            <Sequence ObjectID="10"><Name>S</Name><FutureTrackThing ObjectID="11"/></Sequence>
        </Project></PremiereData>"#;
        let doc = read(xml.as_bytes()).expect("read");
        assert_eq!(doc.unsupported, vec!["SomeFutureThing".to_string()]);
        assert_eq!(doc.sequences[0].unsupported, vec!["FutureTrackThing".to_string()]);
        assert_eq!(doc.bins, 1);
    }

    #[test]
    fn a_sequence_without_a_name_falls_back_to_its_object_id() {
        let xml = r#"<PremiereData Version="38"><Project ObjectID="1"><Children>
            <Sequence ObjectID="77"><Children/></Sequence></Children></Project></PremiereData>"#;
        let doc = read(xml.as_bytes()).expect("read");
        assert_eq!(doc.sequences[0].name, "Sequence 77");
    }

    #[test]
    fn repeated_sequence_objects_are_counted_once() {
        let xml = r#"<PremiereData Version="38"><Project ObjectID="1"><Children>
            <Sequence ObjectID="77"><Name>S</Name></Sequence>
            <Sequence ObjectID="77"><Name>S</Name></Sequence></Children></Project></PremiereData>"#;
        let doc = read(xml.as_bytes()).expect("read");
        assert_eq!(doc.sequences.len(), 1, "the same object is not two sequences");
    }
}

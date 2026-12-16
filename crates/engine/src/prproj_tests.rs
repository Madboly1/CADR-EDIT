//! Premiere projects through the import commands: the reader maps the document's structure, so
//! `file.import` and `file.importPrproj` report what the file holds and leave the project alone.

use serde_json::{Value, json};

use crate::Session;

/// A project in the shape Premiere writes: a reference stub, the project definition, one sequence
/// with a video and an audio track group, and track items behind references. Invented for the test.
const PROJECT: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" Version="33">
    <Name>Holiday</Name>
  </Project>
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
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="13"/><TrackItem Index="1" ObjectRef="14"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrack ObjectUID="v1" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"/></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13" ClassID="c-item" Version="5"/>
  <VideoClipTrackItem ObjectID="14" ClassID="c-item" Version="5"/>
  <AudioClipTrackItem ObjectID="22" ClassID="c-item" Version="5"/>
</PremiereData>
"#;

fn project_file(name: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("filmcraft-prproj-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("Holiday.prproj");
    std::fs::write(&path, PROJECT).expect("writing the fixture");
    let text = path.to_string_lossy().to_string();
    (dir, text)
}

/// The report says what the file holds, and the project is untouched.
fn assert_report(r: &Value) {
    assert_eq!(r["format"], json!("prproj"), "{r}");
    assert_eq!(r["name"], json!("Holiday"), "{r}");
    assert_eq!(r["version"], json!("3"), "{r}");
    assert_eq!(r["clipItems"], json!(1), "{r}");
    assert_eq!(r["masterClips"], json!(1), "{r}");
    let sequences = r["sequences"].as_array().expect("sequences in the report");
    assert_eq!(sequences.len(), 1, "{r}");
    assert_eq!(sequences[0]["name"], json!("Cut 1"), "{r}");
    assert_eq!(sequences[0]["videoTracks"], json!(2), "{r}");
    assert_eq!(sequences[0]["audioTracks"], json!(1), "{r}");
    assert_eq!(sequences[0]["clipItems"], json!(3), "{r}");
}

#[test]
fn file_import_reports_a_premiere_project_without_touching_the_project() {
    let (dir, path) = project_file("import");
    let mut s = Session::default();
    let before = s.project.clone();
    let r = s.execute("file.import", json!({"paths": [path]})).expect("a Premiere project imports");
    assert_eq!(r["items"].as_array().map(Vec::len), Some(0), "no media items: {r}");
    assert_eq!(r["sequences"].as_array().map(Vec::len), Some(0), "no sequences are built: {r}");
    let documents = r["documents"].as_array().expect("a document report");
    assert_eq!(documents.len(), 1, "{r}");
    assert_report(&documents[0]);
    assert_eq!(*s.project, *before, "the project is left as it was");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_import_premiere_project_reads_the_same_report() {
    let (dir, path) = project_file("command");
    let mut s = Session::default();
    let before = s.project.clone();
    let r = s.execute("file.importPrproj", json!({"path": path})).expect("the command reads the project");
    assert_report(&r);
    assert_eq!(*s.project, *before, "the project is left as it was");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_broken_premiere_project_is_an_error_not_a_silent_import() {
    let dir = std::env::temp_dir().join(format!("filmcraft-prproj-broken-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("Broken.prproj");
    std::fs::write(&path, "<PremiereData Version=\"3\"><Project>").expect("writing the fixture");
    let mut s = Session::default();
    let e = s.execute("file.importPrproj", json!({"path": path.to_string_lossy()})).expect_err("broken XML is refused");
    assert!(format!("{e}").contains("prproj") || format!("{e}").contains("XML"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

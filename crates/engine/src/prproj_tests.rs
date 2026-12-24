//! Premiere projects through the import commands: a `.prproj` is placed like any other document,
//! so `file.import` and `file.importPrproj` build the project's sequences and clips.

use serde_json::{Value, json};

use crate::Session;

/// A project in the shape Premiere writes: a reference stub, the project definition, one sequence
/// with a video and an audio track group, and a clip item on each that share one source. Invented
/// for the test.
const PROJECT: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" Version="33">
    <Name>Holiday</Name>
  </Project>
  <ClipProjectItem ObjectUID="clip-a" ClassID="c-clip" Version="1"><Name>beach.mp4</Name><MasterClip ObjectRef="40"/></ClipProjectItem>
  <MasterClip ObjectID="40" ClassID="c-master" Version="1"><Clips><Clip ObjectRef="51"/></Clips></MasterClip>
  <Clip ObjectID="51" Version="1"><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><Source ObjectRef="42"/></Clip>
  <MediaSource ObjectID="42" Version="1"><Media ObjectRef="43"/></MediaSource>
  <Media ObjectID="43" Version="1"><FilePath>/media/beach.mp4</FilePath></Media>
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
      <FrameRate>10584000000</FrameRate>
      <FrameRect>0,0,1920,1080</FrameRect>
      <Tracks Version="1"><Track Index="0" ObjectURef="v0"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <AudioClipTrack ObjectUID="a0" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="22"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoClipTrack ObjectUID="v0" Version="1">
    <ClipTrack Version="2"><ClipItems Version="3"><TrackItems Version="1"><TrackItem Index="0" ObjectRef="13"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="13" ClassID="c-item" Version="5">
    <ClipTrackItem Version="5"><TrackItem Version="5"><Start>254016000000</Start><End>508032000000</End><SubClip ObjectRef="50"/></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <AudioClipTrackItem ObjectID="22" ClassID="c-item" Version="5">
    <ClipTrackItem Version="5"><TrackItem Version="5"><Start>254016000000</Start><End>508032000000</End><SubClip ObjectRef="50"/></TrackItem></ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="50" Version="1"><Name>beach.mp4</Name><Clip ObjectRef="51"/></SubClip>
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

/// The import says what it placed and what it could not represent.
fn assert_placed(r: &Value) {
    assert_eq!(r["format"], json!("Premiere project"), "{r}");
    assert_eq!(r["sequences"].as_array().map(Vec::len), Some(1), "one sequence is built: {r}");
    assert_eq!(r["offlineMedia"].as_array().map(Vec::len), Some(1), "the invented file is offline: {r}");
    assert_eq!(r["report"], json!([]), "nothing in the fixture is unsupported: {r}");
}

#[test]
fn file_import_places_a_premiere_project() {
    let (dir, path) = project_file("import");
    let mut s = Session::default();
    let r = s.execute("file.import", json!({"paths": [path]})).expect("a Premiere project imports");
    assert_eq!(r["sequences"].as_array().map(Vec::len), Some(1), "the document is placed: {r}");
    assert_placed(&r["documents"][0]);
    let sequence = s.state.active_sequence.expect("the imported sequence is open");
    let item = s.project.item(sequence).expect("the sequence item");
    assert_eq!(item.name, "Cut 1");
    let filmcraft_project::ItemKind::Sequence(seq) = &item.kind else { panic!("not a sequence") };
    assert_eq!(seq.tracks(filmcraft_project::TrackKind::Video).len(), 1, "one video track");
    assert_eq!(seq.tracks(filmcraft_project::TrackKind::Video)[0].items.len(), 1, "one video clip");
    assert_eq!(seq.tracks(filmcraft_project::TrackKind::Audio)[0].items.len(), 1, "one audio clip");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_import_premiere_project_places_the_same_timeline() {
    let (dir, path) = project_file("command");
    let mut s = Session::default();
    let r = s.execute("file.importPrproj", json!({"path": path})).expect("the command imports the project");
    assert_placed(&r);
    assert!(s.state.active_sequence.is_some(), "the imported sequence is open");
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

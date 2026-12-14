//! A real After Effects project imported with `file.importAep`: the shapes on the timeline and the
//! composition in the viewer, so the import can be looked at instead of argued about.
//!
//! Diagnostic only. It renders nothing unless `FILMCRAFT_UI_SNAPSHOT_DIR` is set, and the projects
//! it opens come from `AEP_SNAPSHOT_DIR`, so the gate never needs the network or a sample project.
//! The workflow step that runs it downloads the samples first.
//!
//! It prints what the reader read and what the import chose (the fit, the comp size, the frame size,
//! the paint) so the picture can be read next to the numbers instead of guessed at.

use std::path::{Path, PathBuf};

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

fn samples(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "aep")).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// Whether any group in the file carries a fill or a stroke. A project whose shapes have no paint
/// imports, but draws nothing, so it cannot be the proof shot.
fn has_paint(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else { return false };
    let Ok((project, _)) = filmcraft_interchange::aep::read(&bytes) else { return false };
    project.comps.iter().flat_map(|c| c.layers.iter()).flat_map(|l| l.groups.iter()).any(|g| g.fill.is_some() || g.stroke.is_some())
}

#[test]
fn a_real_after_effects_project_lands_on_the_timeline_and_in_the_viewer() {
    let Some(shots) = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from) else {
        eprintln!("FILMCRAFT_UI_SNAPSHOT_DIR is not set: nothing to render");
        return;
    };
    let Some(samples_dir) = std::env::var_os("AEP_SNAPSHOT_DIR").map(PathBuf::from) else {
        eprintln!("AEP_SNAPSHOT_DIR is not set: nothing to render");
        return;
    };

    // The simplest sample that imports at all is the one worth a picture: a stress fixture with
    // seventy-five layers proves the import runs, but nobody can read the result at a glance.
    let mut best: Option<(u64, u64, PathBuf, Session, serde_json::Value)> = None;
    for path in samples(&samples_dir) {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        if !has_paint(&path) {
            eprintln!("{}: no fill or stroke anywhere, so it would draw nothing", path.display());
            continue;
        }
        match session.execute("file.importAep", json!({ "path": path.to_string_lossy() })) {
            Ok(out) => {
                let clips = out["clips"].as_u64().unwrap_or(0);
                let layers = out["layers"].as_u64().unwrap_or(0);
                eprintln!("{}: {clips} clips, {layers} layers, fit {}", path.display(), out["fit"]);
                let better = match &best {
                    Some((best_clips, _, _, _, _)) => clips < *best_clips,
                    None => clips > 0,
                };
                if better {
                    best = Some((clips, layers, path.clone(), session, out));
                }
            }
            Err(e) => eprintln!("{}: {e}", path.display()),
        }
    }
    let Some((clips, layers, path, mut session, out)) = best else {
        panic!("no project under {} imported a shape layer", samples_dir.display());
    };
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "sample".to_string());
    eprintln!("rendering {stem}: {clips} clips, {layers} layers");

    // The scale the import chose, next to the two sizes it chose it from: a composition fitted inside
    // the frame must still fit, so a shape that filled the composition fills what it can of the frame.
    let frame_w = out["frame"][0].as_f64().unwrap_or(0.0);
    let frame_h = out["frame"][1].as_f64().unwrap_or(0.0);
    eprintln!("frame {frame_w}x{frame_h}");
    // Every composition in the file is fitted on its own, so each one is checked against its own
    // scale: a project may hold comps of several sizes and the last one's fit says nothing about the
    // first.
    if let Some(fits) = out["fits"].as_array() {
        for f in fits {
            let name = f["name"].as_str().unwrap_or("?");
            let cw = f["width"].as_f64().unwrap_or(0.0);
            let ch = f["height"].as_f64().unwrap_or(0.0);
            let fit = f["fit"].as_f64().unwrap_or(0.0);
            let w = cw * fit;
            let h = ch * fit;
            eprintln!("comp {name:?} {cw}x{ch} scaled by {fit} is {w}x{h}, frame {frame_w}x{frame_h}");
            assert!(w <= frame_w + 0.5, "the scaled composition {name} is wider than the frame");
            assert!(h <= frame_h + 0.5, "the scaled composition {name} is taller than the frame");
        }
    }
    if let Ok(bytes) = std::fs::read(&path) {
        if let Ok((project, _)) = filmcraft_interchange::aep::read(&bytes) {
            for comp in &project.comps {
                for layer in &comp.layers {
                    eprintln!(
                        "layer {:?} {:.2}s..{:.2}s pos {:?} anchor {:?} scale {:?}",
                        layer.name, layer.in_point, layer.out_point, layer.transform.position, layer.transform.anchor, layer.transform.scale
                    );
                    for group in &layer.groups {
                        eprintln!(
                            "  group {:?} pos {:?} scale {:?} opacity {}",
                            group.name, group.transform.position, group.transform.scale, group.transform.opacity
                        );
                        for shape in &group.shapes {
                            eprintln!("    shape {shape:?}");
                        }
                        eprintln!("    fill {:?} stroke {:?}", group.fill, group.stroke);
                    }
                }
            }
        }
    }

    // Half a second in, which is inside every clip these samples carry (the shortest is one second
    // long), so the frame shows the imported shapes rather than an empty stretch.
    session.execute("playhead.set", json!({ "seconds": 0.5 })).unwrap();

    // What the import actually draws, not just what the window shows: one frame of the sequence at
    // the playhead, straight from the engine's CPU renderer. The demo project's own media is not on
    // the runner, so its video layers draw nothing; the imported graphic layer is the subject here.
    let frame = session.render_program(1.0);
    let mut app = FilmcraftApp::new(session);
    let builder = Harness::builder().with_size(egui::vec2(1920.0, 1080.0)).with_max_steps(10_000).wgpu();
    if let Some(img) = frame {
        let (w, h) = (img.w, img.h);
        let px = img.to_rgba8();
        let buf = image::RgbaImage::from_raw(w as u32, h as u32, px).expect("the frame buffer matches its size");
        std::fs::create_dir_all(&shots).unwrap();
        let fname = format!("aep-import-{stem}-frame.png");
        buf.save(shots.join(&fname)).unwrap();
        let base = img.get(0, 0);
        let mut flat = true;
        for y in (0..h).step_by(17) {
            for x in (0..w).step_by(17) {
                if img.get(x, y) != base {
                    flat = false;
                }
            }
        }
        eprintln!("wrote {fname} {w}x{h}, corner {base:?}, centre {:?}, flat {flat}", img.get(w / 2, h / 2));
        assert!(!flat, "the rendered frame is one flat colour, so the import drew nothing");
    } else {
        panic!("the sequence rendered no frame at the playhead");
    }

    let mut h = builder.build_eframe(move |_cc| app);
    for _ in 0..20 {
        h.step();
    }
    std::fs::create_dir_all(&shots).unwrap();
    let name = format!("aep-import-{stem}.png");
    match h.render() {
        Ok(img) => {
            img.save(shots.join(&name)).unwrap();
            eprintln!("wrote {name}");
        }
        Err(e) => eprintln!("snapshot {name} skipped: {e}"),
    }
}

// The After Effects import render ends here.

//! The Premiere import report: the sequences that came across, the media that stayed offline, and
//! every line the reader reported — an unsupported effect, a nested sequence flattened, a speed ramp
//! imported straight. The reader writes each line in English and hands over a code with it, so the
//! dialog can say the same thing in the interface language while Premiere's own names stay as they
//! are on the timeline.

use std::path::PathBuf;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use filmcraft_engine::Session;
use filmcraft_ui_egui::i18n::{self, Language};
use filmcraft_ui_egui::{Dialog, FilmcraftApp, PrprojImportLine, PrprojImportReport};

fn report() -> PrprojImportReport {
    PrprojImportReport {
        sequences: vec!["Main Cut".to_string(), "Trailer".to_string()],
        linked: 12,
        offline: vec!["/media/b-roll/city night.mxf".to_string()],
        lines: vec![
            PrprojImportLine {
                text: "effect \"Lumetri Color\" is not supported and was skipped".to_string(),
                code: "prproj.effect.unsupported".to_string(),
                subject: "Lumetri Color".to_string(),
            },
            PrprojImportLine {
                text: "nested sequence \"Intro\" was flattened onto the timeline".to_string(),
                code: "prproj.nest.flattened".to_string(),
                subject: "Intro".to_string(),
            },
            PrprojImportLine {
                text: "a speed ramp was imported as linear speed keyframes; Premiere's easing between them is not carried".to_string(),
                code: "prproj.speed_ramp.linear".to_string(),
                subject: String::new(),
            },
            // A code this build does not know: the English line still has to show.
            PrprojImportLine { text: "a line from a newer reader".to_string(), code: "prproj.future.code".to_string(), subject: String::new() },
        ],
    }
}

fn draw(language: Language) -> Harness<'static, FilmcraftApp> {
    let mut session = Session::default();
    session.execute("prefs.set", serde_json::json!({"key": "general.interfaceLanguage", "value": language.code()})).unwrap();
    i18n::set_current(language);
    let mut app = FilmcraftApp::new(session);
    assert_eq!(app.ui.language, language, "the interface is drawn in {language:?}");
    app.prproj_import = Some(report());
    app.dialog = Some(Dialog::PrprojImport);
    let snapshots = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    let mut b = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(10_000);
    if snapshots.is_some() {
        b = b.wgpu();
    }
    let mut h = b.build_eframe(move |_cc| app);
    for _ in 0..12 {
        h.step();
    }
    if let Some(dir) = snapshots {
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("prproj-import-report-{}.png", language.code()));
        let image = h.render().expect("wgpu render");
        image.save(&path).unwrap();
        // A log carries the picture when the artifact cannot be fetched: the workflow sets this and
        // the report is read straight from the job log.
        if std::env::var_os("FILMCRAFT_UI_SNAPSHOT_LOG").is_some() {
            // A smaller copy of the same frame, so the picture can be read out of the job log
            // without a megabyte of text.
            let small = image::imageops::resize(&image, 800, 514, image::imageops::FilterType::Lanczos3);
            let small_path = dir.join(format!("prproj-import-report-{}-small.png", language.code()));
            small.save(&small_path).unwrap();
            let bytes = std::fs::read(&small_path).unwrap();
            println!("SNAPSHOT_PNG_BASE64_SMALL prproj-import-report-{}:{}", language.code(), filmcraft_ui_egui::control::base64(&bytes));
        }
    }
    h
}

#[test]
fn the_premiere_report_says_what_came_across_and_what_did_not() {
    let h = draw(Language::En);
    assert!(h.query_by_label("Premiere Import").is_some(), "the report names itself");
    assert!(h.query_by_label("2 sequence(s) and 12 media file(s) came across.").is_some(), "the counts are stated");
    assert!(h.query_by_label_contains("Main Cut · Trailer").is_some(), "the sequences are named");
    assert!(h.query_by_label("These media files were not found (1):").is_some(), "the offline media is called out");
    assert!(h.query_by_label_contains("/media/b-roll/city night.mxf").is_some(), "the offline file is named");
    assert!(h.query_by_label("These did not come across exactly (4):").is_some(), "every reader line is listed");
    assert!(h.query_by_label_contains("effect Lumetri Color is not supported and was skipped").is_some(), "the unsupported effect is listed");
    assert!(h.query_by_label_contains("nested sequence Intro was flattened onto the timeline").is_some(), "the flattened nest is listed");
    assert!(h.query_by_label_contains("a line from a newer reader").is_some(), "a code this build does not know still shows its text");
    assert!(h.query_by_label("Close").is_some(), "the report can be closed");
    i18n::set_current(Language::En);
}

/// The same report in Arabic: the reader's codes carry into the interface language while Premiere's
/// own names stay as they are on the timeline.
#[test]
fn the_premiere_report_speaks_arabic() {
    let h = draw(Language::Ar);
    assert!(h.query_by_label("استيراد من بريمير").is_some(), "the title is Arabic");
    assert!(h.query_by_label("الحاجات دي مارتنقلتش بالظبط (4):").is_some(), "the skipped heading is Arabic");
    i18n::set_current(Language::En);
}

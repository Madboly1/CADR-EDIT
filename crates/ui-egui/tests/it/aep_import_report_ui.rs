//! The After Effects import report: what arrived, and every line that did not come across, listed in
//! full so nothing arrives quietly wrong. The reader writes each line in English and hands over a
//! code with it, so the dialog says the same thing in the interface language while After Effects'
//! own feature names stay in Latin.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use filmcraft_engine::Session;
use filmcraft_ui_egui::i18n::{self, Language};
use filmcraft_ui_egui::{AepImportLine, AepImportReport, Dialog, FilmcraftApp};

fn report() -> AepImportReport {
    AepImportReport {
        clips: 3,
        layers: 4,
        lines: vec![
            AepImportLine { text: "Trim Paths was not imported".to_string(), code: "aep.feature.not_imported".to_string(), subject: "Trim Paths".to_string() },
            AepImportLine {
                text: "Group 1 has no fill or stroke in the source; it was drawn in the default colour".to_string(),
                code: "aep.group.no_paint".to_string(),
                subject: "Group 1".to_string(),
            },
            // A code this build does not know: the English line still has to show.
            AepImportLine { text: "a line from a newer reader".to_string(), code: "aep.future.code".to_string(), subject: String::new() },
        ],
    }
}

fn draw(language: Language) -> Harness<'static, FilmcraftApp> {
    // The interface language is a preference the app applies as it starts, so the session carries it
    // before the app exists; `set_current` covers the strings drawn outside a panel.
    let mut session = Session::default();
    session.execute("prefs.set", serde_json::json!({"key": "general.interfaceLanguage", "value": language.code()})).unwrap();
    i18n::set_current(language);
    let mut app = FilmcraftApp::new(session);
    assert_eq!(app.ui.language, language, "the interface is drawn in {language:?}");
    app.aep_import = Some(report());
    app.dialog = Some(Dialog::AepImport);
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..12 {
        h.step();
    }
    h
}

#[test]
fn the_import_report_lists_every_line_that_did_not_come_across() {
    let h = draw(Language::En);
    assert!(h.query_by_label("After Effects Import").is_some(), "the report names itself");
    assert!(h.query_by_label("Trim Paths was not imported").is_some(), "the report lists the unmapped feature");
    assert!(
        h.query_by_label("Group 1 has no fill or stroke in the source; it was drawn in the default colour").is_some(),
        "the report lists the group that arrived without paint"
    );
    assert!(h.query_by_label("a line from a newer reader").is_some(), "a code this build does not know still shows its text");
    assert!(h.query_by_label("Close").is_some(), "the report can be closed");
    i18n::set_current(Language::En);
}

#[test]
fn the_import_report_speaks_arabic_and_keeps_after_effects_feature_names() {
    let h = draw(Language::Ar);
    assert!(h.query_by_label("استيراد من أفتر إفكتس").is_some(), "the title is Arabic");
    assert!(h.query_by_label("«Trim Paths» مستوردش").is_some(), "the feature line is Arabic around the After Effects name");
    assert!(
        h.query_by_label("«Group 1» ملهاش fill ولا stroke في الملف الأصلي، فرسمناها باللون الافتراضي").is_some(),
        "the paint line is Arabic and keeps the layer's own name"
    );
    assert!(h.query_by_label("a line from a newer reader").is_some(), "an unknown code still shows a readable line");
    i18n::set_current(Language::En);
}

// The After Effects import report test ends here.

/// The two pictures of this work: the File menu with the import entry, and the report dialog in
/// Arabic. Rendered by the app itself, and only when the UI snapshots workflow asks for them
/// (`FILMCRAFT_UI_SNAPSHOT_DIR`), so the gate never writes files.
#[test]
fn the_file_menu_and_the_report_are_photographed() {
    let Some(dir) = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();

    let mut dialog = draw(Language::Ar);
    match dialog.render() {
        Ok(img) => {
            img.save(dir.join("aep-import-report-ar.png")).unwrap();
            eprintln!("wrote aep-import-report-ar.png");
        }
        Err(e) => eprintln!("snapshot aep-import-report-ar.png skipped: {e}"),
    }
    i18n::set_current(Language::En);

    // The File menu with the import entry, in an Arabic interface and nothing else open.
    let mut session = Session::default();
    session.execute("prefs.set", serde_json::json!({"key": "general.interfaceLanguage", "value": "ar"})).unwrap();
    i18n::set_current(Language::Ar);
    let app = FilmcraftApp::new(session);
    let mut menu = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..12 {
        menu.step();
    }
    let file = Language::Ar.tr("File");
    menu.get_by_label(file).click();
    for _ in 0..6 {
        menu.step();
    }
    match menu.render() {
        Ok(img) => {
            img.save(dir.join("aep-import-file-menu-ar.png")).unwrap();
            eprintln!("wrote aep-import-file-menu-ar.png");
        }
        Err(e) => eprintln!("snapshot aep-import-file-menu-ar.png skipped: {e}"),
    }
    i18n::set_current(Language::En);
}

// The After Effects import snapshot ends here.

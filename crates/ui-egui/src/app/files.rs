use super::{EXPORT_SAVE_DIALOGS, FileDialog, FilmcraftApp, Value, json, panels};

impl FilmcraftApp {
    // ---------------------------------------------------------------- files

    /// Destination of imports started from the currently shown Project panel view.
    pub fn import_bin(&self) -> filmcraft_project::BinId {
        panels::project::view_of(self, panels::project::shown_inst(self)).bin
    }

    pub fn file_dialog(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        match id {
            "file.import" => {
                let exts: Vec<&str> = filmcraft_media::VIDEO_EXTENSIONS
                    .iter()
                    .chain(filmcraft_media::AUDIO_EXTENSIONS)
                    .chain(filmcraft_media::STILL_EXTENSIONS)
                    .chain(filmcraft_media::TEMPLATE_EXTENSIONS)
                    .chain(&["srt", "vtt", "scc", "edl", "xml", "fcpxml", "otio", "aaf", "omf", "prfpset", "prproj"])
                    .copied()
                    .collect();
                let bin = params.get("bin").cloned();
                self.pick(FileDialog::open_files(&exts), move |app, paths| {
                    if paths.is_empty() {
                        return Ok(Value::Null);
                    }
                    let bin = bin.unwrap_or_else(|| json!(app.import_bin().0));
                    let r = app.session.execute("file.import", json!({"paths": paths, "bin": bin})).map_err(|e| e.to_string());
                    if let Ok(v) = &r {
                        if let Some(errs) = v.get("errors").and_then(Value::as_array)
                            && !errs.is_empty()
                        {
                            app.ui.status = errs.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ");
                        } else if let Some(presets) = v.get("presets").and_then(Value::as_array)
                            && !presets.is_empty()
                        {
                            if !app.ui.expanded_fx.contains(&"Presets".to_string()) {
                                app.ui.expanded_fx.push("Presets".to_string());
                            }
                            app.ui.status = tlf!("Imported {n} preset(s)", n = presets.len());
                        }
                    }
                    r
                })
            }
            // File ▸ Import with Image Sequence: choose the first numbered still
            "file.importImageSequence" => self.pick(FileDialog::open_files(filmcraft_media::STILL_EXTENSIONS), |app, paths| {
                let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                let r = app.session.execute("file.importImageSequence", json!({"path": path})).map_err(|e| e.to_string());
                if let Err(e) = &r {
                    app.ui.status = e.clone();
                }
                r
            }),
            "file.saveAs" | "file.save" | "file.saveCopy" => {
                let suggested =
                    if id == "file.saveCopy" { format!("{} copy.fcproj", self.session.project.name) } else { format!("{}.fcproj", self.session.project.name) };
                let cmd = if id == "file.saveCopy" { "file.saveCopy" } else { "file.saveAs" };
                self.pick(FileDialog::SaveProject { name: suggested }, move |app, paths| {
                    let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                    let r = app.session.execute(cmd, json!({"path": path})).map_err(|e| e.to_string());
                    match &r {
                        Ok(_) => crate::menus::saved_status(app, cmd, &path),
                        Err(e) => app.ui.status = e.clone(),
                    }
                    r
                })
            }
            "file.open" => self.pick(FileDialog::OpenProject, |app, paths| {
                let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                if let Some(asked) = crate::panels::clip_dialogs::ask_before_open(app, &path) {
                    return asked;
                }
                let r = app.session.execute("file.open", json!({"path": path})).map_err(|e| e.to_string());
                match &r {
                    Ok(_) if app.ui.mode == crate::state::Mode::Import => app.ui.mode = crate::state::Mode::Edit,
                    Err(e) => app.ui.status = e.clone(),
                    _ => {}
                }
                r
            }),
            "graphics.newFromFile" => {
                let exts: Vec<&str> = filmcraft_media::STILL_EXTENSIONS.iter().chain(filmcraft_media::VIDEO_EXTENSIONS).copied().collect();
                self.pick(FileDialog::open_files(&exts), |app, paths| {
                    let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                    app.session.execute("graphics.newFromFile", json!({"path": path})).map_err(|e| e.to_string())
                })
            }
            // File ▸ Import Premiere Project…: the project's sequences, tracks and clips are placed
            // in the open project, then the dialog lists what came across, what stayed offline and
            // every line the reader reported, so nothing arrives quietly wrong.
            "file.importPrproj" => self.pick(FileDialog::open_files(&["prproj"]), |app, paths| {
                let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                let r = app.session.execute("file.importPrproj", json!({"path": path})).map_err(|e| e.to_string());
                if let Ok(v) = &r {
                    app.ui.status = prproj_summary(v);
                    app.prproj_import = Some(prproj_report(app, v));
                    app.dialog = Some(crate::Dialog::PrprojImport);
                }
                r
            }),
            // File ▸ Import After Effects Shapes…: the reader maps shape layers onto graphic clips,
            // and the dialog that follows lists everything it could not carry across.
            "file.importAep" => self.pick(FileDialog::open_files(&["aep"]), |app, paths| {
                let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                let r = app.session.execute("file.importAep", json!({"path": path})).map_err(|e| e.to_string());
                match &r {
                    Ok(v) => {
                        let clips = v["clips"].as_u64().unwrap_or(0);
                        let layers = v["layers"].as_u64().unwrap_or(0);
                        // `skipped_detail` carries the same lines as `skipped` with the code and
                        // subject the dialog translates; an engine that predates it answers with
                        // `skipped` alone, which the dialog shows as the reader wrote it.
                        let detail = v["skipped_detail"].as_array();
                        let lines: Vec<crate::AepImportLine> = match detail {
                            Some(rows) => rows
                                .iter()
                                .map(|row| crate::AepImportLine {
                                    text: row["text"].as_str().unwrap_or_default().to_string(),
                                    code: row["code"].as_str().unwrap_or_default().to_string(),
                                    subject: row["subject"].as_str().unwrap_or_default().to_string(),
                                })
                                .collect(),
                            None => v["skipped"]
                                .as_array()
                                .map(|a| {
                                    a.iter().filter_map(|s| s.as_str()).map(|s| crate::AepImportLine { text: s.to_string(), ..Default::default() }).collect()
                                })
                                .unwrap_or_default(),
                        };
                        app.ui.status = tlf!("Imported {clips} clip(s)", clips);
                        app.aep_import = Some(crate::AepImportReport { clips, layers, lines });
                        app.dialog = Some(crate::Dialog::AepImport);
                    }
                    Err(e) => app.ui.status = e.clone(),
                }
                r
            }),
            "captions.import" => self.pick(FileDialog::open_files(&["srt", "vtt", "scc", "mcc", "stl", "ttml", "dfxp", "xml"]), |app, paths| {
                let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
                app.session.execute("captions.import", json!({"path": path})).map_err(|e| e.to_string())
            }),
            _ => match EXPORT_SAVE_DIALOGS.iter().find(|(c, ..)| *c == id) {
                Some(&(_, filter, ext)) => self.export_save_dialog(id, filter, ext, params),
                None => Err(format!("no dialog for {id}")),
            },
        }
    }

    /// File ▸ Export ▸ EDL…, Final Cut Pro XML… etc. from the menus (#382): ask where to save, then
    /// run the command with that `path` and the rest of `params`.
    fn export_save_dialog(&mut self, id: &str, filter: &str, ext: &str, params: &Value) -> Result<Value, String> {
        filmcraft_engine::find_command(id).map_or(Ok(()), |c| (c.enabled)(&self.session))?;
        if !FileDialog::save_as(filter, &[ext], "").available(&self.hooks) {
            return Err("no save dialog available: run the command with a `path`".into());
        }
        // Timelines are named after the sequence; a selection must not suggest the open project's file.
        let sequence = self.session.state.active_sequence.and_then(|s| self.session.project.item(s)).map(|i| i.name.clone());
        let stem = match id {
            "file.exportAle" => self.session.project.name.clone(),
            "file.exportSelectionProject" => format!("{} selection", self.session.project.name),
            _ => sequence.unwrap_or_else(|| self.session.project.name.clone()),
        };
        let stem: String = stem.chars().map(|c| if matches!(c, '/' | '\\') || c.is_control() { '-' } else { c }).collect();
        let stem = if stem.trim().is_empty() { "Untitled".to_string() } else { stem };
        let mut p = params.as_object().cloned().unwrap_or_default();
        let id = id.to_string();
        self.pick(FileDialog::save_as(filter, &[ext], &format!("{stem}.{ext}")), move |app, paths| {
            let Some(path) = paths.into_iter().next() else { return Ok(Value::Null) };
            p.insert("path".into(), json!(path));
            let r = app.session.execute(&id, Value::Object(p)).map_err(|e| e.to_string());
            app.ui.status = match &r {
                Ok(_) => tlf!("Exported {path}", path),
                Err(e) => e.clone(),
            };
            r
        })
    }
}

/// What the Premiere import placed, read back from the command's answer: the sequence names that
/// came across, the media that linked or stayed offline, and the reader's report lines with the code
/// and subject the dialog translates. An engine that predates `reportDetail` answers with `report`
/// alone, which the dialog shows as the reader wrote it.
fn prproj_report(app: &FilmcraftApp, v: &Value) -> crate::PrprojImportReport {
    let sequences: Vec<String> = v["sequences"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_u64)
                .filter_map(|id| app.session.project.item(filmcraft_project::ItemId(id)))
                .map(|item| item.name.clone())
                .collect()
        })
        .unwrap_or_default();
    let linked = v["linkedMedia"].as_u64().unwrap_or(0);
    let offline: Vec<String> = v["offlineMedia"].as_array().map(|rows| rows.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let lines: Vec<crate::PrprojImportLine> = match v["reportDetail"].as_array() {
        Some(rows) => rows
            .iter()
            .map(|row| crate::PrprojImportLine {
                text: row["text"].as_str().unwrap_or_default().to_string(),
                code: row["code"].as_str().unwrap_or_default().to_string(),
                subject: row["subject"].as_str().unwrap_or_default().to_string(),
            })
            .collect(),
        None => v["report"]
            .as_array()
            .map(|rows| rows.iter().filter_map(Value::as_str).map(|text| crate::PrprojImportLine { text: text.to_string(), ..Default::default() }).collect())
            .unwrap_or_default(),
    };
    crate::PrprojImportReport { sequences, linked, offline, lines }
}

/// One line for the status bar after a Premiere project is placed: how many sequences came across,
/// how many media files were linked, and how many are offline. What could not be represented is in
/// the import report, so the line only points at it.
fn prproj_summary(v: &Value) -> String {
    let sequences = v.get("sequences").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let linked = v.get("linkedMedia").and_then(Value::as_u64).unwrap_or(0);
    let offline = v.get("offlineMedia").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let notes = v.get("report").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    if offline > 0 {
        tlf!("Imported {sequences} sequence(s), {linked} media file(s) linked, {offline} offline", sequences, linked, offline)
    } else if notes > 0 {
        tlf!("Imported {sequences} sequence(s), {linked} media file(s) linked, {notes} note(s) in the report", sequences, linked, notes)
    } else {
        tlf!("Imported {sequences} sequence(s), {linked} media file(s) linked", sequences, linked)
    }
}

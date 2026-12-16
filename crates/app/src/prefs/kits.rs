use crate::toolkit::Space;
use crate::toolkit::text;
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText, Ui};
use fades_engine::fx_pattern::{PATTERNS, RESOLUTIONS, pattern_index, pitch_semitones};

use super::Prefs;
use super::search;
use crate::fx_view::resolution_label;
use crate::i18n::tr;
use crate::kits::{EARLIER_EXTENSION, EXTENSION, Kit, KitLibrary, OLD_EXTENSION};
use crate::modal::{self, Ask};
use crate::select::select;
use crate::{theme, widgets};

#[derive(Debug, Default)]
pub(super) struct KitEditor {
    selected: Option<String>,
    pattern: usize,
    error: Option<String>,
    delete_ask: Option<Ask<String>>,
    restore_ask: Option<Ask<()>>,
}

impl Prefs {
    pub(super) fn drum_machine(&mut self, ui: &mut Ui, kits: &mut KitLibrary) {
        search::heading(ui, "Kits");
        self.kit_toolbar(ui, kits);
        if let Some(e) = &self.kit.error {
            ui.label(RichText::new(e).color(theme::get(ui.ctx()).danger));
        }
        ui.add_space(Space::M);
        let selected = self
            .kit
            .selected
            .clone()
            .filter(|id| kits.find(id).is_some())
            .or_else(|| kits.kits().first().map(|k| k.id.clone()));
        self.kit.selected.clone_from(&selected);
        let Some(id) = selected else {
            text::note(
                ui,
                tr("No kits yet: make one with New or restore the factory kits."),
            );
            return;
        };
        let Some(mut kit) = kits.find(&id).map(|k| k.kit.clone()) else {
            return;
        };
        let before = kit.clone();
        kit_details(ui, &mut kit);
        ui.add_space(Space::L);
        self.kit_sounds(ui, &id, &mut kit, kits);
        ui.add_space(Space::L);
        self.kit_grid(ui, &mut kit);
        if kit != before
            && let Err(e) = kits.save(&id, &kit)
        {
            self.kit.error = Some(e.to_string());
        }
    }

    fn kit_toolbar(&mut self, ui: &mut Ui, kits: &mut KitLibrary) {
        if let Some(id) = modal::show(ui.ctx(), &mut self.kit.delete_ask) {
            match kits.kit_to_trash(&id) {
                Ok(kit) => self.kits_to_trash.push(kit),
                Err(e) => self.kit.error = Some(e.to_string()),
            }
        }
        if modal::show(ui.ctx(), &mut self.kit.restore_ask).is_some() {
            kits.install_factory(true);
        }
        let result = ui
            .horizontal(|ui| -> anyhow::Result<()> {
                let current = self
                    .kit
                    .selected
                    .as_ref()
                    .and_then(|id| kits.find(id))
                    .map_or_else(|| "—".to_owned(), |k| k.kit.name.clone());
                select("kit-pick", current).width(180.0).show(ui, |ui| {
                    for k in kits.kits() {
                        let on = self.kit.selected.as_ref() == Some(&k.id);
                        if ui.selectable_label(on, &k.kit.name).clicked() {
                            self.kit.selected = Some(k.id.clone());
                        }
                    }
                });
                if crate::toolkit::add_button(ui, "New kit").clicked() {
                    self.kit.selected = Some(kits.create("New kit")?);
                }
                let selected = self.kit.selected.clone();
                ui.add_enabled_ui(selected.is_some(), |ui| -> anyhow::Result<()> {
                    let Some(id) = selected else { return Ok(()) };
                    if ui.button(tr("Duplicate")).clicked() {
                        self.kit.selected = Some(kits.duplicate(&id)?);
                    }
                    if ui.button(tr("Delete")).clicked() {
                        self.kit.delete_ask = Some(ask_delete(kits, &id));
                    }
                    let export = ui.button(tr("Export…"));
                    let kit = id.clone();
                    if let Some((kit, to)) =
                        crate::dialog::ask(export.id, export.clicked(), move || {
                            let to = crate::native_dialog::FileDialog::new()
                                .add_filter("Kit", &[EXTENSION])
                                .set_file_name(format!("{kit}.{EXTENSION}"))
                                .save_file()?;
                            Some((kit, to))
                        })
                    {
                        kits.export(&kit, &to)?;
                    }
                    Ok(())
                })
                .inner?;
                let import = ui.button(tr("Import…"));
                if let Some(from) = crate::dialog::ask(import.id, import.clicked(), || {
                    crate::native_dialog::FileDialog::new()
                        .add_filter("Kit", &[EXTENSION, EARLIER_EXTENSION, OLD_EXTENSION])
                        .pick_file()
                }) {
                    self.kit.selected = Some(kits.import(&from)?);
                }
                if ui
                    .button(tr("Restore factory kits"))
                    .on_hover_text(tr(
                        "Adds the kits that come with Fades again, undoing their edits",
                    ))
                    .clicked()
                {
                    self.kit.restore_ask = Some(ask_restore());
                }
                Ok(())
            })
            .inner;
        match result {
            Ok(()) => {}
            Err(e) => self.kit.error = Some(e.to_string()),
        }
    }
}

fn kit_details(ui: &mut Ui, kit: &mut Kit) {
    egui::Grid::new("kit-details")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            search::title(ui, "Name");
            ui.text_edit_singleline(&mut kit.name);
            ui.end_row();
            search::title(ui, "Author");
            ui.text_edit_singleline(&mut kit.author);
            ui.end_row();
            let [decay, pitch, pattern, volume] = &mut kit.knobs;
            search::title(ui, "Decay when picked");
            ui.add(egui::Slider::new(decay, 0.0..=1.0).show_value(false));
            ui.end_row();
            search::title(ui, "Pitch when picked");
            ui.add(
                egui::Slider::new(pitch, 0.0..=1.0)
                    .custom_formatter(|v, _| format!("{:+.1} st", pitch_semitones(v as f32))),
            );
            ui.end_row();
            search::title(ui, "Pattern when picked");
            let mut n = pattern_index(*pattern) + 1;
            if ui
                .add(egui::DragValue::new(&mut n).range(1..=PATTERNS).prefix("P"))
                .changed()
            {
                *pattern = (n as f32 - 0.5) / PATTERNS as f32;
            }
            ui.end_row();
            search::title(ui, "Volume when picked");
            ui.add(egui::Slider::new(volume, 0.0..=1.0).show_value(false));
            ui.end_row();
        });
}

impl Prefs {
    fn kit_sounds(&mut self, ui: &mut Ui, id: &str, kit: &mut Kit, kits: &mut KitLibrary) {
        search::heading(ui, "Sounds");
        let mut remove = None;
        egui::Grid::new("kit-sounds")
            .num_columns(5)
            .spacing(Space::DENSE)
            .striped(true)
            .show(ui, |ui| {
                for (i, sound) in kit.sounds.iter_mut().enumerate() {
                    ui.add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut sound.name));
                    text::note(ui, &sound.file);
                    ui.add(
                        egui::DragValue::new(&mut sound.level_db)
                            .range(-24.0..=12.0)
                            .speed(0.1)
                            .suffix(" dB"),
                    )
                    .on_hover_text(tr("Level"));
                    if ui
                        .button("▶")
                        .on_hover_text(tr("Preview in the headphones"))
                        .clicked()
                    {
                        match kits.preview(id, &sound.file) {
                            Ok(track) => self.preview = Some(track),
                            Err(e) => self.kit.error = Some(e.to_string()),
                        }
                    }
                    if ui
                        .button("×")
                        .on_hover_text(tr("Remove the sound"))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        let add = crate::toolkit::add_button(ui, "Add sounds…");
        let kit_id = id.to_owned();
        if let Some((kit_id, files)) = crate::dialog::ask(add.id, add.clicked(), move || {
            let files = crate::native_dialog::FileDialog::new()
                .add_filter("Audio", crate::AUDIO_EXTENSIONS)
                .pick_files()?;
            Some((kit_id, files))
        }) && kit_id == id
        {
            self.add_sounds(id, kit, &files, kits);
        }
        if let Some(i) = remove {
            match kits.sound_to_trash(id, i) {
                Ok(Some(file)) => self.kits_to_trash.push(file),
                Ok(None) => *kit = kits.find(id).map_or_else(|| kit.clone(), |k| k.kit.clone()),
                Err(e) => self.kit.error = Some(e.to_string()),
            }
        }
    }

    fn add_sounds(&mut self, id: &str, kit: &mut Kit, files: &[PathBuf], kits: &mut KitLibrary) {
        if let Err(e) = kits.save(id, kit) {
            self.kit.error = Some(e.to_string());
            return;
        }
        for file in files {
            if let Err(e) = kits.add_sound(id, file) {
                self.kit.error = Some(format!("{}: {e}", file_label(file)));
            }
        }
        if let Some(k) = kits.find(id) {
            kit.clone_from(&k.kit);
        }
    }

    fn kit_grid(&mut self, ui: &mut Ui, kit: &mut Kit) {
        search::heading(ui, "Patterns");
        ui.horizontal(|ui| {
            for n in 0..PATTERNS {
                ui.selectable_value(&mut self.kit.pattern, n, format!("P{}", n + 1));
            }
        });
        let n = self.kit.pattern.min(PATTERNS - 1);
        let accent = theme::get(ui.ctx()).accent;
        egui::Grid::new("kit-grid")
            .num_columns(4)
            .spacing(Space::DENSE)
            .show(ui, |ui| {
                for sound in &mut kit.sounds {
                    ui.label(&sound.name);
                    let steps = &mut sound.patterns[n];
                    if let Some(i) =
                        widgets::step_row(ui, steps.bits, steps.cells(), None, accent, 560.0)
                    {
                        let on = !steps.on(i);
                        steps.set(i, on);
                    }
                    if ui.small_button(tr("Clear")).clicked() {
                        steps.bits = 0;
                    }
                    let mut per_beat = steps.per_beat;
                    select(
                        ("kit-resolution", &sound.file, n),
                        resolution_label(per_beat),
                    )
                    .width(56.0)
                    .options(
                        ui,
                        &mut per_beat,
                        RESOLUTIONS.map(|r| (r, resolution_label(r))),
                    )
                    .on_hover_text(tr("Steps of a beat: the grid and what ROLL repeats at"));
                    if per_beat != steps.per_beat {
                        *steps = steps.rescaled(per_beat);
                    }
                    ui.end_row();
                }
            });
        if kit.sounds.is_empty() {
            text::note(ui, tr("Add sounds to write their patterns."));
        }
    }
}

fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn ask_restore() -> Ask<()> {
    Ask::destructive(
        "Restore factory kits",
        "Restore the kits that come with Fades? Your edits to them will be lost.",
        "Restore",
        (),
    )
}

fn ask_delete(kits: &KitLibrary, id: &str) -> Ask<String> {
    let name = kits.find(id).map_or(id, |k| k.kit.name.as_str());
    Ask::destructive(
        "Delete kit",
        format!("Move the kit “{name}” and its sound files to the Trash?"),
        "Delete",
        id.to_owned(),
    )
}

use crate::toolkit::{Space, Width};
use eframe::egui::{self, Ui};
use fades_formats::nml::MusicalKey;
use fades_library::smart::{self, Attribute, Kind, Op, Query, Term};

use crate::i18n::tr;
use crate::search_combo;
use crate::select::select;
use crate::toolkit::popup::{self, Answer, Popup, Size};
use crate::toolkit::{Button, Icon};

const OFFERED: [Attribute; 29] = [
    Attribute::All,
    Attribute::Color,
    Attribute::Artist,
    Attribute::Bitrate,
    Attribute::Bpm,
    Attribute::CatalogNo,
    Attribute::Comment,
    Attribute::Comment2,
    Attribute::FilePath,
    Attribute::FileName,
    Attribute::Genre,
    Attribute::Label,
    Attribute::Mix,
    Attribute::Producer,
    Attribute::Release,
    Attribute::Remixer,
    Attribute::Title,
    Attribute::Key,
    Attribute::KeyText,
    Attribute::PlayCount,
    Attribute::ImportDate,
    Attribute::ReleaseDate,
    Attribute::LastPlayedDate,
    Attribute::Rating,
    Attribute::Time,
    Attribute::Played,
    Attribute::Analyzed,
    Attribute::AnalysisLocked,
    Attribute::Collection,
];

const UNITS: [(&str, &str); 4] = [
    ("days", "DAYS_AGO"),
    ("weeks", "WEEKS_AGO"),
    ("months", "MONTHS_AGO"),
    ("years", "YEARS_AGO"),
];

#[derive(Debug, Clone, PartialEq)]
struct Row {
    attribute: Attribute,
    choice: usize,
    value: String,
    unit: usize,
}

impl Row {
    fn new(attribute: Attribute) -> Self {
        let value = match attribute.kind() {
            Kind::Bool => "TRUE",
            Kind::Choice if attribute == Attribute::Collection => "",
            Kind::Choice => "Red",
            Kind::Rating => "5",
            Kind::Key => "0",
            _ => "",
        };
        Self {
            attribute,
            choice: 0,
            value: value.to_owned(),
            unit: 0,
        }
    }

    fn choice(&self) -> smart::Choice {
        let all = smart::choices(self.attribute.kind());
        all[self.choice.min(all.len() - 1)]
    }

    fn from_term(term: &Term) -> Self {
        let kind = term.attribute.kind();
        let mut row = Self::new(term.attribute);
        let relative = kind == Kind::Date && term.value.contains('(');
        let blank = kind == Kind::Text && term.value.is_empty();
        row.choice = smart::choices(kind)
            .iter()
            .position(|c| c.op == term.op && c.relative == relative && c.blank == blank)
            .or_else(|| {
                // Another kind of rule on an empty value (`contains ""`).
                smart::choices(kind).iter().position(|c| c.op == term.op)
            })
            .unwrap_or(0);
        row.value = match kind {
            Kind::Date if relative => {
                let (unit, n) = term.value.split_once('(').unwrap_or(("DAYS_AGO", "1)"));
                row.unit = UNITS.iter().position(|u| u.1 == unit).unwrap_or(0);
                n.trim_end_matches(')').to_owned()
            }
            Kind::Date => term.value.replace('-', "/"),
            Kind::Tempo | Kind::Key if term.follows_master() => smart::MASTER.to_owned(),
            Kind::Key => MusicalKey::parse(&term.value)
                .map_or_else(|| term.value.clone(), |k| k.value().to_string()),
            _ => term.value.clone(),
        };
        row
    }

    fn term(&self) -> Result<Term, &'static str> {
        let choice = self.choice();
        let kind = self.attribute.kind();
        let v = self.value.trim();
        let value = match kind {
            Kind::Text if choice.blank => String::new(),
            Kind::Text => {
                let needs_value = matches!(
                    choice.op,
                    Op::Contains | Op::NotContains | Op::StartsWith | Op::EndsWith
                );
                if needs_value && v.is_empty() {
                    return Err(
                        "Please enter a value! Empty values are not supported for this operator.",
                    );
                }
                v.to_owned()
            }
            Kind::Tempo | Kind::Key if smart::is_master(v) => smart::MASTER.to_owned(),
            Kind::Tempo | Kind::Number | Kind::Rating => {
                v.parse::<f64>()
                    .map_err(|_| "Please enter a valid number!")?;
                v.to_owned()
            }
            Kind::Date if choice.relative => {
                let n: u32 = v.parse().map_err(|_| "Please enter a valid number!")?;
                format!("{}({n})", UNITS[self.unit].1)
            }
            Kind::Date => {
                let parts: Vec<u32> = v
                    .split('/')
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .map_err(|_| INVALID_DATE)?;
                match parts.as_slice() {
                    [y, m, d] if (1..=12).contains(m) && (1..=31).contains(d) => {
                        format!("{y:04}-{m:02}-{d:02}")
                    }
                    _ => return Err(INVALID_DATE),
                }
            }
            Kind::Duration => {
                smart::parse_duration(v).ok_or(
                    "Please fill a valid time duration! The format should be mm:ss or h:mm:ss.",
                )?;
                v.to_owned()
            }
            Kind::Key => {
                let key = v.parse::<u8>().ok().and_then(MusicalKey::from_value);
                key.ok_or("Please select a key!")?.open_key()
            }
            Kind::Choice if self.attribute == Attribute::Collection && v.is_empty() => {
                return Err("Please choose a collection!");
            }
            Kind::Bool | Kind::Choice => v.to_owned(),
        };
        Ok(Term {
            attribute: self.attribute,
            op: choice.op,
            value,
        })
    }
}

const INVALID_DATE: &str = "Please fill a valid date! The format should be YYYY/MM/DD.";

/// The value choice that makes a BPM or key rule follow the tempo-master deck.
const MASTER_DECK: &str = "the master deck";

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Save {
        node: Option<i64>,
        parent: Option<i64>,
        name: String,
        query: String,
    },
}

#[derive(Debug, Clone)]
pub struct SmartlistEditor {
    node: Option<i64>,
    parent: Option<i64>,
    name: String,
    all: bool,
    rows: Vec<Row>,
    raw: Option<String>,
    error: Option<String>,
}

impl SmartlistEditor {
    pub fn create(parent: Option<i64>, name: String) -> Self {
        Self {
            node: None,
            parent,
            name,
            all: true,
            rows: vec![Row::new(Attribute::Title)],
            raw: None,
            error: None,
        }
    }

    pub fn edit(node: i64, name: String, query: &str) -> Self {
        let parsed = Query::parse(query).ok();
        let (rows, all, raw) = match parsed.as_ref().and_then(Query::as_terms) {
            Some((terms, all)) => (terms.iter().map(Row::from_term).collect(), all, None),
            None => (Vec::new(), true, Some(query.to_owned())),
        };
        Self {
            node: Some(node),
            parent: None,
            name,
            all,
            rows,
            raw,
            error: None,
        }
    }

    fn query(&self) -> Result<String, String> {
        if let Some(raw) = &self.raw {
            return Query::parse(raw)
                .map(|_| raw.clone())
                .map_err(|e| e.to_string());
        }
        if self.rows.is_empty() {
            return Err("Add at least one condition.".to_owned());
        }
        let terms = self
            .rows
            .iter()
            .map(Row::term)
            .collect::<Result<Vec<_>, _>>()
            .map_err(str::to_owned)?;
        Ok(Query::from_terms(terms, self.all).to_string())
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        open: &mut bool,
        collections: &[String],
        preview: impl Fn(&str) -> usize,
    ) -> Option<Outcome> {
        let title = if self.node.is_some() {
            "Edit Smartlist"
        } else {
            "New Smartlist"
        };
        let query = self.query();
        let error = match (&query, &self.error) {
            (Err(e), _) | (Ok(_), Some(e)) => tr(e).to_owned(),
            (Ok(_), None) => String::new(),
        };
        // Enter in the query field is a new line, not Save.
        let raw_id = egui::Id::unique("smartlist-raw-query");
        let typing_query = self.raw.is_some() && ctx.memory(|m| m.has_focus(raw_id));
        let popup = Popup::new("smartlist", title)
            .size(Size::Large {
                default: egui::vec2(640.0, 340.0),
                min: egui::vec2(560.0, 220.0),
            })
            .cancel("Cancel")
            .primary("Save")
            .enabled(query.is_ok())
            .enter(!typing_query)
            .error(error);
        let answer = popup
            .show(ctx, |ui| {
                popup::field(ui, "Name", |ui| ui.text_edit_singleline(&mut self.name));
                ui.add_space(Space::S);
                if let Some(raw) = &mut self.raw {
                    crate::toolkit::text::caption(ui, tr("Query"));
                    ui.add(
                        egui::TextEdit::multiline(raw)
                            .id(raw_id)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                } else {
                    crate::widgets::check(ui, &mut self.all, "Match all conditions");
                    egui::ScrollArea::vertical()
                        .id_salt("smartlist-rows")
                        .max_height((ui.available_height() - 30.0).max(60.0))
                        .show(ui, |ui| self.rows_ui(ui, collections));
                }
                if let Ok(q) = &query {
                    let n = preview(q);
                    ui.add_space(Space::S);
                    popup::hint(ui, &format!("{n} {}", tr("matching tracks")));
                }
            })
            .answer;
        match answer {
            Some(Answer::Cancel) => *open = false,
            Some(Answer::Primary) => return self.save(query),
            Some(Answer::Extra(_)) | None => {}
        }
        None
    }

    /// Save pressed: the smartlist to save, or the error on a bad name.
    fn save(&mut self, query: Result<String, String>) -> Option<Outcome> {
        let query = query.ok()?;
        if fades_library::playlists::valid_name(&self.name) {
            return Some(Outcome::Save {
                node: self.node,
                parent: self.parent,
                name: self.name.clone(),
                query,
            });
        }
        self.error = Some(
            "Please enter a valid name! The name should not start with an '_' \
             or contain '$' and '\\'."
                .to_owned(),
        );
        None
    }

    fn rows_ui(&mut self, ui: &mut Ui, collections: &[String]) {
        let mut remove = None;
        let mut add = None;
        let rows = self.rows.len();
        for (i, row) in self.rows.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let fields: Vec<_> = OFFERED
                    .iter()
                    .map(|&a| search_combo::Entry::item(a, a.name(), row.attribute == a))
                    .collect();
                if let (_, Some(a)) =
                    search_combo::show(ui, ("smart-attr", i), row.attribute.name(), 130.0, &fields)
                    && row.attribute != a
                {
                    *row = Row::new(a);
                    if a == Attribute::Collection {
                        row.value = collections.first().cloned().unwrap_or_default();
                    }
                }
                let choices = smart::choices(row.attribute.kind());
                select(("smart-op", i), row.choice().label)
                    .width(150.0)
                    .options(
                        ui,
                        &mut row.choice,
                        choices.iter().enumerate().map(|(n, c)| (n, c.label)),
                    );
                value_ui(ui, i, row, collections);
                let small = egui::vec2(22.0, 22.0);
                if ui
                    .add_enabled(rows > 1, Button::icon(Icon::Minus).size(small))
                    .on_hover_text(tr("Remove condition"))
                    .clicked()
                {
                    remove = Some(i);
                }
                if crate::toolkit::add_button(ui, "Add condition").clicked() {
                    add = Some(i + 1);
                }
            });
        }
        if let Some(i) = remove {
            self.rows.remove(i);
        }
        if let Some(i) = add {
            self.rows.insert(i, Row::new(Attribute::Title));
        }
    }
}

fn value_ui(ui: &mut Ui, i: usize, row: &mut Row, collections: &[String]) {
    let text = |ui: &mut Ui, value: &mut String, hint: &str| {
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(Width::FIELD),
        );
    };
    match row.attribute.kind() {
        Kind::Bool => {
            let shown = if row.value == "FALSE" {
                "False"
            } else {
                "True"
            };
            select(("smart-bool", i), shown).options(
                ui,
                &mut row.value,
                [("TRUE".to_owned(), "True"), ("FALSE".to_owned(), "False")],
            );
        }
        Kind::Rating => {
            use crate::star_rating::{STARS, atom, rating};
            let shown = rating(row.value.parse().unwrap_or(0));
            select(("smart-rating", i), "")
                .content(atom(shown))
                .options(
                    ui,
                    &mut row.value,
                    (0..=STARS).map(|n| (n.to_string(), atom(rating(n)))),
                );
        }
        Kind::Key => {
            let key = row
                .value
                .parse::<u8>()
                .ok()
                .and_then(MusicalKey::from_value);
            let shown = if smart::is_master(&row.value) {
                tr(MASTER_DECK).to_owned()
            } else {
                key.map_or_else(String::new, |k| format!("{k} ({})", k.open_key()))
            };
            let master = (smart::MASTER.to_owned(), tr(MASTER_DECK).to_owned());
            select(("smart-key", i), shown).options(
                ui,
                &mut row.value,
                std::iter::once(master).chain((0..24u8).map(|v| {
                    let k = MusicalKey::from_value(v).expect("in range");
                    (v.to_string(), format!("{k} ({})", k.open_key()))
                })),
            );
        }
        Kind::Tempo => {
            let mut follow = smart::is_master(&row.value);
            if !follow {
                text(ui, &mut row.value, "");
            }
            if crate::widgets::check(ui, &mut follow, MASTER_DECK).changed() {
                row.value = if follow {
                    smart::MASTER.to_owned()
                } else {
                    String::new()
                };
            }
        }
        Kind::Date if row.choice().relative => {
            ui.add(egui::TextEdit::singleline(&mut row.value).desired_width(Width::NUMBER));
            select(("smart-unit", i), UNITS[row.unit].0)
                .width(80.0)
                .options(
                    ui,
                    &mut row.unit,
                    UNITS.iter().enumerate().map(|(n, (name, _))| (n, *name)),
                );
        }
        Kind::Choice if row.attribute == Attribute::Collection => {
            let shown = collection_choices(&row.value, collections);
            let label = shown
                .iter()
                .find(|(name, _)| *name == row.value)
                .map_or_else(String::new, |(_, label)| label.clone());
            select(("smart-collection", i), label)
                .width(160.0)
                .options(ui, &mut row.value, shown);
        }
        Kind::Choice => {
            select(("smart-color", i), row.value.clone()).options(
                ui,
                &mut row.value,
                fades_library::smart::COLOR_NAMES
                    .iter()
                    .map(|name| ((*name).to_owned(), *name)),
            );
        }
        Kind::Text if row.choice().blank => {}
        Kind::Date => text(ui, &mut row.value, "YYYY/MM/DD"),
        Kind::Duration => text(ui, &mut row.value, "mm:ss"),
        _ => text(ui, &mut row.value, ""),
    }
}

/// The collections to choose from, each as (name, label). A collection the
/// rule names that no longer exists is listed last, marked, so it shows
/// and can be changed.
fn collection_choices(wanted: &str, collections: &[String]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = collections
        .iter()
        .map(|name| (name.clone(), name.clone()))
        .collect();
    let known = collections
        .iter()
        .any(|n| n.eq_ignore_ascii_case(wanted.trim()));
    if !known && !wanted.trim().is_empty() {
        all.push((wanted.to_owned(), format!("{wanted} ({})", tr("missing"))));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_empty_takes_no_value_and_reopens_as_itself() {
        let blank = |label: &str| {
            smart::choices(Kind::Text)
                .iter()
                .position(|c| c.label == label)
                .unwrap()
        };
        let row = Row {
            choice: blank("is empty"),
            value: "left over".into(),
            ..Row::new(Attribute::Genre)
        };
        let term = row.term().unwrap();
        assert_eq!((term.op, term.value.as_str()), (Op::Eq, ""));
        assert_eq!(Row::from_term(&term).choice, blank("is empty"));
        let not = Row {
            choice: blank("is not empty"),
            ..Row::new(Attribute::Genre)
        };
        assert_eq!(
            Row::from_term(&not.term().unwrap()).choice,
            blank("is not empty")
        );
        let equal = Term {
            attribute: Attribute::Genre,
            op: Op::Eq,
            value: "House".into(),
        };
        assert_eq!(Row::from_term(&equal).choice().label, "is equal to");
    }

    #[test]
    fn rows_make_the_query_syntax() {
        let mut e = SmartlistEditor::create(None, "Peak".into());
        e.rows = vec![
            Row {
                value: "Techno".into(),
                ..Row::new(Attribute::Genre)
            },
            Row {
                value: "128".into(),
                ..Row::new(Attribute::Bpm)
            },
            Row {
                choice: 0,
                value: "14".into(),
                ..Row::new(Attribute::ImportDate)
            },
            Row {
                choice: 4,
                value: "2025/3/8".into(),
                ..Row::new(Attribute::LastPlayedDate)
            },
        ];
        assert_eq!(
            e.query().unwrap(),
            r#"$GENRE % "Techno" & $BPM ~ 128 & $IMPORTDATE >= DAYS_AGO(14) & $LASTPLAYEDDATE < 2025-03-08"#
        );
        e.all = false;
        assert!(e.query().unwrap().contains(" | "));
    }

    #[test]
    fn invalid_values_give_clear_messages() {
        let mut e = SmartlistEditor::create(None, "x".into());
        e.rows = vec![Row::new(Attribute::Title)];
        assert!(e.query().unwrap_err().starts_with("Please enter a value!"));
        e.rows = vec![Row {
            value: "fast".into(),
            ..Row::new(Attribute::Bpm)
        }];
        assert_eq!(e.query().unwrap_err(), "Please enter a valid number!");
        e.rows = vec![Row {
            choice: 2,
            value: "8 March".into(),
            ..Row::new(Attribute::ImportDate)
        }];
        assert_eq!(e.query().unwrap_err(), INVALID_DATE);
    }

    #[test]
    fn master_deck_rows_round_trip() {
        let text = "$BPM ~ MASTER & $KEY ~ MASTER";
        let e = SmartlistEditor::edit(3, "Follow".into(), text);
        assert_eq!(e.rows.len(), 2);
        assert!(e.rows.iter().all(|r| r.value == smart::MASTER));
        assert_eq!(e.rows[1].choice().label, "is matching");
        assert_eq!(e.query().unwrap(), text);
        let mut typed = SmartlistEditor::create(None, "x".into());
        typed.rows = vec![Row {
            value: " master ".into(),
            ..Row::new(Attribute::Bpm)
        }];
        assert_eq!(typed.query().unwrap(), "$BPM ~ MASTER");
    }

    #[test]
    fn stored_queries_come_back_as_rows() {
        let text = r#"$COMMENT <> "" & $KEY ~ 1m & $IMPORTDATE < WEEKS_AGO(2)"#;
        let e = SmartlistEditor::edit(3, "Mine".into(), text);
        assert_eq!(e.rows.len(), 3);
        assert_eq!(e.rows[1].value, "21", "key as its value");
        assert_eq!((e.rows[2].unit, e.rows[2].value.as_str()), (1, "2"));
        assert!(e.rows[2].choice().relative);
        assert_eq!(e.query().unwrap(), text);
        let mixed = SmartlistEditor::edit(3, "Mixed".into(), "$BPM > 1 & $BPM < 2 | $BPM > 3");
        assert_eq!(
            mixed.query().unwrap(),
            "$BPM > 1 & $BPM < 2 | $BPM > 3",
            "kept as text"
        );
    }

    #[test]
    fn collection_rules_round_trip_and_list_the_collections() {
        let text = r#"$COLLECTION <> "Gig night""#;
        let e = SmartlistEditor::edit(3, "Mine".into(), text);
        assert_eq!(e.rows.len(), 1);
        assert_eq!(e.rows[0].attribute, Attribute::Collection);
        assert_eq!(e.rows[0].choice().label, "is not");
        assert_eq!(e.rows[0].value, "Gig night");
        assert_eq!(e.query().unwrap(), text);

        let mut new = SmartlistEditor::create(None, "x".into());
        new.rows = vec![Row::new(Attribute::Collection)];
        assert_eq!(new.query().unwrap_err(), "Please choose a collection!");
        new.rows[0].value = "Home".into();
        assert_eq!(new.query().unwrap(), r#"$COLLECTION == "Home""#);

        let names = vec!["Home".to_owned(), "Gig night".to_owned()];
        let labels = |wanted: &str| -> Vec<String> {
            collection_choices(wanted, &names)
                .into_iter()
                .map(|(_, l)| l)
                .collect()
        };
        assert_eq!(labels("Gig night"), ["Home", "Gig night"]);
        assert_eq!(labels("Old"), ["Home", "Gig night", "Old (missing)"]);
        assert!(OFFERED.contains(&Attribute::Collection));
    }
}

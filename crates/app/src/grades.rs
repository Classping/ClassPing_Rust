//! The Grades screen's glue: copy `domain::grade_view` into Slint's types,
//! and turn a chip tap or a bin tap into a write. Also the grade sheet's
//! state (`Editor`), whose rules are in `classping_domain::grade_form`.
//!
//! Nothing is decided here. Which class is shown, what the advice says and
//! how every number is rounded all live in the domain crate.

use chrono::NaiveDate;
use classping_domain::gpa::{goal_of, resolve_scale};
use classping_domain::grade_form::{
    self as form, GradeDraft, KINDS, added_note, budget, fill_label, starting_class, used_by_others,
};
use classping_domain::grade_view::{self as view, with_goal};
use classping_domain::{ClassItem, GradeItem, GradeKind, Profile, TaskItem, follow_up};
use slint::StyledText;

use crate::{
    GoalChipRow, GradeClassLine, GradeEditorData, GradeKindChip, GradeRowView, GradesData, PastClassRow,
    PastTermView, model,
};

/// The grade sheet while it's open.
#[derive(Debug, Clone)]
pub struct Editor {
    pub draft: GradeDraft,
    /// The grade being edited; `None` on "New Grade".
    pub editing: Option<String>,
    /// How many "Save & add another" saves since the sheet opened.
    pub added: usize,
    /// The finished task this result answers (the "How did it go?" card).
    pub task: Option<String>,
}

impl Editor {
    pub fn new_grade(
        classes: &[ClassItem],
        grades: &[GradeItem],
        wanted: Option<&str>,
        today: NaiveDate,
    ) -> Self {
        let offered = offered(classes);
        Self {
            draft: GradeDraft::blank(&starting_class(&offered, wanted, grades), today),
            editing: None,
            added: 0,
            task: None,
        }
    }

    /// The form the check-in card opens, filled from the finished task.
    pub fn for_task(classes: &[ClassItem], grades: &[GradeItem], task: &TaskItem, today: NaiveDate) -> Self {
        let mut e = Self::new_grade(classes, grades, Some(&task.class_id), today);
        e.draft.title = task.title.clone();
        e.draft.kind = follow_up::grade_kind(task.kind);
        e.task = Some(task.id.clone());
        e
    }

    pub fn edit(g: &GradeItem) -> Self {
        Self {
            draft: GradeDraft::from_grade(g),
            editing: Some(g.id.clone()),
            added: 0,
            task: g.task_id.clone(),
        }
    }

    pub fn set_text(&mut self, field: &str, value: &str) {
        let d = &mut self.draft;
        match field {
            "title" => d.title = value.into(),
            "score" => d.score = value.into(),
            "max" => d.max = value.into(),
            "weight" => d.weight = value.into(),
            "date" => d.date = value.into(),
            _ => {}
        }
    }

    /// A kind chip. Only "New Grade" names an untitled grade after it.
    pub fn tap_kind(&mut self, id: &str) {
        if let Some(k) = GradeKind::ALL.into_iter().find(|k| k.as_str() == id) {
            self.draft.tap_kind(k, self.editing.is_none());
        }
    }

    /// "Use remaining 30%".
    pub fn fill_weight(&mut self, grades: &[GradeItem]) {
        let used = used_by_others(grades, &self.draft.class_id, self.editing.as_deref());
        if let Some(left) = budget(used, self.draft.weight_n(), "").fill {
            self.draft.weight = view::js_string(left);
        }
    }
}

/// The classes a grade can be logged against: every class not deleted,
/// archived ones too, so a late mark for a past term still has a home.
pub fn offered(classes: &[ClassItem]) -> Vec<ClassItem> {
    classes
        .iter()
        .filter(|c| c.deleted_at.is_none())
        .cloned()
        .collect()
}

pub fn editor_data(e: &Editor, classes: &[ClassItem], grades: &[GradeItem]) -> GradeEditorData {
    let offered = offered(classes);
    let d = &e.draft;
    let chosen = offered.iter().find(|c| c.id == d.class_id);
    let used = used_by_others(grades, &d.class_id, e.editing.as_deref());
    let meter = chosen.map(|c| budget(used, d.weight_n(), &c.name));
    let score_fraction = if d.score_n().is_finite() && d.max_n().is_finite() && d.max_n() > 0.0 {
        (d.score_n() / d.max_n()).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let short = |c: &ClassItem| {
        if c.short.trim().is_empty() {
            c.name.clone()
        } else {
            c.short.clone()
        }
    };
    GradeEditorData {
        heading: if e.editing.is_some() {
            "Edit Grade"
        } else {
            "New Grade"
        }
        .into(),
        editing: e.editing.is_some(),
        has_classes: !offered.is_empty(),
        classes: model(
            offered
                .iter()
                .map(|c| GradeKindChip {
                    id: c.id.clone().into(),
                    label: short(c).into(),
                    color: c.color as i32,
                    on: c.id == d.class_id,
                })
                .collect(),
        ),
        kinds: model(
            KINDS
                .iter()
                .map(|k| GradeKindChip {
                    id: k.as_str().into(),
                    label: k.label().into(),
                    color: 0,
                    on: d.kind == Some(*k),
                })
                .collect(),
        ),
        title: d.title.clone().into(),
        score: d.score.clone().into(),
        max: d.max.clone().into(),
        score_fraction,
        weight: d.weight.clone().into(),
        date: d.date.clone().into(),
        extra_credit: d.extra_credit().unwrap_or_default().into(),
        has_budget: meter.is_some(),
        budget_used: meter.as_ref().map_or(0.0, |m| m.used_bar as f32),
        budget_pending: meter.as_ref().map_or(0.0, |m| m.pending_bar as f32),
        budget_over: meter.as_ref().is_some_and(|m| m.over),
        budget_text: meter
            .as_ref()
            .map(|m| {
                StyledText::from_markdown(&m.text).unwrap_or_else(|_| StyledText::from_plain_text(&m.text))
            })
            .unwrap_or_default(),
        fill_label: meter
            .as_ref()
            .and_then(|m| m.fill)
            .map(fill_label)
            .unwrap_or_default()
            .into(),
        added_note: added_note(e.added, chosen.map(short).as_deref()).into(),
        can_save: d.can_save(&offered),
    }
}

/// What a save writes, or `None` while the form isn't valid.
pub fn built(e: &Editor, classes: &[ClassItem], grades: &[GradeItem], new_id: &str) -> Option<GradeItem> {
    let existing = e
        .editing
        .as_ref()
        .and_then(|id| grades.iter().find(|g| &g.id == id));
    let mut grade = e.draft.build(&offered(classes), new_id, existing)?;
    grade.task_id = e.task.clone();
    Some(grade)
}

/// After "Save & add another": the same class, kind and date, a fresh item.
/// `left_before` is what the class had free before the save.
pub fn ready_for_another(e: &mut Editor, left_before: f64) {
    e.draft.next_after_save(left_before);
    e.added += 1;
    // The task's result is in; the next one is its own.
    e.task = None;
}

pub use form::left_in;

/// Ask where to save this term's grades as a spreadsheet (web
/// `downloadGradeReport`, iOS's Term report card). `Ok(None)`: cancelled.
pub fn save_report(
    classes: &[ClassItem],
    grades: &[GradeItem],
    profile: &classping_domain::Profile,
    today: chrono::NaiveDate,
) -> Result<Option<std::path::PathBuf>, String> {
    use classping_domain::grade_report::{build_grade_report, file_bytes};
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export your grade report")
        .set_file_name("classping-grades.csv")
        .add_filter("Spreadsheet", &["csv"])
        .save_file()
    else {
        return Ok(None);
    };
    let csv = build_grade_report(
        &active(classes),
        &live(grades),
        &classping_domain::gpa::resolve_scale(profile),
        &classping_domain::profile_form::term_name(profile),
        today,
    );
    std::fs::write(&path, file_bytes(&csv)).map_err(|e| format!("Could not save the report: {e}"))?;
    Ok(Some(path))
}

/// This term's classes: not archived, not deleted (the web's `activeClasses`).
pub fn active(classes: &[ClassItem]) -> Vec<ClassItem> {
    classes
        .iter()
        .filter(|c| !c.archived && c.deleted_at.is_none())
        .cloned()
        .collect()
}

/// Grades that aren't in Recently Deleted.
pub fn live(grades: &[GradeItem]) -> Vec<GradeItem> {
    grades
        .iter()
        .filter(|g| g.deleted_at.is_none())
        .cloned()
        .collect()
}

/// The class the panel shows, given what was last picked.
pub fn selected_class(
    classes: &[ClassItem],
    grades: &[GradeItem],
    picked: Option<&str>,
) -> Option<ClassItem> {
    view::selected(&active(classes), classes, &live(grades), picked).cloned()
}

/// The class as it should be saved after its goal chip at `chip_min` is
/// tapped: the same chip again clears the goal.
pub fn after_goal_tap(c: &ClassItem, chip_min: f64) -> ClassItem {
    with_goal(c, view::toggled_goal(goal_of(c), chip_min))
}

/// The Undo bar's text for a deleted grade (the web's `deleteGrade`).
pub fn deleted_label(g: Option<&GradeItem>) -> String {
    let title = g.map(|g| g.title.trim()).filter(|t| !t.is_empty());
    format!("{} deleted", title.unwrap_or("Grade"))
}

pub fn data(
    classes: &[ClassItem],
    grades: &[GradeItem],
    profile: &Profile,
    picked: Option<&str>,
) -> GradesData {
    let scale = resolve_scale(profile);
    let active = active(classes);
    let grades = live(grades);
    let term = profile
        .extra
        .get("termName")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let hero = view::hero(&active, &grades, &scale, term);
    let chosen = view::selected(&active, classes, &grades, picked);
    let chosen_id = chosen.map(|c| c.id.as_str());
    let panel = chosen.map(|c| view::panel(c, &grades, &scale));
    let lines = view::by_class(&active, &grades, &scale, chosen_id)
        .into_iter()
        .map(|l| GradeClassLine {
            id: l.id.into(),
            name: l.name.into(),
            initials: l.initials.into(),
            color: l.color as i32,
            count: l.count.into(),
            average: l.average.into(),
            letter: l.letter.into(),
            bar: l.bar as f32,
            selected: l.selected,
        })
        .collect();
    let past = view::past_terms(classes, &grades, &scale)
        .into_iter()
        .map(|t| PastTermView {
            term: t.term.into(),
            gpa: t.gpa.into(),
            classes: model(
                t.classes
                    .into_iter()
                    .map(|c| PastClassRow {
                        selected: chosen_id == Some(c.id.as_str()),
                        id: c.id.into(),
                        name: c.name.into(),
                        initials: c.initials.into(),
                        color: c.color as i32,
                        detail: c.detail.into(),
                        letter: c.letter.into(),
                    })
                    .collect(),
            ),
        })
        .collect();
    let mut out = GradesData {
        gpa: hero.gpa.into(),
        caption: hero.caption.into(),
        projected: hero.projected.unwrap_or_default().into(),
        term: hero.term.to_uppercase().into(),
        lines: model(lines),
        past: model(past),
        has_panel: panel.is_some(),
        ..GradesData::default()
    };
    if let Some(p) = panel {
        out.panel_name = p.name.into();
        out.panel_initials = p.initials.into();
        out.panel_color = p.color as i32;
        out.panel_sub = p.sub.into();
        out.panel_average = p.average.into();
        out.panel_bar = p.bar as f32;
        out.panel_note = p.note.into();
        out.panel_letter = p.letter.into();
        out.panel_points = p.points.into();
        out.chips = model(
            p.chips
                .into_iter()
                .map(|c| GoalChipRow {
                    letter: c.letter.into(),
                    min: c.min as f32,
                    on: c.on,
                })
                .collect(),
        );
        out.advice =
            StyledText::from_markdown(&p.advice).unwrap_or_else(|_| StyledText::from_plain_text(&p.advice));
        out.rows = model(
            p.lines
                .into_iter()
                .map(|g| GradeRowView {
                    id: g.id.into(),
                    title: g.title.into(),
                    kind: g.kind.into(),
                    detail: g.detail.into(),
                    score: g.score.into(),
                    percent: g.percent.into(),
                })
                .collect(),
        );
    }
    out
}

/// The chip's minimum comes back from Slint as an `f32`; find the band it
/// was so the stored goal is the scale's exact `f64` (93, not 92.99…).
pub fn chip_min(profile: &Profile, picked: f32) -> f64 {
    resolve_scale(profile)
        .into_iter()
        .map(|b| b.min)
        .min_by(|a, b| {
            let da = (*a as f32 - picked).abs();
            let db = (*b as f32 - picked).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or_else(|| f64::from(picked))
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::gpa::default_scale;

    fn klass(id: &str) -> ClassItem {
        ClassItem::new(id, id)
    }

    #[test]
    fn tapping_a_goal_sets_it_and_tapping_again_clears_it() {
        let c = klass("c");
        let set = after_goal_tap(&c, 93.0);
        assert_eq!(goal_of(&set), Some(93.0));
        assert_eq!(goal_of(&after_goal_tap(&set, 93.0)), None);
        assert_eq!(goal_of(&after_goal_tap(&set, 83.0)), Some(83.0));
    }

    #[test]
    fn a_chip_minimum_maps_back_to_the_exact_band() {
        let p = Profile::default();
        for band in default_scale() {
            assert_eq!(chip_min(&p, band.min as f32), band.min);
        }
    }

    #[test]
    fn deleted_and_archived_things_stay_off_the_screen() {
        let mut gone = klass("gone");
        gone.deleted_at = Some(1);
        let mut old = klass("old");
        old.archived = true;
        let classes = [klass("now"), gone, old];
        assert_eq!(active(&classes).len(), 1);
        let mut binned = GradeItem::new("g", "now", "Quiz");
        binned.deleted_at = Some(1);
        assert!(live(&[binned.clone()]).is_empty());
        assert_eq!(deleted_label(Some(&binned)), "Quiz deleted");
        assert_eq!(deleted_label(None), "Grade deleted");
        let mut blank = binned;
        blank.title = "  ".into();
        assert_eq!(deleted_label(Some(&blank)), "Grade deleted");
    }

    #[test]
    fn the_panel_falls_back_to_the_first_graded_class() {
        let g = GradeItem {
            score: 80.0,
            max: 100.0,
            weight: 50.0,
            ..GradeItem::new("g", "b", "Quiz")
        };
        let classes = [klass("a"), klass("b")];
        let id = |p: Option<&str>| selected_class(&classes, std::slice::from_ref(&g), p).map(|c| c.id);
        assert_eq!(id(None).as_deref(), Some("b"));
        assert_eq!(id(Some("a")).as_deref(), Some("a"));
        assert_eq!(id(Some("missing")).as_deref(), Some("b"));
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 19).unwrap()
    }

    #[test]
    fn a_new_grade_names_itself_after_its_kind_but_an_edit_never_renames() {
        let classes = [klass("bio")];
        let mut add = Editor::new_grade(&classes, &[], Some("bio"), day());
        assert_eq!(add.draft.class_id, "bio");
        add.tap_kind("exam");
        assert_eq!(add.draft.title, "Exam");
        let g = GradeItem::new("g", "bio", "");
        let mut edit = Editor::edit(&g);
        edit.tap_kind("quiz");
        assert_eq!(
            (edit.draft.title.as_str(), edit.draft.kind),
            ("", Some(GradeKind::Quiz))
        );
        edit.tap_kind("not-a-kind");
        assert_eq!(edit.draft.kind, Some(GradeKind::Quiz));
    }

    #[test]
    fn the_editor_meter_clamps_the_score_fraction() {
        let classes = [klass("bio")];
        let mut editor = Editor::new_grade(&classes, &[], Some("bio"), day());
        editor.draft.score = "84".into();
        editor.draft.max = "100".into();
        assert_eq!(editor_data(&editor, &classes, &[]).score_fraction, 0.84);
        editor.draft.score = "120".into();
        assert_eq!(editor_data(&editor, &classes, &[]).score_fraction, 1.0);
        editor.draft.max = "0".into();
        assert_eq!(editor_data(&editor, &classes, &[]).score_fraction, 0.0);
    }

    #[test]
    fn use_remaining_fills_what_the_other_grades_leave() {
        let other = GradeItem {
            weight: 70.0,
            ..GradeItem::new("o", "bio", "Exam")
        };
        let mine = GradeItem {
            weight: 10.0,
            ..GradeItem::new("m", "bio", "Quiz")
        };
        let grades = [other, mine.clone()];
        let mut e = Editor::edit(&mine);
        e.fill_weight(&grades);
        assert_eq!(e.draft.weight, "30", "its own 10% doesn't count against it");
        let mut add = Editor::new_grade(&[klass("bio")], &grades, Some("bio"), day());
        add.fill_weight(&grades);
        assert_eq!(add.draft.weight, "20", "80% is used, so 20% is left");
        ready_for_another(&mut add, 20.0);
        assert_eq!((add.added, add.draft.weight.as_str()), (1, "20"));
    }

    #[test]
    fn archived_classes_can_still_take_a_grade() {
        let mut old = klass("old");
        old.archived = true;
        let mut gone = klass("gone");
        gone.deleted_at = Some(1);
        let ids: Vec<_> = offered(&[klass("now"), old, gone])
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, ["now", "old"]);
    }
}

//! The Grades screen's glue: copy `domain::grade_view` into Slint's types,
//! and turn a chip tap or a bin tap into a write.
//!
//! Nothing is decided here. Which class is shown, what the advice says and
//! how every number is rounded all live in `classping_domain::grade_view`.

use classping_domain::gpa::{goal_of, resolve_scale};
use classping_domain::grade_view::{self as view, with_goal};
use classping_domain::{ClassItem, GradeItem, Profile};
use slint::StyledText;

use crate::{GoalChipRow, GradeClassLine, GradeRowView, GradesData, PastClassRow, PastTermView, model};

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
}

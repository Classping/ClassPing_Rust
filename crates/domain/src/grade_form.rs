//! The Add/Edit grade form and the custom scale editor, as plain data.
//!
//! Web contract: `app/(app)/grades/new/page.tsx` (AddGradeScreen),
//! `app/(app)/grades/[id]/edit/page.tsx` (EditForm), `components/GradeFields.tsx`
//! (GradeKindPicker, WeightBudget) and `components/GradeScaleEditor.tsx`.
//! Fields stay text while typed, exactly as the web keeps them in strings,
//! so a half-typed "8" is never read as 8 and `Number("")` stays 0.

use chrono::NaiveDate;
use serde_json::Value;

use crate::deadline::parse_date;
use crate::gpa::{
    BandDraft, MAX_GRADE_POINTS, MAX_LETTER_LENGTH, MAX_SCALE_BANDS, ScaleBand, ScaleId, extra_credit_hint,
    js_number, letter_for, normalize_scale, remaining_weight, scale_issues, used_weight,
};
use crate::grade_view::js_string;
use crate::model::Profile;
use crate::model::{ClassItem, GradeItem, GradeKind};
use crate::notes::{js_trim, truncate_js};

/// A new grade's weight before anyone changes it (`DEFAULT_WEIGHT`).
pub const DEFAULT_WEIGHT: f64 = 20.0;

/// The kinds in the order the picker shows them (`GRADE_KINDS`).
pub const KINDS: [GradeKind; 4] = [
    GradeKind::Assignment,
    GradeKind::Quiz,
    GradeKind::Exam,
    GradeKind::Project,
];

/// The form as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct GradeDraft {
    pub class_id: String,
    pub title: String,
    pub kind: Option<GradeKind>,
    pub score: String,
    pub max: String,
    pub weight: String,
    pub date: String,
}

impl GradeDraft {
    /// A fresh "New Grade": an assignment out of 100 at 20%, dated today.
    pub fn blank(class_id: &str, today: NaiveDate) -> Self {
        Self {
            class_id: class_id.into(),
            title: String::new(),
            kind: Some(GradeKind::Assignment),
            score: String::new(),
            max: "100".into(),
            weight: js_string(DEFAULT_WEIGHT),
            date: today.format("%Y-%m-%d").to_string(),
        }
    }

    /// "Edit Grade", prefilled with `String(n)` of each number.
    pub fn from_grade(g: &GradeItem) -> Self {
        Self {
            class_id: g.class_id.clone(),
            title: g.title.clone(),
            kind: g.kind,
            score: js_string(g.score),
            max: js_string(g.max),
            weight: js_string(g.weight),
            date: g.date.clone(),
        }
    }

    /// A tap on a kind chip: the active one again clears it. On the add form
    /// (`fill_title`) the kind's label fills an empty title, or replaces a
    /// title that is still just another kind's label (`pickKind`).
    pub fn tap_kind(&mut self, kind: GradeKind, fill_title: bool) {
        let next = (self.kind != Some(kind)).then_some(kind);
        self.kind = next;
        let title = js_trim(&self.title);
        let was_label = KINDS.iter().any(|k| k.label() == title);
        if fill_title
            && let Some(k) = next
            && (title.is_empty() || was_label)
        {
            self.title = k.label().into();
        }
    }

    pub fn score_n(&self) -> f64 {
        js_number(&self.score)
    }

    pub fn max_n(&self) -> f64 {
        js_number(&self.max)
    }

    pub fn weight_n(&self) -> f64 {
        js_number(&self.weight)
    }

    /// The warning under the numbers for a score above full marks.
    pub fn extra_credit(&self) -> Option<String> {
        extra_credit_hint(self.score_n(), self.max_n())
    }

    /// Whether Save is allowed (`canSave`). `classes` are the ones the form
    /// offers, so a class deleted meanwhile can't receive the grade. Above
    /// full marks is allowed on purpose: extra credit is real. The web's date
    /// field can only hold a real date; typed text here has to be checked.
    pub fn can_save(&self, classes: &[ClassItem]) -> bool {
        let (score, max, weight) = (self.score_n(), self.max_n(), self.weight_n());
        classes.iter().any(|c| c.id == self.class_id)
            && !js_trim(&self.title).is_empty()
            && score.is_finite()
            && score >= 0.0
            && max.is_finite()
            && max > 0.0
            && weight.is_finite()
            && weight > 0.0
            && weight <= 100.0
            && parse_date(js_trim(&self.date)).is_some()
    }

    /// The grade to save, or `None` while the form can't be saved. Editing
    /// keeps the grade's id and anything else it carries.
    pub fn build(&self, classes: &[ClassItem], id: &str, existing: Option<&GradeItem>) -> Option<GradeItem> {
        if !self.can_save(classes) {
            return None;
        }
        let base = existing
            .cloned()
            .unwrap_or_else(|| GradeItem::new(id, &self.class_id, ""));
        Some(GradeItem {
            class_id: self.class_id.clone(),
            title: js_trim(&self.title).into(),
            score: self.score_n(),
            max: self.max_n(),
            weight: self.weight_n(),
            date: js_trim(&self.date).into(),
            kind: self.kind,
            ..base
        })
    }

    /// "Save & add another": keep the class, kind and date, clear the item,
    /// and suggest the weight that's left so a run of grades doesn't walk
    /// past 100%. `left` is what was free before this grade was saved.
    pub fn next_after_save(&mut self, left: f64) {
        let left_after = (left - self.weight_n()).max(0.0);
        self.title.clear();
        self.score.clear();
        self.max = "100".into();
        let w = if left_after > 0.0 {
            DEFAULT_WEIGHT.min(left_after)
        } else {
            DEFAULT_WEIGHT
        };
        self.weight = js_string(w);
    }
}

/// The class a new grade starts on: the one asked for if it's offered, else
/// the class of the newest grade, else none.
pub fn starting_class(classes: &[ClassItem], wanted: Option<&str>, grades: &[GradeItem]) -> String {
    let offered = |id: &str| classes.iter().any(|c| c.id == id);
    wanted
        .filter(|id| offered(id))
        .map(str::to_owned)
        .or_else(|| {
            grades
                .iter()
                .filter(|g| g.deleted_at.is_none())
                .max_by(|a, b| a.date.cmp(&b.date))
                .map(|g| g.class_id.clone())
                .filter(|id| offered(id))
        })
        .unwrap_or_default()
}

/// The weight already given to other grades of `class_id`. Editing leaves
/// the grade being edited out, or the budget would read as full already.
pub fn used_by_others(grades: &[GradeItem], class_id: &str, editing: Option<&str>) -> f64 {
    used_weight(
        grades
            .iter()
            .filter(|g| g.deleted_at.is_none() && g.class_id == class_id && Some(g.id.as_str()) != editing),
    )
}

/// What is still free in a class (for "Save & add another").
pub fn left_in(grades: &[GradeItem], class_id: &str) -> f64 {
    remaining_weight(
        grades
            .iter()
            .filter(|g| g.deleted_at.is_none() && g.class_id == class_id),
    )
}

/// The weight meter under the numbers (`WeightBudget`).
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    /// Width of the logged part, 0..=100.
    pub used_bar: f64,
    /// Width of this grade's part, 0..=100.
    pub pending_bar: f64,
    pub over: bool,
    /// Markdown: the total is bold when over.
    pub text: String,
    /// "Use remaining 30%" fills the field with this, when offered.
    pub fill: Option<f64>,
}

/// `Math.round(n * 10) / 10` as `String`: weights rarely need more.
fn round1(n: f64) -> String {
    js_string(((n * 10.0) + 0.5).floor() / 10.0)
}

pub fn budget(used: f64, entered: f64, class_name: &str) -> Budget {
    let pending = if entered.is_finite() && entered > 0.0 {
        entered
    } else {
        0.0
    };
    let left = (100.0 - used).max(0.0);
    let total = used + pending;
    let over = total > 100.0;
    let text = if over {
        format!(
            "This puts {class_name} at **{}%** of its weight. A class only has 100% to give, the average still works (it's scaled to fit), but \u{201c}what do I still need?\u{201d} can't be answered past 100%.",
            round1(total)
        )
    } else if used == 0.0 {
        format!(
            "First grade for {class_name}, this takes {}% of the class, leaving {}%.",
            round1(pending),
            round1(100.0 - pending)
        )
    } else if pending > 0.0 {
        format!(
            "{}% of {class_name} is already logged. This takes {}% more, leaving {}%.",
            round1(used),
            round1(pending),
            round1(100.0 - total)
        )
    } else {
        format!(
            "{}% of {class_name} is already logged. {}% left to allocate.",
            round1(used),
            round1(left)
        )
    };
    Budget {
        used_bar: used.min(100.0),
        pending_bar: pending.min(left),
        over,
        text,
        fill: (left > 0.0 && pending != left).then_some(left),
    }
}

/// "Use remaining 30%".
pub fn fill_label(left: f64) -> String {
    format!("Use remaining {}%", round1(left))
}

/// "2 grades added, still on BIO." after Save & add another.
pub fn added_note(count: usize, short: Option<&str>) -> String {
    if count == 0 {
        return String::new();
    }
    let s = if count == 1 { "" } else { "s" };
    match short {
        Some(short) => format!("{count} grade{s} added, still on {short}."),
        None => format!("{count} grade{s} added."),
    }
}

/* ── the custom scale editor ─────────────────────────────────────────── */

/// The marks the preview checks a scale against (`PREVIEW_MARKS`).
pub const PREVIEW_MARKS: [f64; 5] = [95.0, 85.0, 72.0, 64.0, 45.0];

/// Which column of a band row is being typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandField {
    Letter,
    Min,
    Points,
}

/// The rows being edited. Every edit is committed straight away, as the web
/// commits whatever is valid on each keystroke (no Save button).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScaleEditor {
    pub rows: Vec<BandDraft>,
}

impl ScaleEditor {
    /// Start from what's saved, or from the standard scale when nothing is.
    pub fn open(saved: Option<&Value>, fallback: &[ScaleBand]) -> Self {
        match saved.and_then(normalize_scale) {
            Some(bands) => Self::from_bands(&bands),
            None => Self::from_bands(fallback),
        }
    }

    pub fn from_bands(bands: &[ScaleBand]) -> Self {
        Self {
            rows: bands
                .iter()
                .map(|b| BandDraft::new(&b.letter, &js_string(b.min), &js_string(b.points)))
                .collect(),
        }
    }

    pub fn set(&mut self, index: usize, field: BandField, raw: &str) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        match field {
            BandField::Letter => row.letter = truncate_js(raw, MAX_LETTER_LENGTH).into(),
            BandField::Min => row.min = raw.into(),
            BandField::Points => row.points = raw.into(),
        }
    }

    pub fn can_add(&self) -> bool {
        self.rows.len() < MAX_SCALE_BANDS
    }

    pub fn add_row(&mut self) {
        if self.can_add() {
            self.rows.push(BandDraft::default());
        }
    }

    pub fn remove_row(&mut self, index: usize) {
        if index < self.rows.len() {
            self.rows.remove(index);
        }
    }

    fn as_json(&self) -> Value {
        Value::Array(self.rows.iter().map(BandDraft::to_json).collect())
    }

    /// The scale the rows make, or `None` while no row is usable.
    pub fn resolved(&self) -> Option<Vec<ScaleBand>> {
        normalize_scale(&self.as_json())
    }

    /// What to store as the profile's `customScale`: the usable bands, or
    /// an empty list (`normalizeScale(...) ?? []`).
    pub fn to_saved(&self) -> Value {
        Value::Array(
            self.resolved()
                .unwrap_or_default()
                .iter()
                .map(|b| serde_json::json!({ "min": whole(b.min), "letter": b.letter, "points": whole(b.points) }))
                .collect(),
        )
    }

    pub fn issues(&self) -> Vec<String> {
        scale_issues(&self.rows)
    }

    /// "95% = A", or `None` while nothing usable is typed.
    pub fn preview(&self) -> Option<Vec<String>> {
        self.resolved().map(|scale| {
            PREVIEW_MARKS
                .iter()
                .map(|m| format!("{}% = {}", js_string(*m), letter_for(*m, &scale)))
                .collect()
        })
    }
}

/// The profile with another scale chosen (`setProfile({ gradeScale })`).
/// A custom scale's bands are kept, so switching away and back loses nothing.
pub fn with_scale(p: &Profile, id: ScaleId) -> Profile {
    let mut out = p.clone();
    out.extra.insert("gradeScale".into(), Value::from(id.as_str()));
    out
}

/// The profile with the editor's bands saved as its `customScale`.
pub fn with_custom_scale(p: &Profile, editor: &ScaleEditor) -> Profile {
    let mut out = p.clone();
    out.extra.insert("customScale".into(), editor.to_saved());
    out
}

/// The line under the scale switch for the built-in scales; the custom
/// editor has its own help instead.
pub fn scale_note(id: ScaleId) -> &'static str {
    match id {
        ScaleId::Standard => "93+ is an A, 90+ an A\u{2212}. The usual US scale.",
        ScaleId::Simple => "90+ is an A, 80+ a B. No plus or minus bands.",
        ScaleId::Custom => "",
    }
}

/// The footnote under the custom editor.
pub fn points_note() -> String {
    format!(
        "Points are what your GPA is averaged from, {} is the highest allowed, so weighted and out-of-10 systems both fit.",
        js_string(MAX_GRADE_POINTS)
    )
}

/// A number as JSON, whole values as integers, as `JSON.stringify` writes.
fn whole(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpa::{default_scale, simple_scale};
    use serde_json::json;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 19).unwrap()
    }

    fn klass(id: &str) -> ClassItem {
        ClassItem::new(id, id)
    }

    fn filled() -> GradeDraft {
        GradeDraft {
            title: "Midterm".into(),
            score: "41".into(),
            max: "50".into(),
            ..GradeDraft::blank("bio", day())
        }
    }

    #[test]
    fn a_new_grade_starts_like_the_web_form() {
        let d = GradeDraft::blank("bio", day());
        assert_eq!(d.kind, Some(GradeKind::Assignment));
        assert_eq!((d.max.as_str(), d.weight.as_str()), ("100", "20"));
        assert_eq!(d.date, "2026-11-19");
        assert_eq!(d.title, "");
    }

    #[test]
    fn picking_a_kind_names_an_untitled_grade_but_not_a_named_one() {
        let mut d = GradeDraft::blank("bio", day());
        d.tap_kind(GradeKind::Exam, true);
        assert_eq!((d.kind, d.title.as_str()), (Some(GradeKind::Exam), "Exam"));
        d.tap_kind(GradeKind::Quiz, true);
        assert_eq!(d.title, "Quiz", "a title that is only a label follows the kind");
        d.title = "Pop quiz".into();
        d.tap_kind(GradeKind::Project, true);
        assert_eq!(d.title, "Pop quiz");
        d.tap_kind(GradeKind::Project, true);
        assert_eq!(d.kind, None, "the active chip again clears the kind");
        let mut edit = GradeDraft::blank("bio", day());
        edit.tap_kind(GradeKind::Exam, false);
        assert_eq!(edit.title, "", "the edit form never renames");
    }

    #[test]
    fn save_needs_a_class_a_title_and_sane_numbers() {
        let classes = [klass("bio")];
        assert!(filled().can_save(&classes));
        assert!(!filled().can_save(&[klass("chem")]), "class no longer offered");
        let bad = |f: &dyn Fn(&mut GradeDraft)| {
            let mut d = filled();
            f(&mut d);
            !d.can_save(&classes)
        };
        assert!(bad(&|d| d.title = "  ".into()));
        assert!(bad(&|d| d.score = "-1".into()));
        assert!(bad(&|d| d.score = "abc".into()));
        assert!(bad(&|d| d.max = "0".into()));
        assert!(bad(&|d| d.weight = "0".into()));
        assert!(bad(&|d| d.weight = "100.5".into()));
        assert!(bad(&|d| d.date = "2026-02-31".into()));
        let mut extra = filled();
        extra.score = "55".into();
        assert!(extra.can_save(&classes), "extra credit is allowed");
        assert_eq!(
            extra.extra_credit().as_deref(),
            Some("That's above full marks, logged as extra credit (110%).")
        );
        let mut empty_score = filled();
        empty_score.score = String::new();
        assert!(empty_score.can_save(&classes), "Number(\"\") is 0, as on the web");
    }

    #[test]
    fn build_trims_and_keeps_the_id_when_editing() {
        let classes = [klass("bio")];
        let mut d = filled();
        d.title = "  Midterm ".into();
        let g = d.build(&classes, "new-id", None).unwrap();
        assert_eq!((g.id.as_str(), g.title.as_str()), ("new-id", "Midterm"));
        assert_eq!((g.score, g.max, g.weight), (41.0, 50.0, 20.0));
        let mut old = GradeItem::new("g1", "bio", "Old");
        old.deleted_at = None;
        let again = GradeDraft::from_grade(&g)
            .build(&classes, "ignored", Some(&old))
            .unwrap();
        assert_eq!(again.id, "g1");
        let mut invalid = filled();
        invalid.max = "0".into();
        assert!(invalid.build(&classes, "x", None).is_none());
    }

    #[test]
    fn editing_prefills_numbers_as_string_of_n() {
        let g = GradeItem {
            score: 17.5,
            max: 20.0,
            weight: 12.5,
            kind: Some(GradeKind::Quiz),
            date: "2026-09-25".into(),
            ..GradeItem::new("g", "bio", "Quiz 1")
        };
        let d = GradeDraft::from_grade(&g);
        assert_eq!(
            (d.score.as_str(), d.max.as_str(), d.weight.as_str()),
            ("17.5", "20", "12.5")
        );
    }

    #[test]
    fn add_another_suggests_what_is_left() {
        let mut d = filled();
        d.weight = "30".into();
        d.next_after_save(40.0);
        assert_eq!(
            (d.title.as_str(), d.score.as_str(), d.max.as_str()),
            ("", "", "100")
        );
        assert_eq!(d.weight, "10");
        assert_eq!(d.class_id, "bio");
        let mut full = filled();
        full.next_after_save(20.0);
        assert_eq!(full.weight, "20", "a full class falls back to the default");
    }

    #[test]
    fn the_budget_reads_like_the_web() {
        assert_eq!(
            budget(0.0, 20.0, "Bio").text,
            "First grade for Bio, this takes 20% of the class, leaving 80%."
        );
        let mid = budget(50.0, 20.0, "Bio");
        assert_eq!(
            mid.text,
            "50% of Bio is already logged. This takes 20% more, leaving 30%."
        );
        assert_eq!(
            (mid.used_bar, mid.pending_bar, mid.fill),
            (50.0, 20.0, Some(50.0))
        );
        assert_eq!(
            budget(50.0, f64::NAN, "Bio").text,
            "50% of Bio is already logged. 50% left to allocate."
        );
        let over = budget(90.0, 20.0, "Bio");
        assert!(over.over && over.text.starts_with("This puts Bio at **110%**"));
        assert_eq!(over.pending_bar, 10.0);
        assert_eq!(
            budget(70.0, 30.0, "Bio").fill,
            None,
            "already exactly what's left"
        );
        assert_eq!(budget(100.0, 0.0, "Bio").fill, None);
        assert_eq!(fill_label(100.0 / 3.0), "Use remaining 33.3%");
    }

    #[test]
    fn the_starting_class_prefers_the_ask_then_the_newest_grade() {
        let classes = [klass("a"), klass("b")];
        let g = |id: &str, class: &str, date: &str| GradeItem {
            date: date.into(),
            ..GradeItem::new(id, class, "x")
        };
        let grades = [g("1", "a", "2026-09-01"), g("2", "b", "2026-10-01")];
        assert_eq!(starting_class(&classes, Some("a"), &grades), "a");
        assert_eq!(starting_class(&classes, None, &grades), "b");
        assert_eq!(starting_class(&classes, Some("gone"), &grades), "b");
        assert_eq!(starting_class(&classes, None, &[]), "");
        let others = used_by_others(&grades, "b", Some("2"));
        assert_eq!(others, 0.0);
        assert_eq!(added_note(1, Some("BIO")), "1 grade added, still on BIO.");
        assert_eq!(added_note(2, None), "2 grades added.");
        assert_eq!(added_note(0, None), "");
    }

    #[test]
    fn the_scale_editor_starts_from_what_is_saved_or_the_standard() {
        let fresh = ScaleEditor::open(None, &default_scale());
        assert_eq!(fresh.rows.len(), 11);
        assert_eq!(fresh.rows[1], BandDraft::new("A-", "90", "3.7"));
        let saved = json!([{ "letter": "Pass", "min": 50, "points": 1 }]);
        assert_eq!(ScaleEditor::open(Some(&saved), &default_scale()).rows.len(), 1);
        assert_eq!(
            ScaleEditor::open(Some(&json!([])), &default_scale()).rows.len(),
            11
        );
    }

    #[test]
    fn scale_edits_commit_what_is_usable() {
        let mut e = ScaleEditor::from_bands(&simple_scale());
        e.set(0, BandField::Letter, "Distinction");
        assert_eq!(e.rows[0].letter, "Distin", "letters stop at six");
        e.set(1, BandField::Min, "");
        assert_eq!(e.issues(), Vec::<String>::new(), "empty is 0, a valid minimum");
        e.set(1, BandField::Min, "abc");
        assert_eq!(e.issues(), ["Row 2: the minimum must be between 0 and 100."]);
        assert_eq!(
            e.to_saved().as_array().unwrap().len(),
            3,
            "the bad row is left out"
        );
        assert_eq!(
            e.to_saved()[0],
            json!({ "letter": "Distin", "min": 90, "points": 4 })
        );
        e.add_row();
        assert_eq!(e.rows.len(), 5);
        e.remove_row(4);
        e.remove_row(99);
        assert_eq!(e.rows.len(), 4);
        assert_eq!(
            e.preview().unwrap(),
            ["95% = Distin", "85% = C", "72% = C", "64% = D", "45% = F"]
        );
        let empty = ScaleEditor::default();
        assert!(empty.preview().is_none());
        assert_eq!(empty.to_saved(), json!([]));
        let mut full = ScaleEditor {
            rows: vec![BandDraft::default(); MAX_SCALE_BANDS],
        };
        full.add_row();
        assert_eq!(full.rows.len(), MAX_SCALE_BANDS);
    }

    #[test]
    fn choosing_a_scale_keeps_the_custom_bands() {
        let mut e = ScaleEditor::from_bands(&simple_scale());
        e.set(0, BandField::Letter, "Top");
        let p = with_custom_scale(&Profile::default(), &e);
        let p = with_scale(&p, ScaleId::Custom);
        assert_eq!(crate::gpa::resolve_scale(&p)[0].letter, "Top");
        let p = with_scale(&p, ScaleId::Simple);
        assert_eq!(crate::gpa::resolve_scale(&p)[0].letter, "A");
        assert!(p.extra.contains_key("customScale"), "kept for switching back");
        assert_eq!(
            scale_note(ScaleId::Standard),
            "93+ is an A, 90+ an A\u{2212}. The usual US scale."
        );
        assert_eq!(scale_note(ScaleId::Custom), "");
        assert!(points_note().contains("10 is the highest"));
    }
}

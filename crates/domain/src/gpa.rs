//! Grade maths. Web contract: `lib/gpa.ts`; tests ported from `lib/gpa.test.ts`.
//!
//! Per class: the weighted average percentage across graded events.
//! Overall GPA: the credit-weighted mean of the scale points of every class
//! with at least one usable grade. A class with no credits recorded counts
//! once, so a student who never fills the field in gets a plain average.
//!
//! These functions don't drop deleted grades themselves, exactly as the
//! web's don't: callers pass live grades (the web's `liveGrades`), and pass
//! only the classes that should count (the current term's, not archived).
//!
//! `credits`, `goal`, `gradeScale` and `customScale` live in the `extra` maps
//! under their web names; [`credits_for`], [`goal_of`] and [`resolve_scale`]
//! are the typed door onto them.

use serde_json::Value;

use crate::model::{ClassItem, GradeItem, Profile};
use crate::notes::js_trim;

/* ── class average ───────────────────────────────────────────────────── */

/// A grade a percentage can be taken from (`g.max > 0 && g.weight > 0`).
fn usable(g: &GradeItem) -> bool {
    g.max > 0.0 && g.weight > 0.0
}

/// Weighted class average in percent, or `None` with no usable grades.
pub fn class_average<'a>(grades: impl IntoIterator<Item = &'a GradeItem>) -> Option<f64> {
    let (mut total_weight, mut weighted) = (0.0, 0.0);
    let mut any = false;
    for g in grades.into_iter().filter(|g| usable(g)) {
        any = true;
        total_weight += g.weight;
        weighted += (g.score / g.max) * g.weight;
    }
    any.then(|| (weighted / total_weight) * 100.0)
}

/* ── letter scales ───────────────────────────────────────────────────── */

/// One band of a letter-grade scale: a score at or above `min` earns it.
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleBand {
    pub min: f64,
    pub letter: String,
    pub points: f64,
}

fn bands(rows: &[(f64, &str, f64)]) -> Vec<ScaleBand> {
    rows.iter()
        .map(|&(min, letter, points)| ScaleBand {
            min,
            letter: letter.into(),
            points,
        })
        .collect()
}

/// The US 4.0 scale with plus and minus bands: the default, not the only one.
pub fn default_scale() -> Vec<ScaleBand> {
    bands(&[
        (93.0, "A", 4.0),
        (90.0, "A-", 3.7),
        (87.0, "B+", 3.3),
        (83.0, "B", 3.0),
        (80.0, "B-", 2.7),
        (77.0, "C+", 2.3),
        (73.0, "C", 2.0),
        (70.0, "C-", 1.7),
        (67.0, "D+", 1.3),
        (63.0, "D", 1.0),
        (60.0, "D-", 0.7),
    ])
}

/// A stricter scale, common where there are no plus/minus bands.
pub fn simple_scale() -> Vec<ScaleBand> {
    bands(&[
        (90.0, "A", 4.0),
        (80.0, "B", 3.0),
        (70.0, "C", 2.0),
        (60.0, "D", 1.0),
    ])
}

/// Which scale a student is on (`ScaleId`). `Custom` means the bands in the
/// profile's `customScale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScaleId {
    #[default]
    Standard,
    Simple,
    Custom,
}

impl ScaleId {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Simple, Self::Custom];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Simple => "simple",
            Self::Custom => "custom",
        }
    }

    /// Anything unrecognised is the standard scale, as `resolveScale` treats it.
    pub fn parse(s: &str) -> Self {
        match s {
            "simple" => Self::Simple,
            "custom" => Self::Custom,
            _ => Self::Standard,
        }
    }
}

/// How many bands a custom scale may hold.
pub const MAX_SCALE_BANDS: usize = 16;
/// The highest grade point a band may carry (weighted AP is 5, some are /10).
pub const MAX_GRADE_POINTS: f64 = 10.0;
/// The longest a letter may be, in UTF-16 units: "A+", "Pass", "First".
pub const MAX_LETTER_LENGTH: usize = 6;

/// `Math.round(n * 10^places) / 10^places`. `Math.round` rounds halves up
/// (towards +∞), which is `floor(x + 0.5)`, not Rust's `round`.
fn round(n: f64, places: i32) -> f64 {
    let factor = 10f64.powi(places);
    (n * factor + 0.5).floor() / factor
}

/// JavaScript's `Number(string)`: trimmed, empty is 0, decimal or
/// `0x`/`0o`/`0b` integers, `Infinity`; anything else is NaN. Rust's own
/// parser would also take "inf" and "nan", which `Number` refuses.
pub fn js_number(raw: &str) -> f64 {
    let s = js_trim(raw);
    if s.is_empty() {
        return 0.0;
    }
    let radix = |p: &str, r: u32| {
        s.strip_prefix(p)
            .or_else(|| s.strip_prefix(&p.to_uppercase()))
            .map(|d| u64::from_str_radix(d, r).map_or(f64::NAN, |v| v as f64))
    };
    if let Some(v) = radix("0x", 16)
        .or_else(|| radix("0o", 8))
        .or_else(|| radix("0b", 2))
    {
        return v;
    }
    let (sign, body) = match s.as_bytes()[0] {
        b'-' => (-1.0, &s[1..]),
        b'+' => (1.0, &s[1..]),
        _ => (1.0, s),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    // StrDecimalLiteral: digits with at most one point, at least one digit,
    // then an optional exponent with digits.
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).count();
    let points = mantissa.bytes().filter(|&b| b == b'.').count();
    let mantissa_ok = digits > 0 && points <= 1 && digits + points == mantissa.len();
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit())
    });
    if !(mantissa_ok && exponent_ok) {
        return f64::NAN;
    }
    body.parse::<f64>().map_or(f64::NAN, |v| sign * v)
}

/// `Number(value)` for a JSON value: missing, objects and arrays are NaN.
fn number_of(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js_number(s),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    }
}

/// The first `max` UTF-16 units of `s`, as `String.slice(0, max)` counts.
fn utf16_prefix(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// High to low, stable: the first match wins whatever order was entered.
fn sort_high_to_low(scale: &mut [ScaleBand]) {
    scale.sort_by(|a, b| b.min.partial_cmp(&a.min).unwrap_or(std::cmp::Ordering::Equal));
}

/// Coerce whatever is stored, synced or typed into a usable scale
/// (`normalizeScale`). `None` when nothing survives, so a caller can fall
/// back. Bad rows are dropped one by one, not the whole scale, so a half-typed
/// scale still shows its finished bands.
pub fn normalize_scale(raw: &Value) -> Option<Vec<ScaleBand>> {
    let rows = raw.as_array()?;
    let mut out: Vec<ScaleBand> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for band in rows.iter().filter_map(Value::as_object) {
        let letter = band
            .get("letter")
            .and_then(Value::as_str)
            .map(|l| utf16_prefix(js_trim(l), MAX_LETTER_LENGTH))
            .unwrap_or_default();
        let min = number_of(band.get("min"));
        let points = number_of(band.get("points"));
        if letter.is_empty()
            || !min.is_finite()
            || !(0.0..=100.0).contains(&min)
            || !points.is_finite()
            || !(0.0..=MAX_GRADE_POINTS).contains(&points)
        {
            continue;
        }
        // Two bands with the same letter is a mistake, not a grading system.
        let key = letter.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(ScaleBand {
            letter: letter.into(),
            min: round(min, 1),
            points: round(points, 2),
        });
        if out.len() >= MAX_SCALE_BANDS {
            break;
        }
    }
    if out.is_empty() {
        return None;
    }
    sort_high_to_low(&mut out);
    Some(out)
}

/// One row of the scale editor as typed (the web's `DraftBand`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BandDraft {
    pub letter: String,
    pub min: String,
    pub points: String,
}

impl BandDraft {
    pub fn new(letter: &str, min: &str, points: &str) -> Self {
        Self {
            letter: letter.into(),
            min: min.into(),
            points: points.into(),
        }
    }

    /// The draft as the JSON `normalizeScale` reads (`fromDraft`). The
    /// numbers stay as typed text: [`normalize_scale`] applies `Number()` to
    /// strings itself. Converting here would turn "abc" into NaN, which JSON
    /// can only hold as `null`, and `Number(null)` is 0, a valid minimum the
    /// web never sees.
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "letter": self.letter,
            "min": self.min,
            "points": self.points,
        })
    }
}

/// What's wrong with a scale being edited, in words a student can act on
/// (`scaleIssues`). Runs on the draft, so it can name the rows
/// [`normalize_scale`] would quietly drop. Empty when the scale is fine.
pub fn scale_issues(draft: &[BandDraft]) -> Vec<String> {
    let mut issues = Vec::new();
    // Insertion-ordered counts, as the web's `Map`s iterate.
    let mut letters: Vec<(String, usize)> = Vec::new();
    let mut mins: Vec<(f64, usize)> = Vec::new();
    fn bump<K: PartialEq>(counts: &mut Vec<(K, usize)>, key: K) {
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => counts.push((key, 1)),
        }
    }

    for (index, band) in draft.iter().enumerate() {
        let row = index + 1;
        let letter = js_trim(&band.letter);
        if letter.is_empty() {
            issues.push(format!("Row {row} has no letter."));
        }
        let min = js_number(&band.min);
        if !min.is_finite() || !(0.0..=100.0).contains(&min) {
            issues.push(format!("Row {row}: the minimum must be between 0 and 100."));
        } else {
            bump(&mut mins, min);
        }
        let points = js_number(&band.points);
        if !points.is_finite() || !(0.0..=MAX_GRADE_POINTS).contains(&points) {
            issues.push(format!(
                "Row {row}: points must be between 0 and {MAX_GRADE_POINTS}."
            ));
        }
        if !letter.is_empty() {
            bump(&mut letters, letter.to_lowercase());
        }
    }

    for (letter, count) in letters {
        if count > 1 {
            issues.push(format!("\"{}\" appears more than once.", letter.to_uppercase()));
        }
    }
    for (min, count) in mins {
        if count > 1 {
            issues.push(format!(
                "Two bands both start at {min}%, only the first will ever match."
            ));
        }
    }
    if draft.len() > MAX_SCALE_BANDS {
        issues.push(format!("A scale can hold at most {MAX_SCALE_BANDS} bands."));
    }
    issues
}

/// The scale the profile has chosen.
pub fn scale_id(profile: &Profile) -> ScaleId {
    profile
        .extra
        .get("gradeScale")
        .and_then(Value::as_str)
        .map_or(ScaleId::Standard, ScaleId::parse)
}

/// What a student on this profile is graded against (`resolveScale`).
pub fn resolve_scale(profile: &Profile) -> Vec<ScaleBand> {
    match scale_id(profile) {
        // Chosen but not filled in: the default beats a wall of F.
        ScaleId::Custom => profile
            .extra
            .get("customScale")
            .and_then(normalize_scale)
            .unwrap_or_else(default_scale),
        ScaleId::Simple => simple_scale(),
        ScaleId::Standard => default_scale(),
    }
}

/// True when `custom` is chosen with nothing usable behind it yet.
pub fn custom_scale_is_empty(profile: &Profile) -> bool {
    scale_id(profile) == ScaleId::Custom
        && profile
            .extra
            .get("customScale")
            .and_then(normalize_scale)
            .is_none()
}

fn band_for(pct: f64, scale: &[ScaleBand]) -> Option<&ScaleBand> {
    let mut ordered: Vec<&ScaleBand> = scale.iter().collect();
    ordered.sort_by(|a, b| b.min.partial_cmp(&a.min).unwrap_or(std::cmp::Ordering::Equal));
    ordered.into_iter().find(|b| pct >= b.min)
}

/// The letter a percentage earns. "F" is the last resort below every band; a
/// scale that wants "U" or "Fail" adds a band at 0% and that matches first.
pub fn letter_for(pct: f64, scale: &[ScaleBand]) -> String {
    band_for(pct, scale).map_or_else(|| "F".into(), |b| b.letter.clone())
}

pub fn points_for(pct: f64, scale: &[ScaleBand]) -> f64 {
    band_for(pct, scale).map_or(0.0, |b| b.points)
}

/* ── GPA ─────────────────────────────────────────────────────────────── */

/// A positive JSON number in `extra[key]`, as `typeof x === "number" && x > 0`.
fn positive(c: &ClassItem, key: &str) -> Option<f64> {
    c.extra.get(key).and_then(Value::as_f64).filter(|n| *n > 0.0)
}

/// Credits a class carries toward the GPA. Unset means "count it once".
pub fn credits_for(c: &ClassItem) -> f64 {
    positive(c, "credits").unwrap_or(1.0)
}

/// The class's target percentage, if one is set.
pub fn goal_of(c: &ClassItem) -> Option<f64> {
    positive(c, "goal")
}

fn grades_of<'a>(grades: &'a [GradeItem], class_id: &'a str) -> impl Iterator<Item = &'a GradeItem> {
    grades.iter().filter(move |g| g.class_id == class_id)
}

/// Credit-weighted mean of `pct_of(class)` in scale points.
fn weighted_gpa(
    classes: &[ClassItem],
    scale: &[ScaleBand],
    pct_of: impl Fn(&ClassItem) -> Option<f64>,
) -> Option<f64> {
    let (mut credits, mut points) = (0.0, 0.0);
    for c in classes {
        let Some(pct) = pct_of(c) else { continue };
        let k = credits_for(c);
        credits += k;
        points += points_for(pct, scale) * k;
    }
    (credits != 0.0).then(|| points / credits)
}

/// Overall GPA, or `None` if no class has grades yet. Grades of classes not
/// in `classes` don't count: that is what scopes it to the current term.
pub fn overall_gpa(classes: &[ClassItem], grades: &[GradeItem], scale: &[ScaleBand]) -> Option<f64> {
    weighted_gpa(classes, scale, |c| class_average(grades_of(grades, &c.id)))
}

/// Projected end-of-term GPA if every class lands on its goal. Classes with no
/// goal contribute their current average. `None` until any class has a goal:
/// without one the projection is just the actual GPA again.
pub fn projected_gpa(classes: &[ClassItem], grades: &[GradeItem], scale: &[ScaleBand]) -> Option<f64> {
    if !classes.iter().any(|c| goal_of(c).is_some()) {
        return None;
    }
    weighted_gpa(classes, scale, |c| {
        goal_of(c).or_else(|| class_average(grades_of(grades, &c.id)))
    })
}

/* ── weight budget ───────────────────────────────────────────────────── */

/// How much of a class's 100% is already spoken for, counting only grades a
/// percentage can be taken from (the same filter as the averages).
pub fn used_weight<'a>(grades: impl IntoIterator<Item = &'a GradeItem>) -> f64 {
    grades.into_iter().filter(|g| usable(g)).map(|g| g.weight).sum()
}

/// Weight left before a class is fully allocated. Never negative.
pub fn remaining_weight<'a>(grades: impl IntoIterator<Item = &'a GradeItem>) -> f64 {
    (100.0 - used_weight(grades)).max(0.0)
}

/// Copy for a score above full marks, or `None`. Extra credit is real, so
/// it's labelled rather than refused; it's flagged because it looks like a typo.
pub fn extra_credit_hint(score: f64, max: f64) -> Option<String> {
    if !score.is_finite() || !max.is_finite() || max <= 0.0 || score <= max {
        return None;
    }
    // `toFixed(0)` rounds a half away from zero; the value here is positive.
    let pct = (score / max * 100.0).round();
    Some(format!(
        "That's above full marks, logged as extra credit ({pct}%)."
    ))
}

/* ── "what do I need on the final?" ──────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhatIf {
    /// Percentage the remaining work must average to hit the target.
    pub needed: f64,
    /// Weight not yet graded, in the same units as `GradeItem::weight`.
    pub remaining_weight: f64,
    /// The target is locked in whatever happens next.
    pub already_secured: bool,
    /// No score on the remaining work reaches it (above 100 is only
    /// *usually* impossible, so it's flagged, not hidden).
    pub out_of_reach: bool,
}

/// What the remaining work must average for the class to finish at
/// `target_pct` (`whatIfNeeded`). Weights are shares of 100. `None` when
/// nothing is left to grade.
pub fn what_if_needed<'a>(
    grades: impl IntoIterator<Item = &'a GradeItem>,
    target_pct: f64,
) -> Option<WhatIf> {
    let (mut used, mut earned) = (0.0, 0.0);
    for g in grades.into_iter().filter(|g| usable(g)) {
        used += g.weight;
        earned += (g.score / g.max) * g.weight;
    }
    let remaining = 100.0 - used;
    if remaining <= 0.0 {
        return None;
    }
    let needed = ((target_pct - earned) / remaining) * 100.0;
    Some(WhatIf {
        needed,
        remaining_weight: remaining,
        already_secured: needed <= 0.0,
        out_of_reach: needed > 100.0,
    })
}

/* ── reading stored grades ───────────────────────────────────────────── */

/// Grades from a backup or a phase 1 database, read forgivingly: a row with
/// no id is dropped (it can't be addressed), and every other field falls back
/// rather than failing the whole collection. The web trusts its own storage
/// here; the desktop also reads files people hand it, so it doesn't.
pub fn normalize_grades(raw: &Value) -> Vec<GradeItem> {
    let Some(rows) = raw.as_array() else {
        return Vec::new();
    };
    let text = |o: &serde_json::Map<String, Value>, k: &str| {
        o.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
    };
    let num = |o: &serde_json::Map<String, Value>, k: &str| {
        let n = number_of(o.get(k));
        if n.is_finite() { n } else { 0.0 }
    };
    rows.iter()
        .filter_map(Value::as_object)
        .filter_map(|o| {
            let id = o.get("id").and_then(Value::as_str).filter(|id| !id.is_empty())?;
            Some(GradeItem {
                id: id.to_owned(),
                class_id: text(o, "classId"),
                title: text(o, "title"),
                score: num(o, "score"),
                max: num(o, "max"),
                weight: num(o, "weight"),
                date: text(o, "date"),
                kind: o
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(crate::model::GradeKind::parse),
                deleted_at: o
                    .get("deletedAt")
                    .and_then(Value::as_f64)
                    .filter(|t| *t > 0.0)
                    .map(|t| t as i64),
                task_id: o
                    .get("taskId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grade(id: &str, class_id: &str, score: f64, max: f64, weight: f64) -> GradeItem {
        GradeItem {
            score,
            max,
            weight,
            date: "2026-08-01".into(),
            ..GradeItem::new(id, class_id, "Quiz")
        }
    }

    /// The web fixture's default: 90/100 at weight 100 in class c1.
    fn g() -> GradeItem {
        grade("g1", "c1", 90.0, 100.0, 100.0)
    }

    fn klass(id: &str) -> ClassItem {
        ClassItem::new(id, "Chemistry")
    }

    fn with(mut c: ClassItem, key: &str, v: f64) -> ClassItem {
        c.extra.insert(key.into(), json!(v));
        c
    }

    fn close(a: Option<f64>, b: f64) {
        let a = a.expect("a number");
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    fn std() -> Vec<ScaleBand> {
        default_scale()
    }

    fn profile(scale: &str, custom: Option<Value>) -> Profile {
        let mut p = Profile::default();
        p.extra.insert("gradeScale".into(), json!(scale));
        if let Some(c) = custom {
            p.extra.insert("customScale".into(), c);
        }
        p
    }

    // ── classAverage ──

    #[test]
    fn class_average_is_none_with_nothing_usable() {
        assert_eq!(class_average(&[]), None);
        assert_eq!(class_average(&[grade("g", "c1", 90.0, 0.0, 100.0)]), None);
        assert_eq!(class_average(&[grade("g", "c1", 90.0, 100.0, 0.0)]), None);
    }

    #[test]
    fn class_average_weights_each_grade() {
        // 100% at weight 30, 50% at weight 70 -> 65%.
        close(
            class_average(&[
                grade("a", "c1", 10.0, 10.0, 30.0),
                grade("b", "c1", 5.0, 10.0, 70.0),
            ]),
            65.0,
        );
    }

    #[test]
    fn class_average_normalises_weights_that_dont_total_100() {
        close(
            class_average(&[
                grade("a", "c1", 100.0, 100.0, 5.0),
                grade("b", "c1", 80.0, 100.0, 5.0),
            ]),
            90.0,
        );
    }

    #[test]
    fn class_average_ignores_unusable_entries_but_keeps_the_rest() {
        close(
            class_average(&[
                grade("a", "c1", 100.0, 100.0, 50.0),
                grade("b", "c1", 1.0, 0.0, 50.0),
            ]),
            100.0,
        );
    }

    #[test]
    fn class_average_handles_extra_credit() {
        close(class_average(&[grade("g", "c1", 110.0, 100.0, 100.0)]), 110.0);
    }

    // ── letterFor / pointsFor ──

    #[test]
    fn maps_the_boundaries_of_each_band_exactly() {
        for (pct, letter) in [
            (100.0, "A"),
            (93.0, "A"),
            (92.9, "A-"),
            (90.0, "A-"),
            (89.9, "B+"),
            (60.0, "D-"),
            (59.9, "F"),
            (0.0, "F"),
        ] {
            assert_eq!(letter_for(pct, &std()), letter, "{pct}");
        }
    }

    #[test]
    fn gives_f_zero_points_and_a_four() {
        assert_eq!(points_for(95.0, &std()), 4.0);
        assert_eq!(points_for(90.0, &std()), 3.7);
        assert_eq!(points_for(59.0, &std()), 0.0);
    }

    // ── overallGpa ──

    #[test]
    fn overall_is_none_until_something_is_graded() {
        assert_eq!(overall_gpa(&[klass("c1")], &[], &std()), None);
        assert_eq!(overall_gpa(&[], &[g()], &std()), None);
    }

    #[test]
    fn overall_averages_graded_classes_only() {
        let classes = [klass("c1"), klass("c2"), klass("c3")];
        let grades = [
            grade("g1", "c1", 95.0, 100.0, 100.0),
            grade("g2", "c2", 85.0, 100.0, 100.0),
        ];
        close(overall_gpa(&classes, &grades, &std()), 3.5);
    }

    #[test]
    fn overall_ignores_grades_of_classes_not_in_the_list() {
        let grades = [
            grade("g1", "c1", 95.0, 100.0, 100.0),
            grade("g2", "archived", 10.0, 100.0, 100.0),
        ];
        close(overall_gpa(&[klass("c1")], &grades, &std()), 4.0);
    }

    #[test]
    fn overall_weights_classes_by_credit_hours() {
        let classes = [
            with(klass("c1"), "credits", 4.0),
            with(klass("c2"), "credits", 1.0),
        ];
        let grades = [
            grade("g1", "c1", 95.0, 100.0, 100.0),
            grade("g2", "c2", 85.0, 100.0, 100.0),
        ];
        close(overall_gpa(&classes, &grades, &std()), 3.8);
    }

    #[test]
    fn a_class_with_no_credits_counts_once() {
        let grades = [
            grade("g1", "c1", 95.0, 100.0, 100.0),
            grade("g2", "c2", 85.0, 100.0, 100.0),
        ];
        close(overall_gpa(&[klass("c1"), klass("c2")], &grades, &std()), 3.5);
        assert_eq!(credits_for(&klass("c1")), 1.0);
        assert_eq!(credits_for(&with(klass("c1"), "credits", 0.0)), 1.0);
        assert_eq!(credits_for(&with(klass("c1"), "credits", -3.0)), 1.0);
    }

    #[test]
    fn overall_honours_an_alternative_scale() {
        assert_eq!(letter_for(90.0, &simple_scale()), "A");
        assert_eq!(points_for(90.0, &simple_scale()), 4.0);
        close(
            overall_gpa(
                &[klass("c1")],
                &[grade("g", "c1", 90.0, 100.0, 100.0)],
                &simple_scale(),
            ),
            4.0,
        );
    }

    // ── usedWeight / remainingWeight ──

    #[test]
    fn weight_is_zero_with_nothing_logged() {
        assert_eq!(used_weight(&[]), 0.0);
        assert_eq!(remaining_weight(&[]), 100.0);
    }

    #[test]
    fn adds_up_the_weights_already_spent() {
        let gs = [
            grade("a", "c1", 90.0, 100.0, 20.0),
            grade("b", "c1", 90.0, 100.0, 30.0),
        ];
        assert_eq!(used_weight(&gs), 50.0);
        assert_eq!(remaining_weight(&gs), 50.0);
    }

    #[test]
    fn weight_ignores_entries_without_a_percentage() {
        let gs = [
            grade("a", "c1", 90.0, 100.0, 40.0),
            grade("b", "c1", 90.0, 0.0, 30.0),
            grade("c", "c1", 90.0, 100.0, 0.0),
        ];
        assert_eq!(used_weight(&gs), 40.0);
        assert_eq!(remaining_weight(&gs), 60.0);
    }

    #[test]
    fn over_allocation_never_goes_negative() {
        let six: Vec<_> = (0..6)
            .map(|i| grade(&format!("g{i}"), "c1", 90.0, 100.0, 20.0))
            .collect();
        assert_eq!(used_weight(&six), 120.0);
        assert_eq!(remaining_weight(&six), 0.0);
        assert_eq!(what_if_needed(&six, 90.0), None);
    }

    #[test]
    fn weight_agrees_with_what_if_about_the_boundary() {
        let five: Vec<_> = (0..5)
            .map(|i| grade(&format!("g{i}"), "c1", 90.0, 100.0, 20.0))
            .collect();
        assert_eq!(remaining_weight(&five), 0.0);
        assert_eq!(what_if_needed(&five, 90.0), None);
        assert_eq!(remaining_weight(&five[..4]), 20.0);
        assert_eq!(what_if_needed(&five[..4], 90.0).unwrap().remaining_weight, 20.0);
    }

    // ── extraCreditHint ──

    #[test]
    fn extra_credit_hint_only_above_full_marks() {
        assert_eq!(extra_credit_hint(90.0, 100.0), None);
        assert_eq!(extra_credit_hint(100.0, 100.0), None);
        assert_eq!(extra_credit_hint(0.0, 100.0), None);
        let hint = extra_credit_hint(110.0, 100.0).unwrap();
        assert!(hint.contains("extra credit") && hint.contains("110%"), "{hint}");
        assert_eq!(extra_credit_hint(f64::NAN, 100.0), None);
        assert_eq!(extra_credit_hint(50.0, f64::NAN), None);
        assert_eq!(extra_credit_hint(50.0, 0.0), None);
    }

    // ── projectedGpa ──

    #[test]
    fn projection_is_none_until_a_goal_is_set() {
        assert_eq!(projected_gpa(&[klass("c1")], &[g()], &std()), None);
        assert_eq!(projected_gpa(&[], &[], &std()), None);
    }

    #[test]
    fn projection_believes_the_goal() {
        let classes = [with(klass("c1"), "goal", 95.0)];
        close(
            projected_gpa(&classes, &[grade("g", "c1", 75.0, 100.0, 100.0)], &std()),
            4.0,
        );
    }

    #[test]
    fn projection_falls_back_to_the_current_average() {
        let classes = [with(klass("c1"), "goal", 95.0), klass("c2")];
        let grades = [
            grade("g1", "c1", 60.0, 100.0, 100.0),
            grade("g2", "c2", 85.0, 100.0, 100.0),
        ];
        close(projected_gpa(&classes, &grades, &std()), 3.5);
    }

    #[test]
    fn projection_counts_a_goal_with_no_grades_yet() {
        close(
            projected_gpa(&[with(klass("c1"), "goal", 85.0)], &[], &std()),
            3.0,
        );
    }

    #[test]
    fn projection_weights_by_credit_hours() {
        let classes = [
            with(with(klass("c1"), "goal", 95.0), "credits", 4.0),
            with(with(klass("c2"), "goal", 85.0), "credits", 1.0),
        ];
        close(projected_gpa(&classes, &[], &std()), 3.8);
    }

    #[test]
    fn projection_ignores_zero_and_negative_goals() {
        assert_eq!(
            projected_gpa(&[with(klass("c1"), "goal", 0.0)], &[g()], &std()),
            None
        );
        assert_eq!(
            projected_gpa(&[with(klass("c1"), "goal", -5.0)], &[g()], &std()),
            None
        );
    }

    #[test]
    fn projection_honours_an_alternative_scale() {
        close(
            projected_gpa(&[with(klass("c1"), "goal", 90.0)], &[], &simple_scale()),
            4.0,
        );
    }

    // ── whatIfNeeded ──

    #[test]
    fn what_if_is_none_when_nothing_is_left() {
        assert_eq!(what_if_needed(&[g()], 90.0), None);
    }

    #[test]
    fn what_if_works_out_the_needed_average() {
        let r = what_if_needed(&[grade("g", "c1", 80.0, 100.0, 50.0)], 90.0).unwrap();
        assert_eq!(r.remaining_weight, 50.0);
        close(Some(r.needed), 100.0);
        assert!(!r.out_of_reach && !r.already_secured);
    }

    #[test]
    fn what_if_flags_a_secured_target() {
        let r = what_if_needed(&[grade("g", "c1", 100.0, 100.0, 80.0)], 70.0).unwrap();
        assert!(r.already_secured && r.needed <= 0.0);
    }

    #[test]
    fn what_if_flags_an_unreachable_target() {
        let r = what_if_needed(&[grade("g", "c1", 20.0, 100.0, 90.0)], 90.0).unwrap();
        assert!(r.out_of_reach && r.needed > 100.0);
    }

    #[test]
    fn what_if_ignores_unusable_grades() {
        let r = what_if_needed(
            &[
                grade("a", "c1", 90.0, 100.0, 40.0),
                grade("b", "c1", 1.0, 0.0, 30.0),
            ],
            90.0,
        );
        assert_eq!(r.unwrap().remaining_weight, 60.0);
    }

    // ── normalizeScale ──

    fn letters(s: Option<Vec<ScaleBand>>) -> Vec<String> {
        s.unwrap_or_default().into_iter().map(|b| b.letter).collect()
    }

    #[test]
    fn normalize_sorts_high_to_low() {
        let s = normalize_scale(&json!([
            { "letter": "C", "min": 50, "points": 2 },
            { "letter": "A", "min": 70, "points": 4 },
            { "letter": "B", "min": 60, "points": 3 },
        ]));
        assert_eq!(letters(s), ["A", "B", "C"]);
    }

    #[test]
    fn normalize_drops_a_row_not_the_scale() {
        let s = normalize_scale(&json!([
            { "letter": "A", "min": 70, "points": 4 },
            { "letter": "", "min": 60, "points": 3 },
            { "letter": "C", "min": 200, "points": 2 },
            { "letter": "D", "min": 40, "points": 99 },
        ]));
        assert_eq!(letters(s), ["A"]);
    }

    #[test]
    fn normalize_refuses_a_duplicate_letter() {
        let s = normalize_scale(&json!([
            { "letter": "A", "min": 70, "points": 4 },
            { "letter": "a", "min": 65, "points": 3.7 },
        ]))
        .unwrap();
        assert_eq!(s.iter().map(|b| b.min).collect::<Vec<_>>(), [70.0]);
    }

    #[test]
    fn normalize_is_none_when_nothing_survives() {
        assert_eq!(normalize_scale(&json!([])), None);
        assert_eq!(
            normalize_scale(&json!([{ "letter": "", "min": 1, "points": 1 }])),
            None
        );
        assert_eq!(normalize_scale(&json!("nope")), None);
        assert_eq!(normalize_scale(&Value::Null), None);
    }

    #[test]
    fn normalize_caps_the_number_of_bands() {
        let many: Vec<_> = (0..MAX_SCALE_BANDS + 5)
            .map(|i| json!({ "letter": format!("L{i}"), "min": 100 - i, "points": 4 }))
            .collect();
        assert_eq!(
            normalize_scale(&Value::Array(many)).unwrap().len(),
            MAX_SCALE_BANDS
        );
    }

    #[test]
    fn normalize_allows_points_beyond_four() {
        assert_eq!(
            normalize_scale(&json!([{ "letter": "A*", "min": 90, "points": 5 }])).unwrap()[0].points,
            5.0
        );
        assert!(normalize_scale(&json!([{ "letter": "A", "min": 90, "points": 10 }])).is_some());
        assert_eq!(
            normalize_scale(&json!([{ "letter": "A", "min": 90, "points": 10.5 }])),
            None
        );
    }

    #[test]
    fn normalize_trims_caps_letters_and_rounds_like_the_web() {
        let s = normalize_scale(&json!([{ "letter": "  Distinction ", "min": "72.45", "points": 3.336 }]))
            .unwrap();
        assert_eq!(s[0].letter, "Distin");
        assert_eq!(s[0].min, 72.5);
        assert_eq!(s[0].points, 3.34);
    }

    // ── scaleIssues ──

    #[test]
    fn issues_are_empty_for_a_sound_scale() {
        assert!(scale_issues(&[BandDraft::new("A", "70", "4"), BandDraft::new("B", "60", "3")]).is_empty());
    }

    #[test]
    fn issues_name_the_wrong_row() {
        let issues = scale_issues(&[BandDraft::new("A", "70", "4"), BandDraft::new("", "60", "3")]);
        assert!(issues.contains(&"Row 2 has no letter.".to_string()));
    }

    #[test]
    fn issues_catch_duplicates_and_shadowed_bands() {
        let dup = scale_issues(&[BandDraft::new("A", "70", "4"), BandDraft::new("A", "60", "3")]);
        assert!(dup.iter().any(|i| i.contains("more than once")));
        let shadowed = scale_issues(&[BandDraft::new("A", "70", "4"), BandDraft::new("B", "70", "3")]);
        assert!(
            shadowed
                .iter()
                .any(|i| i.contains("only the first will ever match"))
        );
    }

    #[test]
    fn issues_catch_out_of_range_minimum_and_points() {
        assert!(scale_issues(&[BandDraft::new("A", "120", "4")])[0].contains("between 0 and 100"));
        assert!(scale_issues(&[BandDraft::new("A", "90", "40")])[0].contains("points must be"));
    }

    #[test]
    fn an_empty_draft_field_counts_as_zero_like_number() {
        // `Number("")` is 0, so a blank minimum is a valid 0% band on the web.
        assert!(scale_issues(&[BandDraft::new("U", "", "0")]).is_empty());
        assert!(!scale_issues(&[BandDraft::new("A", "ninety", "4")]).is_empty());
    }

    // ── resolveScale ──

    fn uk() -> Value {
        json!([
            { "letter": "First", "min": 70, "points": 4 },
            { "letter": "2:1", "min": 60, "points": 3 },
            { "letter": "2:2", "min": 50, "points": 2 },
            { "letter": "Third", "min": 40, "points": 1 },
        ])
    }

    #[test]
    fn resolve_picks_the_built_ins_by_name() {
        assert_eq!(resolve_scale(&Profile::default()), default_scale());
        assert_eq!(resolve_scale(&profile("standard", None)), default_scale());
        assert_eq!(resolve_scale(&profile("simple", None)), simple_scale());
    }

    #[test]
    fn resolve_uses_the_students_own_bands() {
        let s = resolve_scale(&profile("custom", Some(uk())));
        assert_eq!(letter_for(72.0, &s), "First");
        assert_eq!(letter_for(64.0, &s), "2:1");
        assert_eq!(points_for(64.0, &s), 3.0);
    }

    #[test]
    fn resolve_falls_back_rather_than_grading_everything_f() {
        assert_eq!(resolve_scale(&profile("custom", None)), default_scale());
        assert_eq!(
            resolve_scale(&profile("custom", Some(json!([])))),
            default_scale()
        );
    }

    #[test]
    fn knows_when_a_custom_scale_is_still_empty() {
        assert!(custom_scale_is_empty(&profile("custom", None)));
        assert!(!custom_scale_is_empty(&profile("custom", Some(uk()))));
        assert!(!custom_scale_is_empty(&profile("standard", None)));
    }

    #[test]
    fn a_custom_scale_names_its_own_bottom_grade() {
        let mut bands = uk().as_array().unwrap().clone();
        bands.push(json!({ "letter": "U", "min": 0, "points": 0 }));
        assert_eq!(
            letter_for(
                12.0,
                &resolve_scale(&profile("custom", Some(Value::Array(bands))))
            ),
            "U"
        );
        assert_eq!(
            letter_for(12.0, &resolve_scale(&profile("custom", Some(uk())))),
            "F"
        );
    }

    #[test]
    fn computes_a_gpa_against_the_students_own_points() {
        let scale = resolve_scale(&profile("custom", Some(uk())));
        let classes = [
            with(klass("c1"), "credits", 3.0),
            with(klass("c2"), "credits", 1.0),
        ];
        let grades = [
            grade("a", "c1", 72.0, 100.0, 100.0),
            grade("b", "c2", 52.0, 100.0, 100.0),
        ];
        close(overall_gpa(&classes, &grades, &scale), 3.5);
    }

    // ── Number() ──

    #[test]
    fn js_number_matches_number_of_a_string() {
        assert_eq!(js_number(" 12.5 "), 12.5);
        assert_eq!(js_number(""), 0.0);
        assert_eq!(js_number(".5"), 0.5);
        assert_eq!(js_number("5."), 5.0);
        assert_eq!(js_number("1e2"), 100.0);
        assert_eq!(js_number("-Infinity"), f64::NEG_INFINITY);
        assert_eq!(js_number("0x1F"), 31.0);
        for bad in ["inf", "nan", "NaN", "1,5", "12abc", ".", "e5", "1e", "--1", "+-1"] {
            assert!(js_number(bad).is_nan(), "{bad}");
        }
    }

    // ── reading stored grades ──

    #[test]
    fn normalize_grades_reads_the_web_shape_and_round_trips() {
        let web = json!([
            { "id": "g1", "classId": "c1", "title": "Midterm", "score": 82, "max": 100,
              "weight": 25, "date": "2026-10-14", "kind": "exam" },
            { "id": "g2", "classId": "c1", "title": "Lab", "score": 17.5, "max": 20,
              "weight": 12.5, "date": "2026-10-20", "deletedAt": 1_760_000_000_000_i64 },
        ]);
        let grades = normalize_grades(&web);
        assert_eq!(grades[0].kind, Some(crate::model::GradeKind::Exam));
        assert_eq!(grades[1].score, 17.5);
        assert_eq!(
            serde_json::to_value(&grades).unwrap(),
            web,
            "whole numbers stay integers"
        );
    }

    #[test]
    fn normalize_grades_forgives_bad_fields_and_drops_rows_without_ids() {
        let grades = normalize_grades(&json!([
            { "classId": "c1" },
            { "id": "" },
            "nonsense",
            { "id": "g", "score": "9", "max": "ten", "kind": "essay", "deletedAt": 0 },
        ]));
        assert_eq!(grades.len(), 1);
        let g = &grades[0];
        assert_eq!((g.score, g.max, g.kind, g.deleted_at), (9.0, 0.0, None, None));
        assert!(normalize_grades(&json!({ "grades": [] })).is_empty());
    }
}

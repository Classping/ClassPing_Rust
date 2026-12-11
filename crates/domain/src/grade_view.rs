//! The Grades screen as data: the GPA card, the class list, the selected
//! class's panel with its goal and "what do I need?", and past terms.
//!
//! Web contract: `app/(app)/grades/page.tsx` (GradesScreen, ByClassCard,
//! ClassGradesPanel, GoalBlock, GradeRow, PastTermClass). The maths is in
//! [`crate::gpa`]; this module only chooses and words what to show, with
//! numbers formatted exactly as JavaScript formats them.
//!
//! Advice text is Markdown (`**bold**` for the number that matters), drawn
//! with Slint's styled text. Scale letters are user text, so they're escaped.

use chrono::NaiveDate;

use crate::gpa::{
    ScaleBand, class_average, credits_for, goal_of, letter_for, overall_gpa, points_for, projected_gpa,
    used_weight, what_if_needed,
};
use crate::initials::class_initials;
use crate::model::{ClassItem, GradeItem, SubjectColor};

/* ── JavaScript number formatting ────────────────────────────────────── */

/// `Number.prototype.toFixed(digits)`. Rust's `{:.N}` rounds an exact half
/// to even (82.25 → "82.2"); JavaScript rounds it up ("82.3"). Only exact
/// halves differ, so detect one from the exact decimal expansion and nudge.
pub fn js_to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return js_string(x);
    }
    let abs = x.abs();
    // Every f64 has a finite decimal expansion; 1100 places covers all of it.
    let exact = format!("{abs:.1100}");
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = &exact[point + 1 + digits..];
    let tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    let mut out = format!("{abs:.digits$}");
    if tie {
        // Round the kept digits up by one unit in the last place.
        let bumped = abs + 0.5 * 10f64.powi(-(digits as i32));
        out = format!("{bumped:.digits$}");
    }
    let zero = out.bytes().all(|b| b == b'0' || b == b'.');
    if x.is_sign_negative() && !zero {
        format!("-{out}")
    } else {
        out
    }
}

/// `String(n)` for the numbers this screen shows: integers without a point,
/// otherwise the shortest form that reads back the same (as JavaScript does).
pub fn js_string(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x.is_infinite() {
        if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        }
    } else if x == 0.0 {
        "0".into()
    } else {
        format!("{x}")
    }
}

/// "Fri, Sep 25" for a grade row, read as a local calendar day. Text that
/// isn't a date is shown as it is.
pub fn short_date(iso: &str) -> String {
    iso.get(..10)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .map_or_else(|| iso.to_owned(), |d| d.format("%a, %b %-d").to_string())
}

/// Escape Markdown so a custom letter like `A*` shows as typed.
fn md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_{}[]()#+-.!|<>~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn of_class<'a>(grades: &'a [GradeItem], id: &'a str) -> Vec<&'a GradeItem> {
    grades.iter().filter(|g| g.class_id == id).collect()
}

/* ── the GPA card ────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq)]
pub struct Hero {
    /// "3.52", or "–" before anything is graded.
    pub gpa: String,
    pub caption: String,
    /// "3.80" once any class has a goal.
    pub projected: Option<String>,
    /// The profile's term name, shown top right; may be empty.
    pub term: String,
}

/// The current term's GPA. `active` is this term's classes (not archived,
/// not deleted) and `grades` the live grades.
pub fn hero(active: &[ClassItem], grades: &[GradeItem], scale: &[ScaleBand], term: &str) -> Hero {
    let gpa = overall_gpa(active, grades, scale);
    let graded = active
        .iter()
        .filter(|c| grades.iter().any(|g| g.class_id == c.id))
        .count();
    let uses_credits = active
        .iter()
        .any(|c| c.extra.get("credits").is_some_and(serde_json::Value::is_number));
    Hero {
        gpa: gpa.map_or_else(|| "–".into(), |g| js_to_fixed(g, 2)),
        caption: match gpa {
            None => "Add your first grade to see your GPA.".into(),
            Some(_) => format!(
                "Across {} graded {}{}.",
                graded,
                if graded == 1 { "class" } else { "classes" },
                if uses_credits {
                    ", weighted by credit hours"
                } else {
                    ""
                }
            ),
        },
        projected: projected_gpa(active, grades, scale).map(|p| js_to_fixed(p, 2)),
        term: term.trim().into(),
    }
}

/* ── which class the panel shows ─────────────────────────────────────── */

/// The class in the detail panel: the one picked if it's still there (an
/// archived class can be picked from Past terms), else the first graded
/// class this term, else the first class at all.
pub fn selected<'a>(
    active: &'a [ClassItem],
    all: &'a [ClassItem],
    grades: &[GradeItem],
    picked: Option<&str>,
) -> Option<&'a ClassItem> {
    let live = |c: &&ClassItem| c.deleted_at.is_none();
    picked
        .and_then(|id| all.iter().filter(live).find(|c| c.id == id))
        .or_else(|| active.iter().find(|c| grades.iter().any(|g| g.class_id == c.id)))
        .or_else(|| active.first())
}

/* ── By class ────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq)]
pub struct ClassLine {
    pub id: String,
    pub name: String,
    pub initials: String,
    pub color: SubjectColor,
    /// "3 grades logged" or "No grades yet".
    pub count: String,
    /// "88.4%" or "—".
    pub average: String,
    /// Empty with no average.
    pub letter: String,
    /// How full the bar is, 0..=100.
    pub bar: f64,
    pub selected: bool,
}

pub fn by_class(
    active: &[ClassItem],
    grades: &[GradeItem],
    scale: &[ScaleBand],
    selected_id: Option<&str>,
) -> Vec<ClassLine> {
    active
        .iter()
        .map(|c| {
            let mine = of_class(grades, &c.id);
            let avg = class_average(mine.iter().copied());
            ClassLine {
                id: c.id.clone(),
                name: c.name.clone(),
                initials: class_initials(&c.name),
                color: c.color,
                count: if mine.is_empty() {
                    "No grades yet".into()
                } else {
                    format!("{} logged", plural(mine.len(), "grade", "grades"))
                },
                average: avg.map_or_else(|| "—".into(), |a| format!("{}%", js_to_fixed(a, 1))),
                letter: avg.map(|a| letter_for(a, scale)).unwrap_or_default(),
                bar: avg.unwrap_or(0.0).clamp(0.0, 100.0),
                selected: selected_id == Some(c.id.as_str()),
            }
        })
        .collect()
}

/* ── the class panel ─────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq)]
pub struct GoalChip {
    pub letter: String,
    /// The band's minimum: what choosing it stores as the class goal.
    pub min: f64,
    pub on: bool,
}

/// The letters to aim for: the plain single letters (A–D) when the scale has
/// at least two, which is how students think; otherwise the top five bands.
/// A goal picked earlier that isn't offered stays visible so it can be cleared.
pub fn goal_chips(scale: &[ScaleBand], goal: Option<f64>) -> Vec<GoalChip> {
    let mut sorted: Vec<&ScaleBand> = scale.iter().collect();
    sorted.sort_by(|a, b| b.min.partial_cmp(&a.min).unwrap_or(std::cmp::Ordering::Equal));
    let plain: Vec<&ScaleBand> = sorted
        .iter()
        .copied()
        .filter(|b| b.letter.len() == 1 && b.letter.as_bytes()[0].is_ascii_uppercase() && b.letter != "F")
        .collect();
    let mut bands: Vec<&ScaleBand> = if plain.len() >= 2 { plain } else { sorted.clone() };
    bands.truncate(5);
    if let Some(kept) = sorted
        .iter()
        .find(|b| Some(b.min) == goal && !bands.iter().any(|o| std::ptr::eq(*o, **b)))
    {
        bands.push(kept);
        bands.sort_by(|a, b| b.min.partial_cmp(&a.min).unwrap_or(std::cmp::Ordering::Equal));
    }
    bands
        .into_iter()
        .map(|b| GoalChip {
            letter: b.letter.clone(),
            min: b.min,
            on: goal == Some(b.min),
        })
        .collect()
}

/// The goal a chip tap leaves: picking the active band again clears it.
pub fn toggled_goal(current: Option<f64>, chip_min: f64) -> Option<f64> {
    (current != Some(chip_min)).then_some(chip_min)
}

/// The class with its goal set or cleared, ready to save. The web's
/// `updateClass(id, { goal })`: an unset goal is left out of the row entirely,
/// so a backup doesn't carry `"goal": null`.
pub fn with_goal(c: &ClassItem, goal: Option<f64>) -> ClassItem {
    let mut out = c.clone();
    match goal {
        Some(g) => {
            out.extra.insert("goal".into(), serde_json::json!(g));
        }
        None => {
            out.extra.remove("goal");
        }
    }
    out
}

/// What the goal block says under the chips (GoalBlock), as Markdown.
pub fn goal_advice<'a>(
    grades: impl IntoIterator<Item = &'a GradeItem> + Clone,
    goal: Option<f64>,
    scale: &[ScaleBand],
) -> String {
    let used = used_weight(grades.clone());
    let over = used > 100.0;
    // `Math.round(used * 10) / 10`, which rounds halves up.
    let used_text = js_string(((used * 10.0) + 0.5).floor() / 10.0);
    let avg = class_average(grades.clone());
    let Some(goal) = goal else {
        // The over-weight warning reaches people who never set a goal too:
        // it's a data problem, not a goal problem.
        return if over {
            format!(
                "Heads up: your logged weights add up to **{used_text}%**, more than the 100% a class has. Tap a grade to fix its weight."
            )
        } else {
            "Pick a target and we'll work out what you still need, and fold it into your projected GPA."
                .into()
        };
    };
    if let Some(r) = what_if_needed(grades, goal) {
        let left = js_string(r.remaining_weight);
        if r.already_secured {
            return format!("Already locked in, even a zero on the remaining {left}% keeps you there. 🎉");
        }
        let needed = js_to_fixed(r.needed, 1);
        let on_track = avg.is_some_and(|a| a >= goal);
        let mut text = if on_track {
            format!(
                "You're on track for {}. Keep remaining work above **{needed}%** to hold it (the last {left}% of the grade).",
                md(&letter_for(goal, scale))
            )
        } else {
            format!("You need **{needed}%** on the remaining {left}% of the grade.")
        };
        if r.out_of_reach {
            text.push_str(" That's above full marks, only extra credit gets you there.");
        }
        return text;
    }
    if over {
        return format!(
            "Your logged weights add up to **{used_text}%**, more than the 100% a class has. The average still works, it's scaled to fit, but there's no \u{201c}remaining\u{201d} left to work out what you need. Tap a grade to fix its weight."
        );
    }
    // The weights total exactly 100: fully graded, a result to report.
    match avg {
        None => "Nothing graded yet.".into(),
        Some(a) if a >= goal => format!(
            "Everything's graded, you finished at {}%. Goal met. 🎉",
            js_to_fixed(a, 1)
        ),
        Some(a) => format!(
            "Everything's graded, you finished at {}%, {} points short.",
            js_to_fixed(a, 1),
            js_to_fixed(goal - a, 1)
        ),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GradeLine {
    pub id: String,
    pub title: String,
    /// "Exam", or empty for grades logged before kinds existed.
    pub kind: String,
    /// "Fri, Sep 25 · weight 20%".
    pub detail: String,
    /// "18/20".
    pub score: String,
    /// "90%".
    pub percent: String,
}

/// A class's grades, newest first; same-day grades keep their order.
pub fn grade_lines(grades: &[&GradeItem]) -> Vec<GradeLine> {
    let mut sorted = grades.to_vec();
    sorted.sort_by(|a, b| b.date.cmp(&a.date));
    sorted
        .into_iter()
        .map(|g| {
            let pct = if g.max > 0.0 { g.score / g.max * 100.0 } else { 0.0 };
            GradeLine {
                id: g.id.clone(),
                title: g.title.clone(),
                kind: g.kind.map(|k| k.label().to_owned()).unwrap_or_default(),
                detail: format!("{} · weight {}%", short_date(&g.date), js_string(g.weight)),
                score: format!("{}/{}", js_string(g.score), js_string(g.max)),
                percent: format!("{}%", js_to_fixed(pct, 0)),
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub id: String,
    pub name: String,
    pub initials: String,
    pub color: SubjectColor,
    /// "88.4% average · BIO · 4 cr".
    pub sub: String,
    /// Empty with no average.
    pub letter: String,
    /// "3.3 pts".
    pub points: String,
    /// "88.4%", or a dash with nothing logged.
    pub average: String,
    /// The average as a bar, 0 to 100.
    pub bar: f64,
    /// "Weighted average of 3 results. 4 credits." (iOS `headerNote`).
    pub note: String,
    pub chips: Vec<GoalChip>,
    pub advice: String,
    pub lines: Vec<GradeLine>,
}

pub fn panel(c: &ClassItem, grades: &[GradeItem], scale: &[ScaleBand]) -> Panel {
    let mine = of_class(grades, &c.id);
    let avg = class_average(mine.iter().copied());
    let has_credits = c.extra.get("credits").is_some_and(serde_json::Value::is_number);
    let sub: Vec<String> = [
        Some(avg.map_or_else(
            || "No grades logged yet".into(),
            |a| format!("{}% average", js_to_fixed(a, 1)),
        )),
        Some(c.short.clone()).filter(|s| !s.is_empty()),
        has_credits.then(|| format!("{} cr", js_string(credits_for(c)))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let goal = goal_of(c);
    Panel {
        id: c.id.clone(),
        name: c.name.clone(),
        initials: class_initials(&c.name),
        color: c.color,
        sub: sub.join(" · "),
        letter: avg.map(|a| letter_for(a, scale)).unwrap_or_default(),
        points: avg
            .map(|a| format!("{} pts", js_to_fixed(points_for(a, scale), 1)))
            .unwrap_or_default(),
        average: avg.map_or_else(|| "—".into(), |a| format!("{}%", js_to_fixed(a, 1))),
        bar: avg.unwrap_or(0.0).clamp(0.0, 100.0),
        note: {
            let logged = match mine.len() {
                0 => "Nothing logged yet.".to_owned(),
                1 => "Weighted average of 1 result.".to_owned(),
                n => format!("Weighted average of {n} results."),
            };
            if has_credits {
                format!("{logged} {} credits.", js_string(credits_for(c)))
            } else {
                logged
            }
        },
        chips: goal_chips(scale, goal),
        advice: goal_advice(mine.iter().copied(), goal, scale),
        lines: grade_lines(&mine),
    }
}

/* ── past terms ──────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq)]
pub struct PastClass {
    pub id: String,
    pub name: String,
    pub initials: String,
    pub color: SubjectColor,
    /// "4 grades · 88.4%".
    pub detail: String,
    /// "B+", or "-" with no average.
    pub letter: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PastTerm {
    pub term: String,
    /// "3.40 GPA", or "-".
    pub gpa: String,
    pub classes: Vec<PastClass>,
}

/// Archived classes with grades, grouped by the term they were archived
/// under (first seen first); undated archives under "Earlier". Each term keeps
/// its own frozen GPA.
pub fn past_terms(all: &[ClassItem], grades: &[GradeItem], scale: &[ScaleBand]) -> Vec<PastTerm> {
    let mut terms: Vec<(String, Vec<ClassItem>)> = Vec::new();
    for c in all.iter().filter(|c| c.archived && c.deleted_at.is_none()) {
        if !grades.iter().any(|g| g.class_id == c.id) {
            continue;
        }
        let key = c
            .extra
            .get("term")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("Earlier")
            .to_owned();
        match terms.iter_mut().find(|(t, _)| *t == key) {
            Some((_, list)) => list.push(c.clone()),
            None => terms.push((key, vec![c.clone()])),
        }
    }
    terms
        .into_iter()
        .map(|(term, classes)| PastTerm {
            gpa: overall_gpa(&classes, grades, scale)
                .map_or_else(|| "-".into(), |g| format!("{} GPA", js_to_fixed(g, 2))),
            classes: classes
                .iter()
                .map(|c| {
                    let mine = of_class(grades, &c.id);
                    let avg = class_average(mine.iter().copied());
                    PastClass {
                        id: c.id.clone(),
                        name: c.name.clone(),
                        initials: class_initials(&c.name),
                        color: c.color,
                        detail: format!(
                            "{}{}",
                            plural(mine.len(), "grade", "grades"),
                            avg.map(|a| format!(" · {}%", js_to_fixed(a, 1)))
                                .unwrap_or_default()
                        ),
                        letter: avg.map_or_else(|| "-".into(), |a| letter_for(a, scale)),
                    }
                })
                .collect(),
            term,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpa::{default_scale, simple_scale};
    use crate::model::GradeKind;
    use serde_json::json;

    fn grade(id: &str, class_id: &str, score: f64, max: f64, weight: f64, date: &str) -> GradeItem {
        GradeItem {
            score,
            max,
            weight,
            date: date.into(),
            ..GradeItem::new(id, class_id, format!("Quiz {id}"))
        }
    }

    fn klass(id: &str, name: &str) -> ClassItem {
        ClassItem::new(id, name)
    }

    #[test]
    fn to_fixed_rounds_halves_up_like_javascript() {
        assert_eq!(js_to_fixed(82.25, 1), "82.3");
        assert_eq!(js_to_fixed(2.5, 0), "3");
        assert_eq!(js_to_fixed(0.125, 2), "0.13");
        // Not an exact half in binary: both languages round down.
        assert_eq!(js_to_fixed(1.005, 2), "1.00");
        assert_eq!(js_to_fixed(3.5, 2), "3.50");
        assert_eq!(js_to_fixed(-2.5, 0), "-3");
        assert_eq!(js_to_fixed(-0.04, 1), "0.0");
        assert_eq!(js_to_fixed(100.0, 1), "100.0");
    }

    #[test]
    fn js_string_matches_string_of_a_number() {
        assert_eq!(js_string(20.0), "20");
        assert_eq!(js_string(12.5), "12.5");
        assert_eq!(js_string(-0.0), "0");
        assert_eq!(js_string(0.1 + 0.2), "0.30000000000000004");
    }

    #[test]
    fn short_date_reads_a_local_day() {
        assert_eq!(short_date("2026-09-25"), "Fri, Sep 25");
        assert_eq!(short_date("2026-09-05T10:00:00Z"), "Sat, Sep 5");
        assert_eq!(short_date("someday"), "someday");
    }

    #[test]
    fn hero_before_and_after_grades() {
        let classes = [klass("c1", "Biology")];
        let empty = hero(&classes, &[], &default_scale(), "");
        assert_eq!(
            (empty.gpa.as_str(), empty.caption.as_str()),
            ("–", "Add your first grade to see your GPA.")
        );
        assert_eq!(empty.projected, None);

        let mut credited = klass("c2", "Chem");
        credited.extra.insert("credits".into(), json!(4));
        credited.extra.insert("goal".into(), json!(93));
        let grades = [grade("a", "c1", 85.0, 100.0, 50.0, "2026-09-01")];
        let h = hero(
            &[classes[0].clone(), credited],
            &grades,
            &default_scale(),
            " Fall 2026 ",
        );
        assert_eq!(h.gpa, "3.00");
        assert_eq!(h.caption, "Across 1 graded class, weighted by credit hours.");
        // B (3.0) × 1 credit and the A goal (4.0) × 4 credits → 3.80.
        assert_eq!(h.projected.as_deref(), Some("3.80"));
        assert_eq!(h.term, "Fall 2026");
    }

    #[test]
    fn selection_prefers_the_pick_then_graded_then_first() {
        let active = [klass("a", "Art"), klass("b", "Bio")];
        let mut old = klass("old", "Old");
        old.archived = true;
        let all = [active[0].clone(), active[1].clone(), old];
        let grades = [grade("g", "b", 1.0, 1.0, 1.0, "")];
        assert_eq!(selected(&active, &all, &grades, None).unwrap().id, "b");
        assert_eq!(selected(&active, &all, &[], None).unwrap().id, "a");
        assert_eq!(selected(&active, &all, &grades, Some("old")).unwrap().id, "old");
        assert_eq!(selected(&active, &all, &grades, Some("gone")).unwrap().id, "b");
        assert!(selected(&[], &[], &[], None).is_none());
    }

    #[test]
    fn class_lines_show_count_average_letter_and_bar() {
        let classes = [klass("c1", "Biology"), klass("c2", "Chem")];
        let grades = [
            grade("a", "c1", 18.0, 20.0, 50.0, "2026-09-01"),
            grade("b", "c1", 120.0, 100.0, 50.0, "2026-09-02"),
        ];
        let lines = by_class(&classes, &grades, &default_scale(), Some("c1"));
        assert_eq!(lines[0].count, "2 grades logged");
        assert_eq!(lines[0].average, "105.0%");
        assert_eq!(lines[0].letter, "A");
        assert_eq!(lines[0].bar, 100.0, "extra credit can't overfill the bar");
        assert!(lines[0].selected && !lines[1].selected);
        assert_eq!(
            (
                lines[1].count.as_str(),
                lines[1].average.as_str(),
                lines[1].letter.as_str()
            ),
            ("No grades yet", "—", "")
        );
    }

    #[test]
    fn goal_chips_offer_plain_letters_or_the_top_five() {
        let letters = |c: Vec<GoalChip>| c.into_iter().map(|c| c.letter).collect::<Vec<_>>();
        assert_eq!(letters(goal_chips(&default_scale(), None)), ["A", "B", "C", "D"]);
        // An A- goal from before stays visible, in band order, and is on.
        let kept = goal_chips(&default_scale(), Some(90.0));
        assert_eq!(letters(kept.clone()), ["A", "A-", "B", "C", "D"]);
        assert!(kept[1].on);
        let uk = crate::gpa::normalize_scale(&json!([
            { "letter": "First", "min": 70, "points": 4 },
            { "letter": "2:1", "min": 60, "points": 3 },
            { "letter": "2:2", "min": 50, "points": 2 },
            { "letter": "Third", "min": 40, "points": 1 },
            { "letter": "Pass", "min": 35, "points": 0.5 },
            { "letter": "Fail", "min": 0, "points": 0 },
        ]))
        .unwrap();
        assert_eq!(
            letters(goal_chips(&uk, None)),
            ["First", "2:1", "2:2", "Third", "Pass"]
        );
        assert_eq!(toggled_goal(Some(93.0), 93.0), None);
        assert_eq!(toggled_goal(None, 93.0), Some(93.0));
        assert_eq!(letters(goal_chips(&simple_scale(), None)), ["A", "B", "C", "D"]);
    }

    #[test]
    fn a_goal_is_saved_on_the_class_and_cleared_without_a_trace() {
        let set = with_goal(&klass("c", "Chem"), Some(93.0));
        assert_eq!(goal_of(&set), Some(93.0));
        let cleared = with_goal(&set, None);
        assert_eq!(goal_of(&cleared), None);
        assert!(!cleared.extra.contains_key("goal"), "no `goal: null` left behind");
    }

    #[test]
    fn advice_covers_every_goal_state() {
        let s = default_scale();
        let half = [grade("a", "c", 80.0, 100.0, 50.0, "")];
        assert!(goal_advice(&half, None, &s).starts_with("Pick a target"));
        assert_eq!(
            goal_advice(&half, Some(90.0), &s),
            "You need **100.0%** on the remaining 50% of the grade."
        );
        assert_eq!(
            goal_advice(&half, Some(73.0), &s),
            "You're on track for C. Keep remaining work above **66.0%** to hold it (the last 50% of the grade)."
        );
        let low = [grade("a", "c", 20.0, 100.0, 90.0, "")];
        assert!(goal_advice(&low, Some(90.0), &s).ends_with("only extra credit gets you there."));
        let banked = [grade("a", "c", 100.0, 100.0, 80.0, "")];
        assert_eq!(
            goal_advice(&banked, Some(70.0), &s),
            "Already locked in, even a zero on the remaining 20% keeps you there. 🎉"
        );
        let done = [grade("a", "c", 88.0, 100.0, 100.0, "")];
        assert_eq!(
            goal_advice(&done, Some(83.0), &s),
            "Everything's graded, you finished at 88.0%. Goal met. 🎉"
        );
        assert_eq!(
            goal_advice(&done, Some(93.0), &s),
            "Everything's graded, you finished at 88.0%, 5.0 points short."
        );
        let six: Vec<_> = (0..6)
            .map(|i| grade(&i.to_string(), "c", 9.0, 10.0, 20.0, ""))
            .collect();
        assert!(goal_advice(&six, None, &s).contains("add up to **120%**"));
        assert!(goal_advice(&six, Some(90.0), &s).contains("no \u{201c}remaining\u{201d} left"));
    }

    #[test]
    fn advice_escapes_a_custom_letter() {
        let scale =
            crate::gpa::normalize_scale(&json!([{ "letter": "A*", "min": 70, "points": 4 }])).unwrap();
        let g = [grade("a", "c", 90.0, 100.0, 50.0, "")];
        assert!(goal_advice(&g, Some(70.0), &scale).starts_with("You're on track for A\\*."));
    }

    #[test]
    fn panel_and_grade_lines_read_like_the_web() {
        let mut c = klass("c1", "Biology");
        c.short = "BIO".into();
        c.extra.insert("credits".into(), json!(4));
        let mut exam = grade("e", "c1", 41.0, 50.0, 30.0, "2026-10-14");
        exam.kind = Some(GradeKind::Exam);
        let grades = [
            grade("q", "c1", 17.5, 20.0, 12.5, "2026-09-25"),
            exam,
            grade("x", "other", 1.0, 1.0, 1.0, ""),
        ];
        let p = panel(&c, &grades, &default_scale());
        assert_eq!(p.sub, "83.6% average · BIO · 4 cr");
        assert_eq!(p.average, "83.6%");
        assert!((p.bar - 83.6).abs() < 0.1);
        assert_eq!(p.note, "Weighted average of 2 results. 4 credits.");
        let empty = panel(&klass("c2", "Art"), &grades, &default_scale());
        assert_eq!((empty.average.as_str(), empty.bar), ("—", 0.0));
        assert_eq!(empty.note, "Nothing logged yet.");
        assert_eq!((p.letter.as_str(), p.points.as_str()), ("B", "3.0 pts"));
        assert_eq!(p.lines.len(), 2);
        let first = &p.lines[0];
        assert_eq!((first.id.as_str(), first.kind.as_str()), ("e", "Exam"));
        assert_eq!(first.detail, "Wed, Oct 14 · weight 30%");
        assert_eq!((first.score.as_str(), first.percent.as_str()), ("41/50", "82%"));
        assert_eq!(p.lines[1].score, "17.5/20");
        let bare = panel(&klass("n", "New"), &[], &default_scale());
        assert_eq!(
            (bare.sub.as_str(), bare.letter.as_str(), bare.points.as_str()),
            ("No grades logged yet", "", "")
        );
    }

    #[test]
    fn past_terms_group_archived_classes_with_grades() {
        let archived = |id: &str, term: Option<&str>| {
            let mut c = klass(id, id);
            c.archived = true;
            if let Some(t) = term {
                c.extra.insert("term".into(), json!(t));
            }
            c
        };
        let all = [
            klass("now", "Now"),
            archived("a", Some("Spring 2026")),
            archived("b", None),
            archived("c", Some("Spring 2026")),
            archived("empty", Some("Spring 2026")),
        ];
        let grades = [
            grade("1", "a", 95.0, 100.0, 100.0, ""),
            grade("2", "b", 75.0, 100.0, 100.0, ""),
            grade("3", "c", 85.0, 100.0, 100.0, ""),
            grade("4", "now", 50.0, 100.0, 100.0, ""),
        ];
        let terms = past_terms(&all, &grades, &default_scale());
        assert_eq!(
            terms.iter().map(|t| t.term.as_str()).collect::<Vec<_>>(),
            ["Spring 2026", "Earlier"]
        );
        assert_eq!(terms[0].gpa, "3.50 GPA");
        assert_eq!(terms[0].classes.len(), 2, "a class with no grades isn't listed");
        assert_eq!(
            (
                terms[1].classes[0].detail.as_str(),
                terms[1].classes[0].letter.as_str()
            ),
            ("1 grade · 75.0%", "C")
        );
    }
}

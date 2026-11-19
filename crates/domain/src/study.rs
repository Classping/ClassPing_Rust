//! Study sessions: the shape of a focus session, the timer that walks it, and
//! the record a finished focus block leaves behind.
//!
//! Web contract:
//! - `lib/study.ts` (plans, Pomodoro rules) with `lib/study.test.ts` ported;
//! - `lib/planning.ts` (`StudySession`, `normalizeStudySessions`,
//!   `studyMinutes`);
//! - `components/StudyTimer.tsx` (the setup → running → paused → done
//!   machine and every string it shows).
//!
//! The web's countdown is derived from a wall-clock deadline rather than
//! decremented on a tick, so a laptop that sleeps mid-block still reports how
//! long the block really ran. [`Timer`] keeps that property: it stores the
//! moment the block ends and every call takes `now_ms`. Only `main.rs` reads
//! the clock.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/* ── plans (lib/study.ts) ────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Focus,
    Break,
}

/// One timed block of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StudyBlock {
    pub kind: BlockKind,
    pub minutes: u32,
    /// True for the longer break earned after a run of focus blocks.
    pub long: bool,
}

impl StudyBlock {
    const fn focus(minutes: u32) -> Self {
        Self {
            kind: BlockKind::Focus,
            minutes,
            long: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PomodoroConfig {
    /// Minutes of work per focus block.
    pub focus: u32,
    pub short_break: u32,
    pub long_break: u32,
    /// How many focus blocks the whole session contains.
    pub rounds: u32,
}

/// The web's `Partial<PomodoroConfig>`: any field may be missing or
/// fractional until [`normalize_config`] settles it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ConfigInput {
    pub focus: Option<f64>,
    pub short_break: Option<f64>,
    pub long_break: Option<f64>,
    pub rounds: Option<f64>,
}

/// The classic 25/5/15, four rounds: the one people have heard of.
pub const DEFAULT_POMODORO: PomodoroConfig = PomodoroConfig {
    focus: 25,
    short_break: 5,
    long_break: 15,
    rounds: 4,
};

/// A long break replaces the short one after this many focus blocks.
pub const ROUNDS_PER_LONG_BREAK: u32 = 4;
pub const MAX_ROUNDS: u32 = 8;
/// A "focus block" of more than four hours isn't one.
pub const MAX_BLOCK_MINUTES: u32 = 240;

/// JavaScript's `Math.round`: halves go up, towards +∞.
fn js_round(n: f64) -> f64 {
    (n + 0.5).floor()
}

/// `clamp` from lib/study.ts: round, then hold inside `lo..=hi`.
fn clamp(n: f64, lo: u32, hi: u32) -> u32 {
    let r = js_round(n);
    if r.is_nan() || r < f64::from(lo) {
        lo
    } else if r > f64::from(hi) {
        hi
    } else {
        // In range and whole, so the cast is exact.
        r as u32
    }
}

pub fn normalize_config(c: ConfigInput) -> PomodoroConfig {
    let d = DEFAULT_POMODORO;
    PomodoroConfig {
        focus: clamp(c.focus.unwrap_or(f64::from(d.focus)), 1, MAX_BLOCK_MINUTES),
        short_break: clamp(c.short_break.unwrap_or(f64::from(d.short_break)), 1, 60),
        long_break: clamp(c.long_break.unwrap_or(f64::from(d.long_break)), 1, 60),
        rounds: clamp(c.rounds.unwrap_or(f64::from(d.rounds)), 1, MAX_ROUNDS),
    }
}

impl From<PomodoroConfig> for ConfigInput {
    fn from(c: PomodoroConfig) -> Self {
        Self {
            focus: Some(f64::from(c.focus)),
            short_break: Some(f64::from(c.short_break)),
            long_break: Some(f64::from(c.long_break)),
            rounds: Some(f64::from(c.rounds)),
        }
    }
}

/// Expand a config into the blocks to run, in order.
///
/// No trailing break: the session ends on the work. The long break lands
/// after every fourth focus block, but only when more work follows.
pub fn build_plan(config: PomodoroConfig) -> Vec<StudyBlock> {
    let c = normalize_config(config.into());
    let mut plan = Vec::new();
    for i in 1..=c.rounds {
        plan.push(StudyBlock::focus(c.focus));
        if i == c.rounds {
            break; // the session ends on work
        }
        let long = i % ROUNDS_PER_LONG_BREAK == 0;
        plan.push(StudyBlock {
            kind: BlockKind::Break,
            minutes: if long { c.long_break } else { c.short_break },
            long,
        });
    }
    plan
}

/// A single timed block, so the timer runs one code path for both modes.
pub fn single_plan(minutes: f64) -> Vec<StudyBlock> {
    vec![StudyBlock::focus(clamp(minutes, 1, MAX_BLOCK_MINUTES))]
}

/// Minutes of *focus* in the first `count` blocks. Breaks are excluded:
/// resting is part of the method, but it isn't what's being rewarded.
pub fn focus_minutes_done(plan: &[StudyBlock], count: i64) -> u32 {
    let n = usize::try_from(count.max(0))
        .unwrap_or(usize::MAX)
        .min(plan.len());
    plan[..n]
        .iter()
        .filter(|b| b.kind == BlockKind::Focus)
        .map(|b| b.minutes)
        .sum()
}

/// Wall-clock length of the whole plan, breaks included.
pub fn plan_minutes(plan: &[StudyBlock]) -> u32 {
    plan.iter().map(|b| b.minutes).sum()
}

/// How many focus blocks are in the plan, for "round 2 of 4".
pub fn focus_count(plan: &[StudyBlock]) -> usize {
    plan.iter().filter(|b| b.kind == BlockKind::Focus).count()
}

/// Which focus block `index` is, 1-based. Breaks report the round they follow.
pub fn round_at(plan: &[StudyBlock], index: usize) -> usize {
    plan.iter()
        .take(index.saturating_add(1))
        .filter(|b| b.kind == BlockKind::Focus)
        .count()
}

/* ── readouts (StudyTimer.tsx) ───────────────────────────────────────── */

/// `3671 → "1:01:11"`, `125 → "2:05"`. Partial seconds round up, so the
/// display shows 0:00 only once the block has really ended.
pub fn clock(total_seconds: f64) -> String {
    let s = total_seconds.max(0.0).ceil() as u64;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

/// `"1h 55m"`: the wall-clock cost of committing to a plan.
pub fn span(minutes: u32) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    match (h, m) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/* ── the record (lib/planning.ts) ────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StudyMode {
    /// One block (the web's "single" mode is stored as "timer").
    #[default]
    Timer,
    Pomodoro,
}

impl StudyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Timer => "timer",
            Self::Pomodoro => "pomodoro",
        }
    }

    /// Anything but `"pomodoro"` is a plain timer, as on the web.
    pub fn parse(s: &str) -> Self {
        if s == "pomodoro" {
            Self::Pomodoro
        } else {
            Self::Timer
        }
    }
}

/// One completed focus block. Breaks are never study records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudySession {
    pub id: String,
    pub task_id: Option<String>,
    pub class_id: Option<String>,
    pub minutes: u32,
    /// Epoch milliseconds.
    pub completed_at: i64,
    pub mode: StudyMode,
}

/// JavaScript's `Number(x)` for the values JSON can hold.
fn js_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        Some(_) => f64::NAN,
    }
}

/// Read stored or imported sessions forgivingly: a row that isn't one is
/// dropped, never fatal.
///
/// One deliberate difference from the web: a non-numeric `minutes` (NaN after
/// `Number`) slips through the web's `< 1 || > 240` check, but NaN can't be
/// stored or serialised, so it is dropped here.
pub fn normalize_study_sessions(raw: &Value) -> Vec<StudySession> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
    items
        .iter()
        .filter_map(|value| {
            let s = value.as_object()?;
            let id = s.get("id")?.as_str()?.to_owned();
            let minutes = js_round(js_number(s.get("minutes")));
            let completed_at = js_number(s.get("completedAt"));
            if !(1.0..=f64::from(MAX_BLOCK_MINUTES)).contains(&minutes) || !completed_at.is_finite() {
                return None;
            }
            Some(StudySession {
                id,
                task_id: text(s.get("taskId")),
                class_id: text(s.get("classId")),
                minutes: minutes as u32,
                // Epoch milliseconds fit an i64 for the next 290 million years.
                completed_at: completed_at as i64,
                mode: StudyMode::parse(s.get("mode").and_then(Value::as_str).unwrap_or("")),
            })
        })
        .collect()
}

/// Which sessions [`study_minutes`] counts. Empty matches everything.
#[derive(Debug, Clone, Copy, Default)]
pub struct StudyMatch<'a> {
    pub task_id: Option<&'a str>,
    pub class_id: Option<&'a str>,
    pub since: Option<i64>,
}

/// Total focused minutes over the sessions that match.
pub fn study_minutes(sessions: &[StudySession], m: StudyMatch<'_>) -> u32 {
    sessions
        .iter()
        .filter(|s| m.task_id.is_none_or(|id| s.task_id.as_deref() == Some(id)))
        .filter(|s| m.class_id.is_none_or(|id| s.class_id.as_deref() == Some(id)))
        // The web skips the check when `since` is 0 (falsy); so does this.
        .filter(|s| m.since.is_none_or(|t| t == 0 || s.completed_at >= t))
        .map(|s| s.minutes)
        .sum()
}

/// The task editor's line about focus time ("40 min recorded").
pub fn focused_label(minutes: u32) -> String {
    if minutes == 0 {
        "No sessions yet".into()
    } else {
        format!("{minutes} min recorded")
    }
}

/* ── the timer (components/StudyTimer.tsx) ───────────────────────────── */

/// The quick picks, for both one block and a Pomodoro focus block.
pub const PRESETS: [u32; 4] = [15, 25, 45, 60];
pub const ROUND_CHOICES: [u32; 4] = [2, 3, 4, 6];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Setup,
    Running,
    Paused,
    Done,
}

/// What a block ending means for the rest of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advance {
    /// A focus block that ran to the end: record it. Fired per block, so a
    /// student who stops after three rounds of four keeps those three.
    pub focus_minutes: Option<u32>,
    pub mode: StudyMode,
    /// The notification the web shows (`showReminder`), for the OS notifier.
    pub title: String,
    pub body: String,
}

/// One study session for one task, walked over a plan of blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timer {
    pub phase: Phase,
    pub mode: StudyMode,
    /// The one-block length being set up.
    pub minutes: u32,
    pub config: PomodoroConfig,
    /// What the "Or set" field holds, so a half-typed number isn't lost.
    pub minutes_text: String,
    plan: Vec<StudyBlock>,
    index: usize,
    /// While running: when the block ends (epoch ms). Otherwise unused.
    end_at_ms: i64,
    /// While paused or done: what's left of the block, in ms.
    left_ms: i64,
    /// Focus mode: everything but the block hidden.
    pub zen: bool,
}

impl Default for Timer {
    fn default() -> Self {
        Self {
            phase: Phase::Setup,
            mode: StudyMode::Timer,
            minutes: 25,
            config: DEFAULT_POMODORO,
            minutes_text: "25".into(),
            plan: single_plan(25.0),
            index: 0,
            end_at_ms: 0,
            left_ms: 25 * 60_000,
            zen: false,
        }
    }
}

fn block_ms(b: &StudyBlock) -> i64 {
    i64::from(b.minutes) * 60_000
}

impl Timer {
    /// The plan the setup screen describes, before it's committed to.
    pub fn preview_plan(&self) -> Vec<StudyBlock> {
        match self.mode {
            StudyMode::Timer => single_plan(f64::from(self.minutes)),
            StudyMode::Pomodoro => build_plan(self.config),
        }
    }

    pub fn plan(&self) -> &[StudyBlock] {
        &self.plan
    }

    pub fn index(&self) -> usize {
        self.index
    }

    fn block(&self) -> StudyBlock {
        self.plan
            .get(self.index)
            .or_else(|| self.plan.first())
            .copied()
            .unwrap_or(StudyBlock::focus(1))
    }

    pub fn is_break(&self) -> bool {
        self.block().kind == BlockKind::Break
    }

    /// Pick a preset length (one block).
    pub fn set_minutes(&mut self, minutes: u32) {
        self.minutes = minutes.clamp(1, MAX_BLOCK_MINUTES);
        self.minutes_text = self.minutes.to_string();
    }

    /// The "Or set" field. Like the web's number input, a value that isn't a
    /// number leaves the length alone; anything else is rounded and clamped.
    pub fn type_minutes(&mut self, text: &str) {
        self.minutes_text = text.to_owned();
        if let Ok(v) = text.trim().parse::<f64>()
            && v.is_finite()
        {
            self.minutes = clamp(v, 1, MAX_BLOCK_MINUTES);
        }
    }

    pub fn set_focus(&mut self, minutes: u32) {
        self.config.focus = minutes;
    }

    pub fn set_rounds(&mut self, rounds: u32) {
        self.config.rounds = rounds;
    }

    pub fn start(&mut self, now_ms: i64) {
        self.plan = self.preview_plan();
        self.index = 0;
        let first = self.block();
        self.end_at_ms = now_ms + block_ms(&first);
        self.left_ms = block_ms(&first);
        self.phase = Phase::Running;
    }

    pub fn pause(&mut self, now_ms: i64) {
        if self.phase == Phase::Running {
            self.left_ms = (self.end_at_ms - now_ms).max(0);
            self.phase = Phase::Paused;
        }
    }

    pub fn resume(&mut self, now_ms: i64) {
        if self.phase == Phase::Paused {
            self.end_at_ms = now_ms + self.left_ms;
            self.phase = Phase::Running;
        }
    }

    /// Pause or resume, whichever applies: the main button and Space.
    pub fn toggle(&mut self, now_ms: i64) {
        match self.phase {
            Phase::Running => self.pause(now_ms),
            Phase::Paused => self.resume(now_ms),
            Phase::Setup | Phase::Done => {}
        }
    }

    /// Stop, or "Another session": back to setup, choices kept.
    pub fn reset(&mut self) {
        self.phase = Phase::Setup;
        self.zen = false;
        self.index = 0;
    }

    /// Milliseconds left in the current block at `now_ms`.
    pub fn remaining_ms(&self, now_ms: i64) -> i64 {
        match self.phase {
            Phase::Running => (self.end_at_ms - now_ms).max(0),
            Phase::Setup => block_ms(&self.preview_plan()[0]),
            Phase::Paused | Phase::Done => self.left_ms,
        }
    }

    /// The half-second tick. When the block has run out, credit it and move
    /// on by itself, so a laptop left alone doesn't stall at 0:00 and report a
    /// long session that was mostly a stalled screen.
    ///
    /// One block per call, as on the web: after a sleep the next block starts
    /// from `now`, not from when the last one would have ended.
    pub fn tick(&mut self, now_ms: i64, title: &str) -> Option<Advance> {
        if self.phase != Phase::Running || self.end_at_ms - now_ms > 0 {
            return None;
        }
        let finished = self.block();
        let focus_minutes = (finished.kind == BlockKind::Focus).then_some(finished.minutes);
        let next_index = self.index + 1;
        let Some(next) = self.plan.get(next_index).copied() else {
            self.left_ms = 0;
            self.phase = Phase::Done;
            self.zen = false;
            return Some(Advance {
                focus_minutes,
                mode: self.mode,
                title: "Session complete".into(),
                body: format!("{} on “{title}”. Nice work.", span(plan_minutes(&self.plan))),
            });
        };
        self.index = next_index;
        self.end_at_ms = now_ms + block_ms(&next);
        self.left_ms = block_ms(&next);
        let (title_line, body) = match (next.kind, next.long) {
            (BlockKind::Break, true) => (
                "Long break".to_owned(),
                format!("{} minutes off. Stand up.", next.minutes),
            ),
            (BlockKind::Break, false) => (
                "Break time".to_owned(),
                format!("{} minutes off. Stand up.", next.minutes),
            ),
            (BlockKind::Focus, _) => (
                format!(
                    "Round {} of {}",
                    round_at(&self.plan, next_index),
                    focus_count(&self.plan)
                ),
                format!("{} more minutes on “{title}”.", next.minutes),
            ),
        };
        Some(Advance {
            focus_minutes,
            mode: self.mode,
            title: title_line,
            body,
        })
    }

    /// Esc: leave focus mode first, since that's the layer on screen.
    /// Returns true when the sheet itself should close.
    pub fn escape(&mut self) -> bool {
        if self.zen {
            self.zen = false;
            false
        } else {
            true
        }
    }

    /// Everything the sheet shows at `now_ms`.
    pub fn view(&self, now_ms: i64, task_title: &str) -> TimerView {
        let plan = if self.phase == Phase::Setup {
            self.preview_plan()
        } else {
            self.plan.clone()
        };
        let rounds = focus_count(&plan);
        let in_session = matches!(self.phase, Phase::Running | Phase::Paused);
        let is_break = in_session && self.is_break();
        let remaining = self.remaining_ms(now_ms);
        let total = block_ms(&self.block()).max(1);
        let progress = if self.phase == Phase::Setup {
            0.0
        } else {
            1.0 - (remaining as f64 / total as f64).min(1.0)
        };
        let round_line = if rounds > 1 {
            format!("Round {} of {rounds}", round_at(&plan, self.index))
        } else {
            "Focus".into()
        };
        let preview = self.preview_plan();
        TimerView {
            eyebrow: match self.phase {
                Phase::Done => "Session complete".into(),
                _ if is_break => "Break".into(),
                _ => "Working on".into(),
            },
            title: if is_break {
                "Rest".into()
            } else {
                task_title.to_owned()
            },
            clock: clock(remaining as f64 / 1000.0),
            clock_caption: match self.phase {
                Phase::Paused => "Paused".into(),
                _ if is_break => "break".into(),
                _ => "left".into(),
            },
            progress: progress as f32,
            is_break,
            zen_heading: if is_break { "Break".into() } else { round_line },
            done_line: format!("{} done", span(plan_minutes(&self.plan))),
            dots: if rounds > 1 && in_session {
                plan.iter()
                    .enumerate()
                    .filter(|(_, b)| b.kind == BlockKind::Focus)
                    .map(|(i, _)| match i.cmp(&self.index) {
                        std::cmp::Ordering::Less => Dot::Done,
                        std::cmp::Ordering::Equal => Dot::Current,
                        std::cmp::Ordering::Greater => Dot::Ahead,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            pomodoro_summary: format!(
                "{} × {} min, {} min breaks, {} in all",
                self.config.rounds,
                self.config.focus,
                self.config.short_break,
                span(plan_minutes(&build_plan(self.config)))
            ),
            start_label: match self.mode {
                StudyMode::Timer => format!("Start {} minutes", self.minutes),
                StudyMode::Pomodoro => {
                    format!("Start {} rounds", normalize_config(self.config.into()).rounds)
                }
            },
            preview_minutes: plan_minutes(&preview),
            toggle_label: if self.phase == Phase::Running {
                "Pause".into()
            } else {
                "Resume".into()
            },
        }
    }
}

/// A round marker under the title: done, the one running, or still ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Done,
    Current,
    Ahead,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimerView {
    /// "Working on", "Break", "Session complete".
    pub eyebrow: String,
    pub title: String,
    pub clock: String,
    /// "left", "break" or "Paused".
    pub clock_caption: String,
    /// How much of the block has gone, 0–1, for the ring.
    pub progress: f32,
    pub is_break: bool,
    /// Focus mode's small heading: "Round 2 of 4", "Focus" or "Break".
    pub zen_heading: String,
    /// "1h 55m done".
    pub done_line: String,
    pub dots: Vec<Dot>,
    /// "4 × 25 min, 5 min breaks, 1h 55m in all".
    pub pomodoro_summary: String,
    pub start_label: String,
    pub preview_minutes: u32,
    /// "Pause" or "Resume".
    pub toggle_label: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kinds(rounds: u32) -> Vec<BlockKind> {
        build_plan(PomodoroConfig {
            rounds,
            ..DEFAULT_POMODORO
        })
        .iter()
        .map(|b| b.kind)
        .collect()
    }

    fn pomodoro(rounds: u32) -> Vec<StudyBlock> {
        build_plan(PomodoroConfig {
            rounds,
            ..DEFAULT_POMODORO
        })
    }

    // ── lib/study.test.ts: buildPlan ──

    #[test]
    fn is_a_single_focus_block_for_one_round() {
        assert_eq!(pomodoro(1), vec![StudyBlock::focus(25)]);
    }

    #[test]
    fn alternates_focus_and_break() {
        use BlockKind::{Break, Focus};
        assert_eq!(kinds(3), vec![Focus, Break, Focus, Break, Focus]);
    }

    #[test]
    fn never_ends_on_a_break() {
        for r in 1..=8 {
            assert_eq!(kinds(r).last(), Some(&BlockKind::Focus));
        }
    }

    #[test]
    fn gives_the_long_break_after_the_fourth_focus_block() {
        let plan = pomodoro(5);
        let breaks: Vec<_> = plan.iter().filter(|b| b.kind == BlockKind::Break).collect();
        assert_eq!(
            breaks.iter().map(|b| b.minutes).collect::<Vec<_>>(),
            vec![5, 5, 5, 15]
        );
        assert!(breaks.last().unwrap().long);
    }

    #[test]
    fn drops_the_long_break_when_the_fourth_round_is_the_last() {
        let plan = pomodoro(4);
        assert!(!plan.iter().any(|b| b.long));
        assert_eq!(plan.len(), 7);
    }

    #[test]
    fn runs_the_full_ladder_at_the_maximum_round_count() {
        let plan = pomodoro(8);
        assert_eq!(plan.iter().filter(|b| b.long).count(), 1);
        assert_eq!(plan_minutes(&plan), 8 * 25 + 6 * 5 + 15);
        assert_eq!(plan_minutes(&pomodoro(9)), plan_minutes(&plan));
    }

    // ── normalizeConfig ──

    #[test]
    fn fills_in_the_defaults_for_anything_missing() {
        assert_eq!(normalize_config(ConfigInput::default()), DEFAULT_POMODORO);
    }

    #[test]
    fn clamps_rounds_and_block_lengths_into_range() {
        let with = |f: fn(&mut ConfigInput)| {
            let mut c = ConfigInput::default();
            f(&mut c);
            normalize_config(c)
        };
        assert_eq!(with(|c| c.rounds = Some(99.0)).rounds, 8);
        assert_eq!(with(|c| c.rounds = Some(0.0)).rounds, 1);
        assert_eq!(with(|c| c.focus = Some(9999.0)).focus, 240);
        assert_eq!(with(|c| c.short_break = Some(0.0)).short_break, 1);
        assert_eq!(with(|c| c.long_break = Some(600.0)).long_break, 60);
    }

    #[test]
    fn rounds_fractional_input() {
        let c = normalize_config(ConfigInput {
            focus: Some(25.6),
            ..ConfigInput::default()
        });
        assert_eq!(c.focus, 26);
    }

    // ── focusMinutesDone ──

    #[test]
    fn focus_minutes_done_is_zero_before_anything_finishes() {
        assert_eq!(focus_minutes_done(&pomodoro(3), 0), 0);
    }

    #[test]
    fn counts_focus_minutes_only() {
        let plan = pomodoro(3);
        assert_eq!(focus_minutes_done(&plan, 2), 25);
        assert_eq!(focus_minutes_done(&plan, 3), 50);
        assert_eq!(focus_minutes_done(&plan, plan.len() as i64), 75);
    }

    #[test]
    fn saturates_rather_than_overcounting_past_the_end() {
        let plan = pomodoro(3);
        assert_eq!(focus_minutes_done(&plan, 999), 75);
        assert_eq!(focus_minutes_done(&plan, -5), 0);
    }

    // ── plan readouts ──

    #[test]
    fn reports_wall_clock_length_including_breaks() {
        assert_eq!(plan_minutes(&pomodoro(4)), 4 * 25 + 3 * 5);
    }

    #[test]
    fn counts_the_focus_blocks() {
        assert_eq!(focus_count(&pomodoro(4)), 4);
    }

    #[test]
    fn numbers_rounds_with_a_break_reporting_the_round_it_follows() {
        let plan = pomodoro(3);
        let rounds: Vec<_> = (0..plan.len()).map(|i| round_at(&plan, i)).collect();
        assert_eq!(rounds, vec![1, 1, 2, 2, 3]);
    }

    // ── singlePlan ──

    #[test]
    fn single_plan_is_one_focus_block_of_the_given_length() {
        assert_eq!(single_plan(45.0), vec![StudyBlock::focus(45)]);
    }

    #[test]
    fn single_plan_clamps_to_the_same_ceiling() {
        assert_eq!(single_plan(9999.0)[0].minutes, 240);
        assert_eq!(single_plan(0.0)[0].minutes, 1);
    }

    // ── StudyTimer.tsx readouts ──

    #[test]
    fn clock_and_span_read_like_the_web() {
        assert_eq!(clock(3671.0), "1:01:11");
        assert_eq!(clock(125.0), "2:05");
        assert_eq!(clock(124.2), "2:05");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(span(45), "45 min");
        assert_eq!(span(120), "2h");
        assert_eq!(span(115), "1h 55m");
    }

    // ── lib/planning.ts ──

    #[test]
    fn normalizes_sessions_forgivingly() {
        let raw = json!([
            {"id": "a", "taskId": "t1", "classId": null, "minutes": 25, "completedAt": 1000, "mode": "pomodoro"},
            {"id": "b", "minutes": "24.6", "completedAt": 5},
            {"id": "c", "minutes": 0, "completedAt": 1},
            {"id": "d", "minutes": 241, "completedAt": 1},
            {"id": "e", "minutes": 10},
            {"minutes": 10, "completedAt": 1},
            {"id": "f", "minutes": "abc", "completedAt": 1},
            "nope"
        ]);
        let out = normalize_study_sessions(&raw);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].mode, StudyMode::Pomodoro);
        assert_eq!(out[0].task_id.as_deref(), Some("t1"));
        assert_eq!(out[0].class_id, None);
        assert_eq!(out[1].minutes, 25);
        assert_eq!(out[1].mode, StudyMode::Timer);
        assert!(normalize_study_sessions(&json!({"id": "x"})).is_empty());
    }

    #[test]
    fn sessions_serialise_in_the_web_shape() {
        let s = &normalize_study_sessions(&json!([
            {"id": "a", "taskId": null, "classId": "c", "minutes": 25, "completedAt": 7, "mode": "timer"}
        ]))[0];
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            json!({"id": "a", "taskId": null, "classId": "c", "minutes": 25, "completedAt": 7, "mode": "timer"})
        );
    }

    #[test]
    fn study_minutes_matches_task_class_and_since() {
        let sessions = normalize_study_sessions(&json!([
            {"id": "a", "taskId": "t1", "classId": "c1", "minutes": 25, "completedAt": 100},
            {"id": "b", "taskId": "t1", "classId": "c1", "minutes": 15, "completedAt": 300},
            {"id": "c", "taskId": "t2", "classId": "c2", "minutes": 45, "completedAt": 200}
        ]));
        let all = StudyMatch::default();
        assert_eq!(study_minutes(&sessions, all), 85);
        let t1 = StudyMatch {
            task_id: Some("t1"),
            ..all
        };
        assert_eq!(study_minutes(&sessions, t1), 40);
        let c2 = StudyMatch {
            class_id: Some("c2"),
            ..all
        };
        assert_eq!(study_minutes(&sessions, c2), 45);
        let recent = StudyMatch {
            since: Some(150),
            ..all
        };
        assert_eq!(study_minutes(&sessions, recent), 60);
        let zero = StudyMatch {
            since: Some(0),
            ..all
        };
        assert_eq!(study_minutes(&sessions, zero), 85);
        assert_eq!(focused_label(0), "No sessions yet");
        assert_eq!(focused_label(40), "40 min recorded");
    }

    // ── the timer ──

    const MIN: i64 = 60_000;

    #[test]
    fn a_single_block_counts_down_from_the_wall_clock() {
        let mut t = Timer::default();
        t.set_minutes(15);
        t.start(0);
        let v = t.view(MIN, "Essay");
        assert_eq!(v.clock, "14:00");
        assert_eq!(v.eyebrow, "Working on");
        assert_eq!(v.title, "Essay");
        assert!((v.progress - 1.0 / 15.0).abs() < 1e-6);
        assert_eq!(t.tick(14 * MIN, "Essay"), None);
        let done = t.tick(15 * MIN, "Essay").unwrap();
        assert_eq!(done.focus_minutes, Some(15));
        assert_eq!(done.title, "Session complete");
        assert_eq!(done.body, "15 min on “Essay”. Nice work.");
        assert_eq!(t.phase, Phase::Done);
        assert_eq!(t.view(16 * MIN, "Essay").done_line, "15 min done");
        // Done is final: further ticks credit nothing twice.
        assert_eq!(t.tick(99 * MIN, "Essay"), None);
    }

    #[test]
    fn pausing_freezes_the_block_and_resuming_restarts_the_clock() {
        let mut t = Timer::default();
        t.start(0);
        t.pause(10 * MIN);
        assert_eq!(t.view(50 * MIN, "x").clock, "15:00");
        assert_eq!(t.view(50 * MIN, "x").clock_caption, "Paused");
        assert_eq!(t.tick(50 * MIN, "x"), None);
        t.resume(50 * MIN);
        assert_eq!(t.view(51 * MIN, "x").clock, "14:00");
        assert!(t.tick(65 * MIN, "x").is_some());
    }

    #[test]
    fn a_pomodoro_walks_focus_and_breaks_crediting_only_focus() {
        let mut t = Timer {
            mode: StudyMode::Pomodoro,
            ..Timer::default()
        };
        t.set_rounds(2);
        assert_eq!(t.view(0, "x").start_label, "Start 2 rounds");
        assert_eq!(
            t.view(0, "x").pomodoro_summary,
            "2 × 25 min, 5 min breaks, 55 min in all"
        );
        t.start(0);
        assert_eq!(t.view(0, "x").dots, vec![Dot::Current, Dot::Ahead]);
        let a = t.tick(25 * MIN, "Lab").unwrap();
        assert_eq!((a.focus_minutes, a.mode), (Some(25), StudyMode::Pomodoro));
        assert_eq!(
            (a.title.as_str(), a.body.as_str()),
            ("Break time", "5 minutes off. Stand up.")
        );
        let v = t.view(26 * MIN, "Lab");
        assert_eq!(
            (v.eyebrow.as_str(), v.title.as_str(), v.clock_caption.as_str()),
            ("Break", "Rest", "break")
        );
        assert!(v.is_break);
        assert_eq!(v.zen_heading, "Break");
        let b = t.tick(30 * MIN, "Lab").unwrap();
        assert_eq!(b.focus_minutes, None);
        assert_eq!(
            (b.title.as_str(), b.body.as_str()),
            ("Round 2 of 2", "25 more minutes on “Lab”.")
        );
        assert_eq!(t.view(31 * MIN, "Lab").dots, vec![Dot::Done, Dot::Current]);
        assert_eq!(t.view(31 * MIN, "Lab").zen_heading, "Round 2 of 2");
        let c = t.tick(55 * MIN, "Lab").unwrap();
        assert_eq!(c.focus_minutes, Some(25));
        assert_eq!(c.body, "55 min on “Lab”. Nice work.");
    }

    #[test]
    fn the_long_break_is_announced_as_one() {
        let mut t = Timer {
            mode: StudyMode::Pomodoro,
            ..Timer::default()
        };
        t.set_rounds(6);
        t.set_focus(15);
        t.start(0);
        let mut at = 0;
        let mut titles = Vec::new();
        while t.phase == Phase::Running {
            at += MIN;
            if let Some(a) = t.tick(at, "x") {
                titles.push(a.title);
            }
        }
        assert!(titles.contains(&"Long break".to_owned()));
        assert_eq!(titles.last().map(String::as_str), Some("Session complete"));
    }

    #[test]
    fn after_a_sleep_one_block_advances_per_tick_from_now() {
        let mut t = Timer {
            mode: StudyMode::Pomodoro,
            ..Timer::default()
        };
        t.set_rounds(2);
        t.start(0);
        // Asleep for two hours: the first focus block is credited, and the
        // break starts now rather than being skipped in absentia.
        assert_eq!(t.tick(120 * MIN, "x").unwrap().focus_minutes, Some(25));
        assert_eq!(t.view(120 * MIN, "x").clock, "5:00");
    }

    #[test]
    fn typed_minutes_round_and_clamp_and_ignore_junk() {
        let mut t = Timer::default();
        t.type_minutes("44.5");
        assert_eq!(t.minutes, 45);
        t.type_minutes("abc");
        assert_eq!((t.minutes, t.minutes_text.as_str()), (45, "abc"));
        t.type_minutes("999");
        assert_eq!(t.minutes, 240);
        assert_eq!(t.view(0, "x").start_label, "Start 240 minutes");
        assert_eq!(t.view(0, "x").clock, "4:00:00");
    }

    #[test]
    fn stop_returns_to_setup_and_escape_leaves_focus_mode_first() {
        let mut t = Timer::default();
        t.start(0);
        t.zen = true;
        assert!(!t.escape());
        assert!(!t.zen);
        assert!(t.escape());
        t.reset();
        assert_eq!(t.phase, Phase::Setup);
        assert_eq!(t.view(0, "x").progress, 0.0);
    }
}

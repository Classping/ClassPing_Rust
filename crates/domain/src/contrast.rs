//! WCAG 2.x contrast maths, so tests can check the design tokens without a
//! window. Port of the web's `lib/contrast.ts`; the token check mirrors
//! `lib/contrast-tokens.test.ts`, but reads the desktop's own `ui/theme.slint`.
//!
//! Why compositing matters: a translucent background like the dark theme's
//! subject wash has no contrast of its own. What the eye sees is that colour
//! blended over whatever sits beneath it, so blend first, then measure.

/// A colour with straight alpha, channels 0–255, alpha 0–1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

/// AA for normal-size text. Large text (≥24px, or ≥18.66px bold) needs 3.
pub const AA_NORMAL: f64 = 4.5;
pub const AA_LARGE: f64 = 3.0;

/// Parse Slint's `#RRGGBB` or `#RRGGBBAA`.
pub fn parse_hex(value: &str) -> Option<Rgba> {
    let hex = value.trim().strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(f64::from);
    Some(Rgba {
        r: byte(0)?,
        g: byte(2)?,
        b: byte(4)?,
        a: if hex.len() == 8 { byte(6)? / 255.0 } else { 1.0 },
    })
}

/// Paint `top` over an opaque `bottom` (the straight-alpha "over" operator).
pub fn composite(top: Rgba, bottom: Rgba) -> Rgba {
    let mix = |t: f64, b: f64| t * top.a + b * (1.0 - top.a);
    Rgba {
        r: mix(top.r, bottom.r),
        g: mix(top.g, bottom.g),
        b: mix(top.b, bottom.b),
        a: 1.0,
    }
}

/// Relative luminance per WCAG 2.x (sRGB channels linearised).
pub fn luminance(c: Rgba) -> f64 {
    let lin = |v: f64| {
        let s = v / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// Contrast ratio, 1 (none) to 21 (black on white). Both must be opaque.
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn matches_the_wcag_reference_extremes() {
        let (black, white) = (parse_hex("#000000").unwrap(), parse_hex("#FFFFFF").unwrap());
        assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-9);
        let grey = parse_hex("#777777").unwrap();
        assert!((contrast_ratio(grey, grey) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn composites_a_translucent_colour_over_its_backdrop() {
        let c = composite(parse_hex("#FFFFFF80").unwrap(), parse_hex("#000000").unwrap());
        assert!((c.r - 255.0 * 128.0 / 255.0).abs() < 1e-9);
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("red"), None);
    }

    /* ── the desktop's tokens ──────────────────────────────────────────
     *
     * ui/theme.slint is a Slint `global`, so this reads it the way the web
     * test reads globals.css: from the real file, so a future tweak that
     * drops a text pair below AA fails here. Token values are small
     * expressions (`dark ? #000 : (ocean ? #111 : #222)`, a reference to
     * another token, `.with-alpha(...)`); a tiny evaluator handles exactly
     * that grammar and panics on anything else, so a new form can't be
     * skipped silently.
     */

    const THEME: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/theme.slint"));

    #[derive(Debug, Clone, Copy)]
    enum Val {
        Color(Rgba),
        Num(f64),
    }

    struct Theme {
        tokens: HashMap<String, String>,
        lists: HashMap<String, Vec<Rgba>>,
        dark: bool,
        ocean: bool,
    }

    impl Theme {
        fn load(dark: bool, ocean: bool) -> Self {
            let (mut tokens, mut lists) = (HashMap::new(), HashMap::new());
            for line in THEME.lines().map(str::trim) {
                let Some(rest) = line
                    .strip_prefix("out property <color> ")
                    .or_else(|| line.strip_prefix("property <color> "))
                else {
                    if let Some(rest) = line
                        .strip_prefix("out property <[color]> ")
                        .or_else(|| line.strip_prefix("property <[color]> "))
                    {
                        let (name, value) = rest.split_once(':').unwrap();
                        let items = value.trim().trim_end_matches(';').trim_matches(['[', ']']);
                        let colors = items.split(',').map(|c| parse_hex(c).unwrap()).collect();
                        lists.insert(name.trim().to_owned(), colors);
                    }
                    continue;
                };
                let (name, value) = rest.split_once(':').unwrap();
                tokens.insert(
                    name.trim().to_owned(),
                    value.trim().trim_end_matches(';').to_owned(),
                );
            }
            Self {
                tokens,
                lists,
                dark,
                ocean,
            }
        }

        fn color(&self, name: &str) -> Rgba {
            match self.eval(self.tokens.get(name).unwrap_or_else(|| panic!("no token {name}"))) {
                Val::Color(c) => c,
                Val::Num(_) => panic!("{name} is not a colour"),
            }
        }

        fn list(&self, name: &str, i: usize) -> Rgba {
            self.lists[name][i]
        }

        /// `cond ? a : b`, right-associative, or a primary.
        fn eval(&self, src: &str) -> Val {
            let s = src.trim();
            if let Some(inner) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')'))
                && balanced(inner)
            {
                return self.eval(inner);
            }
            if let Some(q) = top_level(s, '?') {
                let cond = match s[..q].trim() {
                    "dark" => self.dark,
                    "ocean" => self.ocean,
                    other => panic!("unknown condition {other}"),
                };
                let rest = &s[q + 1..];
                let c = top_level(rest, ':').unwrap_or_else(|| panic!("no ':' in {s}"));
                return if cond {
                    self.eval(&rest[..c])
                } else {
                    self.eval(&rest[c + 1..])
                };
            }
            if let Some(c) = parse_hex(s) {
                return Val::Color(c);
            }
            if let Ok(n) = s.parse::<f64>() {
                return Val::Num(n);
            }
            if let Some((base, arg)) = s.split_once(".with-alpha(") {
                let Val::Color(mut c) = self.eval(base) else {
                    panic!("{base}")
                };
                let Val::Num(a) = self.eval(arg.strip_suffix(')').unwrap()) else {
                    panic!("{arg}")
                };
                c.a = a;
                return Val::Color(c);
            }
            if s == "transparent" {
                return Val::Color(Rgba {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                });
            }
            assert!(
                s.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-'),
                "unsupported: {s}"
            );
            Val::Color(self.color(s))
        }
    }

    fn balanced(s: &str) -> bool {
        let mut depth = 0i32;
        for ch in s.chars() {
            depth += match ch {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            if depth < 0 {
                return false;
            }
        }
        depth == 0
    }

    /// The first `ch` outside parentheses.
    fn top_level(s: &str, ch: char) -> Option<usize> {
        let mut depth = 0i32;
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                c if c == ch && depth == 0 => return Some(i),
                _ => {}
            }
        }
        None
    }

    const THEMES: [(bool, bool, &str); 4] = [
        (false, false, "light pink"),
        (false, true, "light ocean"),
        (true, false, "dark pink"),
        (true, true, "dark ocean"),
    ];

    /// Every (text, background) pair that carries small text in the app.
    /// Backgrounds that are translucent are composited over each surface
    /// they sit on (`over`).
    const BODY_TEXT: [(&str, &str); 14] = [
        ("muted-2", "canvas"),
        ("toast-ink-soft", "toast-bg"),
        ("ink", "canvas"),
        ("ink", "card"),
        ("ink", "input"),
        ("muted", "canvas"),
        ("muted", "card"),
        ("muted", "input"),
        ("muted-2", "card"),
        ("muted-2", "input"),
        ("brand-ink", "card"),
        ("brand-ink", "canvas"),
        ("danger-ink", "card"),
        ("warn-ink", "card"),
    ];

    fn check(label: &str, ink: Rgba, bg: Rgba, min: f64, failures: &mut Vec<String>) {
        let ratio = contrast_ratio(ink, bg);
        if ratio < min {
            failures.push(format!("{label}: {ratio:.2}:1 < {min}"));
        }
    }

    #[test]
    fn text_tokens_pass_aa_in_every_theme_and_accent() {
        let mut failures = Vec::new();
        for (dark, ocean, name) in THEMES {
            let t = Theme::load(dark, ocean);
            for (ink, bg) in BODY_TEXT {
                check(
                    &format!("{name}: {ink} on {bg}"),
                    t.color(ink),
                    t.color(bg),
                    AA_NORMAL,
                    &mut failures,
                );
            }
            // Accent text on the soft accent wash (soft pill buttons), and on
            // the glass tint, both translucent: measure over the card.
            let card = t.color("card");
            for wash in ["brand-soft", "glass-tint"] {
                let under = composite(t.color(wash), card);
                check(
                    &format!("{name}: brand-ink on {wash}"),
                    t.color("brand-ink"),
                    under,
                    AA_NORMAL,
                    &mut failures,
                );
            }
            // White text on the hero gradient, at both ends.
            for end in ["hero-from", "hero-to"] {
                check(
                    &format!("{name}: on-brand on {end}"),
                    t.color("on-brand"),
                    t.color(end),
                    AA_NORMAL,
                    &mut failures,
                );
            }
            // The hero's glow circle sits in the top-right corner. On a 135°
            // gradient that corner is halfway along, so measure white over the
            // midpoint with the glow on top. (Over the light end it would be
            // 4.24:1, but the glow never reaches there.)
            let mut mid = t.color("hero-from");
            mid.a = 0.5;
            let mid = composite(mid, t.color("hero-to"));
            check(
                &format!("{name}: on-brand on the hero under the glow"),
                t.color("on-brand"),
                composite(t.color("hero-glow"), mid),
                AA_NORMAL,
                &mut failures,
            );
            // Profile's pastel tiles: their text, and the accent icons (3:1).
            let canvas = t.color("canvas");
            for tile in ["tile-sage", "tile-lavender", "tile-butter", "brand-wash"] {
                let bg = composite(t.color(tile), canvas);
                for ink in ["ink", "muted"] {
                    check(
                        &format!("{name}: {ink} on {tile}"),
                        t.color(ink),
                        bg,
                        AA_NORMAL,
                        &mut failures,
                    );
                }
                check(
                    &format!("{name}: brand-ink icon on {tile}"),
                    t.color("brand-ink"),
                    bg,
                    AA_LARGE,
                    &mut failures,
                );
            }
            // Today's status card caps: green on sage (free), accent on the
            // accent wash (busy).
            check(
                &format!("{name}: good-ink on tile-sage"),
                t.color("good-ink"),
                t.color("tile-sage"),
                AA_NORMAL,
                &mut failures,
            );
            check(
                &format!("{name}: brand-ink text on brand-wash"),
                t.color("brand-ink"),
                composite(t.color("brand-wash"), canvas),
                AA_NORMAL,
                &mut failures,
            );
            // Up first and the exam tiles: grey meta and the red "Due
            // tomorrow" on each class pastel (light), or its wash over the
            // canvas (dark).
            for i in 0..9 {
                let bg = if dark {
                    let mut bar = t.list("subject-bar", i);
                    bar.a = 0.18;
                    composite(bar, canvas)
                } else {
                    t.list("subject-bg-light", i)
                };
                for ink in ["muted", "danger-ink", "ink"] {
                    check(
                        &format!("{name}: {ink} on subject {i}"),
                        t.color(ink),
                        bg,
                        AA_NORMAL,
                        &mut failures,
                    );
                }
            }
            // Notebook covers: charcoal on each subject colour, and on the
            // white label chip laid over it.
            for i in 0..9 {
                let bar = t.list("subject-bar", i);
                check(
                    &format!("{name}: on-subject-bar on bar {i}"),
                    t.color("on-subject-bar"),
                    bar,
                    AA_NORMAL,
                    &mut failures,
                );
                check(
                    &format!("{name}: on-subject-bar on the label over bar {i}"),
                    t.color("on-subject-bar"),
                    composite(t.color("cover-label-bg"), bar),
                    AA_NORMAL,
                    &mut failures,
                );
            }
            // "Saved." on the card, and each pill picker's text on its fill.
            for (ink, bg) in [
                ("good-ink", "card"),
                ("good-ink", "canvas"),
                ("pill-pink-ink", "pill-pink"),
                ("pill-ocean-ink", "pill-ocean"),
                ("pill-light-ink", "pill-light"),
                ("pill-dark-ink", "pill-dark"),
            ] {
                check(
                    &format!("{name}: {ink} on {bg}"),
                    t.color(ink),
                    t.color(bg),
                    AA_NORMAL,
                    &mut failures,
                );
            }
            // Status badges and solid pills (the iOS design pass).
            for (ink, bg) in [
                ("danger-ink", "danger-soft"),
                ("warn-ink", "warn-soft"),
                ("info-ink", "info-soft"),
                ("good-ink", "good-soft"),
                ("on-good", "good-fill"),
                ("on-accent", "accent-fill"),
                ("on-slate", "slate-card"),
                ("on-slate-soft", "slate-card"),
            ] {
                let bg_color = composite(t.color(bg), card);
                check(
                    &format!("{name}: {ink} on {bg}"),
                    composite(t.color(ink), bg_color),
                    bg_color,
                    AA_NORMAL,
                    &mut failures,
                );
            }
            // Typing wells: what's typed, and the placeholder, at rest and
            // hovered, on a sheet, on a panel inside one, and on the canvas.
            let mut panel = t.color("surface-2");
            panel.a = 0.55;
            for (place, under) in [
                ("card", card),
                ("panel", composite(panel, card)),
                ("canvas", canvas),
            ] {
                for well in ["field-well", "field-well-hover"] {
                    let bg = composite(t.color(well), under);
                    for ink in ["brand-ink", "muted"] {
                        check(
                            &format!("{name}: {ink} on {well} over {place}"),
                            t.color(ink),
                            bg,
                            AA_NORMAL,
                            &mut failures,
                        );
                    }
                }
            }
            // The little class book: its letters on the tinted cover.
            for i in 0..9 {
                let mut bar = t.list("subject-bar", i);
                bar.a = 0.38;
                check(
                    &format!("{name}: ink on book cover {i}"),
                    t.color("ink"),
                    composite(bar, card),
                    AA_NORMAL,
                    &mut failures,
                );
            }
            check(
                &format!("{name}: toast"),
                t.color("toast-ink"),
                t.color("toast-bg"),
                AA_NORMAL,
                &mut failures,
            );
            // "Esc to close" under the New menu, on the veil over the canvas.
            let veil = composite(t.color("backdrop"), t.color("canvas"));
            check(
                &format!("{name}: on-backdrop"),
                composite(t.color("on-backdrop"), veil),
                veil,
                AA_NORMAL,
                &mut failures,
            );
            // Subject tags: pastel in light; a wash of the bar over card and
            // canvas in dark (Theme.subject-bg).
            for i in 0..9 {
                if dark {
                    for surface in ["card", "canvas"] {
                        let mut bar = t.list("subject-bar", i);
                        bar.a = 0.18;
                        let bg = composite(bar, t.color(surface));
                        let label = format!("{name}: subject {i} on {surface}");
                        check(
                            &label,
                            t.list("subject-text-dark", i),
                            bg,
                            AA_NORMAL,
                            &mut failures,
                        );
                    }
                } else {
                    let label = format!("{name}: subject {i}");
                    check(
                        &label,
                        t.list("subject-text-light", i),
                        t.list("subject-bg-light", i),
                        AA_NORMAL,
                        &mut failures,
                    );
                    // Subject ink is used at full strength only: at 80% (an
                    // early week-grid time line) it measured 3.2–3.5:1.
                }
            }
        }
        assert!(failures.is_empty(), "below AA:\n{}", failures.join("\n"));
    }

    #[test]
    fn the_focus_ring_and_status_dots_stand_out_from_the_card() {
        // Non-text UI (WCAG 1.4.11) needs 3:1: the focus ring and the unread
        // dot are drawn in brand-ink, the switch track in control-edge.
        let mut failures = Vec::new();
        for (dark, ocean, name) in THEMES {
            let t = Theme::load(dark, ocean);
            for (fg, bg) in [
                ("brand-ink", "card"),
                ("brand-ink", "canvas"),
                ("control-edge", "card"),
                // A chosen review star, and the switch's track when on.
                ("star", "card"),
                ("hero-from", "card"),
            ] {
                check(
                    &format!("{name}: {fg} on {bg}"),
                    t.color(fg),
                    t.color(bg),
                    AA_LARGE,
                    &mut failures,
                );
            }
            // A ticked box is filled with its class's colour: the check on it.
            for i in 0..9 {
                check(
                    &format!("{name}: check on bar {i}"),
                    t.color("on-subject-bar"),
                    t.list("subject-bar", i),
                    AA_LARGE,
                    &mut failures,
                );
            }
        }
        assert!(failures.is_empty(), "below 3:1:\n{}", failures.join("\n"));
    }
}

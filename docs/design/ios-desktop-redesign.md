---
title: " iOS → desktop redesign: Profile, Today, Notes home"
date: 2026-11-21
---

# iOS → desktop redesign: Profile, Today, Notes home

Status: **built** (2026-11-21): Profile (§3), Today (§4), the Notes home (§5)
and the §7 fixes. Branch `feat/swift-style-desktop-pages`. Author: ui-ux agent
for Kelvin Wilch.

Built differently from this spec, on purpose: the wide default section is
**Appearance**, not Account (question 1: avoids two photo cards side by side);
the Reminders tile says "Quiet" / "Always" (question 2); PillPicker has no
arrow-key roving yet (Tab + Space/Enter only, so focus never disagrees with the
choice); no photo-processing shimmer.

Today and Notes, also on purpose: My classes is a grid (2 or 3 to a row) with
Add class in the last cell, not one elided row, so every name stays whole;
class chips have no right-click menu yet; Up first shows **Open** for an exam
before its day (question 3); the Notes home's Up next uses a small notebook in
the class colour, not the 64 × 36 SubjectBook drawing; Today's free / outside
day notes are folded into the status card. Tasks' Open/Completed and Restore's
Merge/Replace became PillPickers too.

The goal: the desktop app should read as *the desktop version of the iOS app*
(decision C-5). We keep the iOS look (hero card, pastel tiles, pill pickers,
big radii, spring press, true-black dark, Baby Pink / Ocean). We change the
manners to fit a desktop: a wide window with the sidebar, hover, keyboard focus,
pointer cursor, master–detail layouts in place of push navigation, and dialogs
or side panes in place of bottom sheets.

Sources read:

- iOS: `Screens/ProfileView.swift`, `Screens/Profile/{ProfileHero,ProfileHub,PillPicker,AccountView}.swift`,
  `Screens/Today/{TodayView,HomeSections}.swift`, `Screens/NotesView.swift`,
  `Screens/Notes/NotebookPieces.swift`, `Components/SubjectBook.swift`,
  `Design/Theme*.swift`.
- Wiki: `ClassPing Design.md`, `Mobile UI Diff/ClassPing Mobile UI Diff Details.md`,
  `… Motion.md`, `… Decisions.md`, `Knowledge/Design Signature.md`.
- Desktop: `ui/*.slint` at `0707ad4`, `crates/domain/src/{term,contrast}.rs`,
  `crates/app/src/{settings,nav}.rs`.

---

## 0. Window facts every layout below uses

| Fact | Value | Where |
|---|---|---|
| Window minimum | 960 × 680 | `app.slint` `min-width/min-height` |
| Window preferred | 1360 × 880 | `app.slint` |
| Sidebar | **280 px** column when window ≥ 1280, **104 px** icon rail below | `app.slint` `expanded` |
| Screen width (what a page gets) | window − 280 (≥ 1280) or window − 104 | |
| At a 1200 px window | rail, screen = **1096 px** | |
| At the 960 px minimum | rail, screen = **856 px** | |
| Today's breakpoint | `wide: window ≥ 1180` | `app.slint` passes it |

**Rule for every page in this spec:** the `wide` flag is computed from the
*window* width in `app.slint` and passed in, never from the page's own width.
`app.slint` already explains why: if a layout reads its own width to decide its
children, and the children's minimum widths feed back into it, Slint hits a
binding loop.

---

## 1. Audit: how far each desktop page drifts from iOS

Score 0 (same) to 5 (unrecognisable), judged on look, hierarchy, components and
what was lost.

| Rank | Page | Drift | Why |
|---|---|---|---|
| 1 | **Profile** (`settings.slint`) | **5** | `0707ad4` removed the Student Pass hero. The hub is now a plain account row, a "This device" card and a "Quick look" card with generic chips. No ProfileHero, no term progress bar, no pastel tiles, no PillPicker. A section opens as a card *under* the hub, so you scroll past the hub to find it. **Real regression:** `pick-avatar` and `remove-avatar` are still declared but no control calls them, so you can't change or remove your photo on desktop at all. |
| 2 | **Today** (`today.slint`) | **4** | Same data, different story. iOS opens on a mood-tinted **Status card**, then the week, the day's classes, **Up first** (soonest task on its class pastel, with Done / Later), **My classes** chips, **Exams ahead** tiles. Desktop leads with a glass "NEEDS ATTENTION" hero, a Tonight list, a Next class card and a Finals card. It has no status card, no Up first pastel, no class chips and no exam tiles. It also uses emoji as icons (✨ 🌙 📅 🌿 ✍️), and the search button is a dead control ("coming soon"). This is the screen people see every time they open the app. |
| 3 | **Notes** (`notes.slint`) | **3** | The desktop's two-pane editor (rail + document) is the right desktop idiom; keep it. But the "home" is missing. iOS opens on **Up next** (the class that's on or next, as a notebook), **Recently edited** and **notebook covers** in each class colour. Desktop shows a grey "A space for every class thought" empty pane. The fix is cheap: that empty pane *becomes* the iOS home. |
| 4 | Week (`week.slint`) | 2 | iOS folds the week grid into Today. Desktop gives it its own screen, which suits a wide window. The colours and blocks already match. Leave it alone. |
| 5 | Grades (`grades.slint`) | 1–2 | Already restyled in `0707ad4`: hero GPA, by-class list, goal chips. iOS Grades is plainer than this. Only the chip contrast fix (§7) applies. |
| 6 | Tasks (`tasks.slint`) | 1 | Restyled in `0707ad4` and close to iOS `AssignmentsView`. |
| 7 | Study sheet, class editor | 1 | Sheets with the iOS radii already. |

**Chosen:** Profile (full detail), **Today** (highest traffic, largest
remaining drift, and it fixes the emoji and dead-button problems), and the
**Notes home** (biggest visual payoff for the least code: one empty state
becomes a page). Grades and Tasks are close enough. They only get the shared
token fixes.

---

## 2. Shared decisions (apply to all three pages)

1. **Text on white gradients uses the desktop `hero-grad`, not the iOS
   `brand → brandDeep`.** White on `#E85D8A` measures 3.30:1 and on `#3B82C4`
   4.06:1, so both fail AA. The desktop's `hero-from → hero-to` (`#C94374 →
   #A82A5F`, `#2F73B3 → #1D4E78`) passes (4.63 / 4.97 at the light end).
2. **Hero text is solid white.** iOS uses `.white.opacity(0.92)` for the second
   line. At 92% it fails on `hero-from` (4.16 pink, 4.48 ocean). Use weight and
   size for hierarchy, not alpha.
3. **The hero's glow circle stays at 6% white** (the existing `HeroCard`,
   `#FFFFFF0F`), not iOS's 12%. At 6% over the gradient's top-right corner,
   white text still passes (≥ 4.65). At 12% it drops to 3.85.
4. **Tile icons use `brand-ink`, not `brand`.** On the light pastels the raw
   pink measures 2.42–2.75:1, below the 3:1 that icons need. `brand-ink` is
   already mode-aware (deep in light, bright in dark) and passes on every tile
   (≥ 4.87).
5. **Selected = a ring.** A pill, a tile or a cover is marked as chosen by a
   2.5 px `Theme.ink` ring around a 4 px gap, plus a check mark where there is
   room. The ring never relies on colour alone, and it's the same language as
   iOS `PillPicker`.
6. **One ink-filled action per card.** iOS's "Done" pill (ink fill, canvas
   text, 10.1:1) becomes a new `PillKind.ink`. The brand gradient stays for
   the one primary action per screen.
7. **No emoji as icons.** Add the icons listed in §6.3 and swap them in.
8. **Dark mode is true black** (desktop and wiki decision 2). The pastel dark
   values below come straight from Swift. They were tuned for iOS's charcoal
   (`#26232A`), and on `#000` they read a step brighter than cards. That suits
   tiles, which should sit above cards in the hierarchy. All pairs pass (§5).

---

## 3. Profile (full detail)

### 3.1 The screen's one job

"See where I stand (me, my term, my settings) and change one thing quickly."
The hero answers *where I stand*. The tiles are the four things people change
most. The list holds the rest.

### 3.2 Flow

```
Sidebar avatar / ⌘,  ──►  Profile hub
                           │
     ┌─────────────────────┼───────────────────────────────┐
     ▼                     ▼                               ▼
 Hero (you)          4 tiles                         List rows
  → Account          Grades → Grading scale          Your data → Backup
                     Term & finals → Semester        Import → Import
                     Appearance → Appearance         Recently Deleted → Screen.trash
                     Reminders → Reminders           About & updates → Screen.about

 Wide (window ≥ 1100):  hub on the left, the chosen section on the right
                        (master–detail, like macOS System Settings).
                        Default section: Account.
 Narrow (< 1100):       the hub fills the page; choosing opens the section
                        in its place with a "‹ Profile" back pill.
                        Esc or ⌘[ goes back.
```

Success moments: "Saved." with a check (good-ink) beside Save; a new photo
springs in (scale 0.92 → 1.0); theme and accent apply instantly, so the whole
app is the confirmation.

### 3.3 Layout: wide (1200 px window, screen 1096)

Page padding 40. Inner width 1016 = hub **380** + gap **28** + detail **608**.
The two columns are centred together with a **max width of 1240**, so a 1920
window doesn't leave a 1,000 px void. The detail column has a max width of 760.

```
┌──────┬──────────────────────────────────────────────────────────────────────────────┐
│ rail │  Profile                                                     34 / 700, −0.68 │
│ 104  │                                                                              │
│  ⌂   │  ┌─ ProfileHero 380 × 200, r26, hero-grad ┐  ┌─ Account (detail, 608) ──────┐│
│  ▤   │  │ ╭────╮                            ◜◝    │  │ ┌─ StudentPass r28 ─────────┐ ││
│  ☑   │  │ │ 76 │ Kelvin Wilch        24/700      │  │ │ CLASSPING    STUDENT PASS │ ││
│  ^   │  │ ╰────╯ Synced · 5 classes  15/600      │  │ │ ╭──────╮ Kelvin Wilch 26  │ ││
│      │  │  ring 3px white75, gap 3              │  │ │ │  84  │ Fall 2026        │ ││
│      │  │ Fall 2026              Week 10 of 15   │  │ │ ╰──────╯ (Change)(Remove) │ ││
│      │  │ ████████████████░░░░░░░░░░░░ 8px bar   │  │ │ ───────────────────────── │ ││
│      │  └────────────────────────────────────────┘  │ │ ● Synced just now         │ ││
│      │                                              │ └───────────────────────────┘ ││
│      │  ┌─ Grades 182×150 ┐ ┌─ Term & finals ────┐  │ ┌─ You (glass) ─────────────┐ ││
│      │  │ [cap]  brandwash│ │ [cal]        sage  │  │ │ Your name                 │ ││
│      │  │                 │ │                    │  │ │ [Kelvin Wilch_______] Save│ ││
│      │  │ 3.62     30/700 │ │ 23 days            │  │ └───────────────────────────┘ ││
│      │  │ Grades & GPA    │ │ Term & finals      │  │ ┌─ Account (glass) ─────────┐ ││
│      │  └─────────────────┘ └────────────────────┘  │ │ Signed in · k…@school.edu │ ││
│      │  ┌─ Appearance ────┐ ┌─ Reminders ────────┐  │ │ Planner storage           │ ││
│      │  │ [palette] lav.  │ │ [alarm]     butter │  │ │ ((✓ Sync)) ( This device )│ ││
│      │  │ (●)(○) swatches │ │ Quiet              │  │ │ Synced 2 min ago          │ ││
│      │  │ Appearance      │ │ Reminders          │  │ │ ───────────────────────── │ ││
│      │  └─────────────────┘ └────────────────────┘  │ │ Sign out        danger-ink│ ││
│      │                                              │ └───────────────────────────┘ ││
│      │  DATA & MORE   12.5/700 tracking 1.2         └──────────────────────────────┘│
│      │  ┌─ glass r22 ───────────────────────────┐                                   │
│      │  │ [tray]  Your data         Backup… ›   │  72 px rows                       │
│      │  │ [import] Import from your school   ›  │                                   │
│      │  │ [trash] Recently Deleted           ›  │                                   │
│      │  │ [info]  About & updates     0.2.2  ›  │                                   │
│      │  └───────────────────────────────────────┘                                   │
│ (av) │                                                                              │
└──────┴──────────────────────────────────────────────────────────────────────────────┘
```

At a 1440 window (sidebar 280, screen 1160) the hub stays 380 and the detail
grows to 672. From screen ≥ 1400 the hub can grow to 420 (tiles 202 wide).

### 3.4 Layout: narrow (960 px window, screen 856)

Padding 32. Inner 792. The hub is one column. The hero turns **horizontal** and
the four tiles sit **in one row** (each (792 − 3·16) / 4 = **186** wide, about
the same size as in the 2 × 2 grid, so tiles look identical in both modes).

```
┌──────┬─────────────────────────────────────────────────────────────────────┐
│ rail │  Profile                                                            │
│      │  ┌─ ProfileHero 792 × 140 (horizontal) ────────────────────────────┐│
│      │  │ ╭────╮ Kelvin Wilch          │ Fall 2026          Week 10 of 15 ││
│      │  │ │ 76 │ Synced · 5 classes    │ ████████████████░░░░░░░░░░░░░░░░ ││
│      │  │ ╰────╯                       │   term block 320 px wide          ││
│      │  └──────────────────────────────────────────────────────────────────┘│
│      │  ┌ Grades ──┐ ┌ Term & ───┐ ┌ Appearance┐ ┌ Reminders ┐  4 × 186     │
│      │  │ 3.62     │ │ 23 days   │ │ (●)(○)    │ │ Quiet     │              │
│      │  └──────────┘ └───────────┘ └───────────┘ └───────────┘              │
│      │  DATA & MORE                                                         │
│      │  ┌──────────────────────────────────────────────────────────────────┐│
│      │  │ rows …                                                           ││
│      │  └──────────────────────────────────────────────────────────────────┘│
└──────┴─────────────────────────────────────────────────────────────────────┘

A section opened (narrow): the hub is replaced; max width 720, left-aligned with the title.

│  (‹ Profile)   Appearance        back pill 36 h, soft; title 30/700        │
│  ┌─ glass card ──────────────────────────────────────────────────────┐    │
│  │ THEME                                                              │    │
│  │ ((✓ Light))  ( Dark )         ← PillPicker, each pill its colour   │    │
│  │ Switch to true black for late-night planning.                      │    │
│  │ APP COLOUR                                                         │    │
│  │ ((✓ Baby Pink)) ( Ocean )                                          │    │
│  │ TODAY LOOKS AHEAD                                                  │    │
│  │ ((✓ 3 days)) ( 4 days )     ← PillPicker, neutral fills            │    │
│  └────────────────────────────────────────────────────────────────────┘    │
```

### 3.5 Component specs (Profile)

**ProfileHero** (new, `components.slint`). Inherits `Pressable`, so it gets the
spring, the focus ring and Enter/Space. Clicking it opens Account.

| Part | Spec |
|---|---|
| Surface | `HeroCard` (r **26** = `radius-hero`, `hero-grad`, 6% glow circle, brand-tinted shadow in light, none in dark) |
| Padding | 24 (iOS 22, rounded to the 4-pt grid) |
| Avatar | 76 circle, `hero-grad` behind initials (28/700 white) or the photo (`image-fit: cover`, `clip: true`). Ring: a 3 px gap, then a 3 px `hero-ring` (`#FFFFFFBF`) border, so 88 overall |
| Name | 24 / 700, tracking −0.48, white, `overflow: elide`. Empty → "Add your name" |
| Line | 15 / 600, white: `hero-line` from Rust ("Synced · 5 classes", "On this device · 1 class") |
| Term row | 15 / 700 white: title left ("Fall 2026" / "This term" / "Set your term dates"), week right ("Week 10 of 15") |
| Bar | 8 h, r 4. Track `hero-track` (`#FFFFFF4D`), fill white, width = `term-fraction × track`. Hidden when there's no term. In its place sits a white `PillButton` "Set dates" (h 36) that opens Semester |
| Hover | the ring becomes solid white; cursor pointer; an "Edit" caption chip (11/700, `#00000080` fill, white text) fades in over the avatar's bottom edge, 150 ms |
| Selected (wide, section = account) | the standard 2.5 px ink ring 4 px outside the card (radius 30) |
| A11y | `accessible-label`: "Your profile: Kelvin Wilch, synced, 5 classes. Fall 2026, week 10 of 15. Opens account." |

**PastelTile** (new). Inherits `Pressable`.

| Part | Spec |
|---|---|
| Size | min 150 h; width from the layout (182 in the 2 × 2, 186 in the row of four) |
| Surface | r **22**, `background: tint` (`tile-sage`, `tile-lavender`, `tile-butter`, `brand-wash`), no border in light; in dark a 1 px `glass-border` hairline |
| Padding | 18 |
| Icon | 20 px, `brand-ink`, top-left |
| Accessory slot | `@children`, drawn just above the value (Appearance's swatches) |
| Value | 30 / 700 ink, tracking −0.6; 22 / 700 when it's more than 6 characters. Empty value → hidden |
| Label | 15 / 600 ink |
| Caption (optional) | 13 / 500 `muted` (passes 6.3–7.2 on every tile) |
| Hover | light: `drop-shadow-blur` 0 → 24, `offset-y` 0 → 8, colour `glass-shadow`, 200 ms ease-out. Dark: border `glass-border` → `line-strong` |
| Selected | ink ring as above (radius 26) |
| A11y | label = "Grades and GPA, 3.62" (label + value), `accessible-item-selected` |

**AppearanceSwatches** (new, small). Two 28 px circles with a 4 px gap: the
accent (`brand`, 2.5 px white border) and the theme (`pill-light` or
`pill-dark`, 1.5 px `line-strong` border, so the cream one shows on lavender,
where cream measures 1.17:1). Decorative, so mark it `accessible-role: none`.

**PillPicker** (new). It replaces `Chip` rows for single-choice settings.

| Part | Spec |
|---|---|
| Model | `in property <[PillOption]> options; in property <int> selected; callback choose(int);` with `struct PillOption { title: string, fill: color, ink: color }` |
| Row | `HorizontalLayout`, spacing 10, each pill `horizontal-stretch: 1` (equal widths, as iOS `maxWidth: .infinity`) |
| Pill | 44 h, r 22, `fill`, 1 px `line` hairline. Text 15 / 600 in `ink`. A 14 px check icon always reserves 14 + 6 px on the left; it is drawn (opacity 1) only when chosen, so nothing shifts |
| Ring | an outer `Rectangle` inset −4 px, r 26, 2.5 px `Theme.ink` border, opacity 0 → 1 in 150 ms when chosen |
| Hover | the fill lightens 6% (`fill.brighter(0.06)`) for neutral pills; colour pills keep their colour and gain the ring at 35% opacity |
| Keyboard | Tab moves into the group; ← / → move the choice (a `FocusScope` on the row: `key-pressed` with `Key.LeftArrow` / `Key.RightArrow` → `choose(selected ± 1)`); Space / Enter choose the focused pill |
| A11y | each pill `accessible-role: button`, `accessible-checkable: true`, `accessible-checked: chosen`; the row carries `accessible-label` ("Theme", "App colour") |

Options used:

| Picker | Pills (fill / ink) |
|---|---|
| Theme | Light `pill-light` / `pill-light-ink` · Dark `pill-dark` / `pill-dark-ink` |
| App colour | Baby Pink `pill-pink` / `pill-pink-ink` · Ocean `pill-ocean` / `pill-ocean-ink` |
| Today looks ahead | 3 days, 4 days: `input` / `ink` |
| Grading scale | A / A−, A / B / C, Custom: `input` / `ink` |
| Planner storage | Sync across devices, This device only: `input` / `ink` |

**StudentPass** (new, restores what `0707ad4` removed, matches iOS
`AccountView.StudentPassCard`). This is the editing home for the photo.

| Part | Spec |
|---|---|
| Surface | r 28, `hero-grad` (desktop), 6% glow circle (210 px, offset +65 / −75), padding 24 |
| Caps row | "CLASSPING" left, "STUDENT PASS" right: 12.5 / 700, `letter-spacing` 1.4 px, white. Use two `Text` elements and `letter-spacing`, not hand-typed spaces like the old version did |
| Photo | 84 × 84, r 20 (a rounded square, iOS `corner: 20`), `Pressable` → `pick-avatar()`. Hover shows an "EDIT" chip (11/700 white on `#00000080`, r 10) at the bottom |
| Name | 26 / 700 white, elide. Below it, the term name, 15 / 600 white |
| Buttons | `PillButton kind: white` "Add photo" / "Change photo" (h 36), and "Remove" when `has-avatar` |
| Divider | 1 px `hero-track` |
| Status | a 9 px dot (`good` / `danger`) + 15 / 700 white: "Synced just now" / "Saved on this device" / "Save needs attention" |
| Error | `data.error` in 13.5 / 600 white under the status (white on the gradient passes; red on the gradient would not) |

**GroupedList / GroupRow** (generalise the existing `ProfileLink`).

| Part | Spec |
|---|---|
| Group label | 12.5 / 700, tracking 1.2, `muted`, padding-left 6, 10 px above the card |
| Card | `GlassCard` with r **22** (iOS `Tile.list` radius) |
| Row | min 72 h, padding 16 / 18. Icon well 44 × 44, r 13, `brand-soft`, icon 20 `brand-ink`. Title 16 / 700 ink; detail 13.5 `muted`; an optional trailing `aside` (13.5 `muted-2`, e.g. "0.2.2"); chevron 16 `muted` |
| Divider | 1 px `line`, inset 78 px from the left (it starts after the icon, as on iOS) |
| Hover | row fill `brand-soft` at 60% |
| Selected (wide) | row fill `brand-soft`, title `brand-ink`, `accessible-item-selected: true` |

**ToggleRow**: reuse `forms.slint` `Toggle` as is, inside a `GlassCard`, 1 px
`line` dividers between the rows.

### 3.6 Detail sections

Each section is a column of cards, spacing 16, max width 760. Title: 30 / 700
(narrow only; in wide the selected tile or row is the title).

| Section | Contents |
|---|---|
| `account` (default in wide) | StudentPass · **You** card (`Field` "Your name" + Save, inline "Saved." with a check) · **Account** card (title, detail, sign-in button / return-URL flow / adoption choice / storage PillPicker / sync detail / `FormError auth-error`) · a 1 px divider, then **Sign out** as a text button in `danger-ink`, set apart at the bottom (a destructive action stays away from the others) · **This device** card (tray icon + sync-detail) |
| `grades` | Grading scale PillPicker · scale note, or `ScaleEditorView` for Custom · a text link "Open Grades ›" (`brand-ink`, 15 / 600) → `open-grades()` |
| `semester` | Term name `Field` · three date `Field`s in one row (stacked when the detail is < 560 wide) · `term-note` · Save + status |
| `appearance` | THEME PillPicker + footnote · APP COLOUR PillPicker + footnote · TODAY LOOKS AHEAD PillPicker + "How far ahead Today looks for work due soon." Caps labels 11.5 / 700, tracking 1.2, `muted-2`; footnotes 13 `muted` |
| `reminders` | ToggleRows: "Quiet hours" (hint "Holds task nudges from 10 PM to 7 AM. Class alarms still ring.") · "Ask about homework after class" · "Open ClassPing at login" (hint: the tray note) |
| `data` | Export backup (brand pill) · Restore from backup (soft) · a row "Recently Deleted ›" |
| `import` | Unchanged content of today's Import card |

`trash` and `about` rows navigate to their existing screens (`open-trash()`,
`open-about()`). Moving About into the detail pane can come later.

### 3.7 Every existing control and its new home

Nothing is dropped. **Bold** means the control is unreachable today and this
redesign brings it back.

| `SettingsScreen` member | Today (`0707ad4`) | New home |
|---|---|---|
| `pick-avatar()` | **no caller** | StudentPass photo + "Add/Change photo" pill; also the Hero avatar "Edit" hover |
| `remove-avatar()` | **no caller** | StudentPass "Remove" pill |
| `field("username")` | Semester card | Account → You card |
| `field("term-name" / "term-start" / "term-end" / "finals")` | Semester card | Semester |
| `save()` | Semester card | You card and Semester (same draft, same callback) |
| `data.error`, `data.status` | top of page / beside Save | `FormError` at the top of the detail pane; "Saved." + check beside each Save |
| `term-note` | Semester | Semester (under the dates); the hero shows the short form |
| `set-theme(bool)` | Quick look chips + Appearance chips | Appearance → THEME PillPicker. Today's header sun/moon button stays |
| `set-accent(bool)` | Quick look chips + Appearance chips | Appearance → APP COLOUR PillPicker |
| `attention(int)` | Appearance "Needs attention" | Appearance → TODAY LOOKS AHEAD |
| `reminders-quiet`, `reminders-post-class`, `open-at-login` | Reminders chips | Reminders ToggleRows |
| `set-scale`, `scale-band`, `scale-add`, `scale-remove`, `scale-start` | Grades card | Grades section (scale PillPicker + `ScaleEditorView`) |
| `export()`, `import()` | Your data | Your data |
| `open-trash()` | Your data | Hub row "Recently Deleted" + Your data row |
| `open-about()` | "About ClassPing" link | Hub row "About & updates" (aside shows the version) |
| `sign-in()`, `auth-return()`, `finish-sign-in()` | Your data → Account | Account section |
| `sign-out()` | Your data → Account | Account section, set apart, `danger-ink` |
| `adopt(bool)`, `storage(bool)` | Your data → Account | Account section (storage as PillPicker) |
| `import-*`, `feed-refresh`, `feed-remove` | Import card | Import section |
| `sync-detail`, `account-title`, `account-detail` | summary card | Account card; the hero line comes from `hero-line` |
| "Quick look" theme/accent chips | hub | **Removed** (a duplicate). Appearance is one click away, and Today's header toggles the theme |
| `section` (in-out, Slint) | Slint-owned | **Move to Rust** as `AppWindow.profile-section` so Esc / ⌘[ can go back through `nav.rs` (see §6.5) |

### 3.8 States

| State | What shows |
|---|---|
| Default | as sketched |
| Loading | Profile is local, so there's no page skeleton. Busy actions use the existing labels ("Signing in…", "Checking…") with the pill disabled (opacity 0.5, `enabled: false`). While a picked photo is being processed, the 84 px photo shows a shimmer (an `input` fill whose opacity animates 0.6 ↔ 1, 900 ms, off with reduce-motion) |
| Empty | No name: "Add your name" in the hero, the field focused when Account opens. No term: hero "Set your term dates" + "Set dates" pill. No grades: Grades tile "—", caption "No grades yet". No finals date: "—", caption "Pick a date" |
| Error | `FormError` (danger-ink on danger 12%) at the top of the detail pane, saying what happened and the fix: "Couldn't save on this device. Try again, or check the disk has space." Sign-in errors stay in the Account card |
| Success | "Saved." + 14 px check in `good-ink`, fades out after 3 s (Rust clears `status`). A new photo springs in (scale 0.92 → 1, 450 ms spring). The hero's term bar fills from 0 on first show |

---

## 4. Today

### 4.1 Job and order

"Tell me what's happening and what to do next." iOS order, adapted to two
columns:

| iOS (one column) | Desktop wide: left (stretch 1.6) | Desktop wide: right (stretch 1, min 340) |
|---|---|---|
| Header | Header, full width | |
| Status card | **StatusCard** | **UpFirstCard** |
| Week strip | WeekStrip (existing) | **Exams ahead** (2-column tiles, finals last) |
| Day's class cards | day's ClassCards (existing) | Coming up (existing glass card) |
| Up first | Tonight list (kept: web parity, C-1) | |
| My classes | **My classes** chips | |
| Exams ahead | | |

The Next class card folds into the StatusCard line ("Next: Mon 9:30 AM ·
Machine Learning, Science Hall 104"), and its **Join** button moves onto the
StatusCard. The AttentionHero becomes UpFirstCard. The FinalsCard becomes the
Finals tile in Exams ahead, keeping its progress as a 4 px bar.

### 4.2 Layout: wide (1200 window, screen 1096, padding 48 → inner 1000)

```
┌──────┬────────────────────────────────────────────────────────────────────────────┐
│ rail │ (58) Good afternoon, Kelvin                     34/700        (sun) (bell•) │
│      │      Saturday, November 21                      16 muted                    │
│      │                                                                            │
│      │ ┌ StatusCard  r26  tint by mood ────────────┐ ┌ UpFirstCard r26 subj-bg ───┐│
│      │ │ TODAY            13/700 tr1.2 good-ink    │ │ ● UP FIRST · EXAM  subj-txt││
│      │ │ In class: Biology          24/700 ink     │ │ Lab report draft  22/700   ││
│      │ │ Until 11:15 AM · Sci Hall 104   16 muted  │ │ Biology · Due tomorrow 15  ││
│      │ │                         (Join on Zoom)    │ │ ((✓ Done))  ( Later )  50h ││
│      │ └───────────────────────────────────────────┘ └────────────────────────────┘│
│      │ ┌ WeekStrip (glass, existing) ──────────────┐ Exams ahead          22/700   │
│      │ │ THIS WEEK · NOV 16–22        ‹  ›  Week › │ ┌ subj-bg r22 ┐ ┌ brandwash ┐ │
│      │ │  Mo  Tu  We  Th  Fr  Sa  Su               │ │ 12 days  40 │ │ 23 days   │ │
│      │ └───────────────────────────────────────────┘ │ Midterm  16 │ │ Finals    │ │
│      │ Saturday's classes               3 classes    │ Chemistry 13│ │ Dec 14    │ │
│      │ ┌ ClassCard (existing) ─────────────────────┐ └─────────────┘ │ ▬▬▬▬░░░░  │ │
│      │ └───────────────────────────────────────────┘                 └───────────┘ │
│      │ Tonight                          2 picks      ┌ Coming up (glass) ─────────┐│
│      │ ┌ TonightList (existing, full left width) ──┐ │ …               See tasks › ││
│      │ └───────────────────────────────────────────┘ └────────────────────────────┘│
│      │ My classes                       Timetable ›                                 │
│      │ (■ Biology) (■ Chemistry) (■ ML) (■ History) ( + Add class )                 │
└──────┴────────────────────────────────────────────────────────────────────────────┘
```

### 4.3 Layout: narrow (window < 1180; at 960, screen 856, padding 32 → 792)

One column, in iOS order:

```
 Header
 StatusCard (full)
 UpFirstCard (full)
 WeekStrip
 Day's classes
 Tonight
 Exams ahead: 3 columns at 792 ((792 − 2·14)/3 = 254), 2 columns below 600
 My classes (flow)
 Coming up
```

### 4.4 Component specs (Today)

**StatusCard** (new).

| Part | Spec |
|---|---|
| Surface | r 26, padding 20 (wide 24). Tint: `free` → `tile-sage`, `busy` → `brand-wash`, `outside` → `card` with a 1 px `glass-border` |
| Caps | 13 / 700, `letter-spacing` 1.2 px. Colour: free `good-ink`, busy `brand-ink`, outside `muted-2` |
| Title | 24 / 700 ink, tracking −0.48, wraps |
| Line | 16 `muted`, wraps |
| Join | when `next-join-url != ""`: `PillButton kind: brand` "Join on Zoom" (h 40), right-aligned on the title row in wide, under the line in narrow |
| A11y | one element: "Today. In class: Biology. Until 11:15 AM, Science Hall 104." |

**UpFirstCard** (new; replaces AttentionHero).

| Part | Spec |
|---|---|
| Surface | r 26, `subject-bg(color)` (or `tile-sage` for "all caught up"), padding 20 |
| Caps | a 9 px dot in `subject-bar[color]` + "UP FIRST" / "UP FIRST · EXAM", 13 / 700, tracking 1.2, `subject-text(color)`. **Not** iOS `subjectSub`, which measures 3.06–3.54:1 on the pastels and fails AA |
| Title | 22 / 700 ink, 2 lines max. The title and meta are a `Pressable` → `open-task(id)` (hover: underline-free, the card gains the tile hover lift) |
| Meta | 15 `muted`, "Biology · Due tomorrow"; urgent part in `danger-ink` 600 |
| Done | `PillButton kind: ink` with a check icon, "Done", h 50, padding-x 24 → `tick(id)`. Celebration: the existing `celebrating-id` check morph, then the card cross-fades to the next task (opacity 180 ms) |
| Later | shown when more than one task is open: `PillButton kind: soft-neutral` (`card` fill, ink text) "Later" → `up-first-later(id)` |
| Exam before exam day | "Open" (ink) → `open-task(id)`, and Later. "Plan study" waits until study planning is on desktop (open question) |
| Empty | sage card: "UP FIRST" in `good-ink`, "You're all caught up" 22 / 700, "Nothing open. Press ⌘N to add work." 15 muted, plus a check icon in place of ✨ |

**ExamTile** (new; same shape as PastelTile, different content).

| Part | Spec |
|---|---|
| Surface | r 22, min 140 h, padding 18, content bottom-aligned. Tint: `subject-bg(color)`; Finals → `brand-wash` |
| Count | "12" 40 / 700 ink + "days" 16 / 600 ink on one baseline; 0 days → "Today" 34 / 700 |
| Title | 16 / 600 ink, 2 lines; detail 13 `muted`, elide |
| Finals extra | a 4 px bar at the bottom (`brand-soft` track, `brand-ink` fill = `finals-progress`) |
| Click | exam → `open-task(id)`; finals → `navigate(Screen.settings)` with section `semester` |

**ClassChip + AddChip** (new).

| Part | Spec |
|---|---|
| ClassChip | 46 h pill, padding-x 16, `subject-bg(color)`; a 12 × 12 r 3 square in `subject-bar` + name 17 / 600 ink. Click → `edit-class(id)`. Right-click → a small menu Edit / Delete (Slint `ContextMenuArea`, available in 1.19). Delete asks first, as iOS does |
| AddChip | 46 h, transparent, 1.5 px **solid** `line-strong` border (Slint borders can't be dashed; a hand-drawn dashed `Path` isn't worth it), a plus icon + "Add class" 16 / 600 `muted` → `add-class()` |
| Layout | a flow: Slint has no flow layout, so Rust sends `class-chip-rows: [[ClassChip]]` already split by measured width? **No**: keep it simple. Use a `HorizontalLayout` that wraps by computing rows in Slint from an estimated width (`name.character-count × 9px + 54px`), or cap at one row with "+ N more". Recommended: **one row, elided, with "Timetable ›"**, because 4–7 classes fit in 600 px |

**Header changes**: remove the dead search `RoundButton` until search exists.
Keep the theme toggle and the bell.

**Emoji swaps**: ✍️ → `pencil`, 🌙 → `moon`, 📅 → `calendar`, 🌿 → `leaf`,
✨ → `check`.

### 4.5 States (Today)

Loading: the data is local and arrives with the first frame, so there's no
skeleton. Empty (first run): the existing "Skip the typing" hero and steps
stay as they are. Free day: StatusCard sage, "No classes, you're free", next
class on the line. Outside the term: neutral StatusCard, "Outside your
semester", "Your term runs Sep 1 – Dec 19." Error: a failed save shows the
existing danger line above the header. Success: Done → check morph + cross-fade
to the next task.

---

## 5. Notes home (the editor's empty pane)

The rail (258) stays. When `editor.id == ""`, the right pane shows the iOS home
in place of the grey message. At a 1200 window the pane is 1096 − 258 = 838; at
960 it's 598. Pane padding 32.

```
┌ rail 258 ─┬ Notes home (pane 838) ───────────────────────────────────────────┐
│ Notes     │ ┌ UpNextNotebook r26 subject-bg ──────────────────────────────────┐│
│ [search]  │ │ [book 64×36]  UP NEXT · TODAY 2:00 PM    12.5/700 subj-text      ││
│ ← All     │ │               Machine Learning           22/700 ink              ││
│ IN Inbox  │ │               Science Hall 104 · 3 notes 14 muted   ((Start note))│
│ [BI] Bio  │ └──────────────────────────────────────────────────────────────────┘│
│ [CH] Chem │ RECENTLY EDITED                       14/700 tr1.4 muted             │
│ …         │ ● Week 9 lecture          Biology · 2 h ago            ›             │
│ DOCUMENTS │ ● Problem set notes       Chemistry · yesterday        ›             │
│ …         │ ALL NOTEBOOKS                                                        │
│           │ ┌ cover 168h ┐ ┌ cover ─────┐ ┌ cover ─────┐   3 columns at 838       │
│           │ │▌ [BIO]     │ │▌ [CHEM]    │ │▌ [ML]      │   2 columns at 598       │
│           │ │▌           │ │▌           │ │▌           │                          │
│           │ │▌ Biology   │ │▌ Chemistry │ │▌ Machine…  │                          │
│           │ │▌ 4 notes   │ │▌ Empty     │ │▌ 3 notes   │                          │
│ (New note)│ └────────────┘ └────────────┘ └────────────┘                          │
└───────────┴──────────────────────────────────────────────────────────────────────┘
```

**UpNextNotebook**: r 26, `subject-bg(color)`, padding 20. `SubjectBook` (64 ×
36, below), caps "ON NOW · UNTIL 3:15 PM" / "UP NEXT · TODAY 2:00 PM" in
`subject-text`, name 22 / 700 ink, detail 14 `muted`. "Start note" `PillKind.ink`
→ `start-note(class-id)`. The whole card → `filter(class-id)`.

**SubjectBook** (new, decorative): 64 × 36. Back board r 4 in `subject-bar`
with a `book-shadow` drop shadow (blur 2, offset 1 / 3). Pages: an inset r 2
rectangle in `book-pages` (insets 5 / 6 / 2 / 2). Cover: `card` + `subject-bar`
at 38% + a 1 px `subject-bar` border, 5 px short of the bottom; short name 11 /
800 in `subject-text`, padding-left 11. Spine: 7 px `subject-bar` with a
horizontal gradient `#00000029 → transparent → #00000026`. `accessible-role:
none`.

**RecentRow**: 56 h, a 10 px dot (`subject-bar` or `line-strong` for Inbox),
title 15 / 650 ink, detail 13 `muted`, chevron. Hover `surface-2`. Click →
`select(id)`.

**NotebookCover**: 168 h, r 22, background `subject-bar[color]`, a 14 px spine
of `#0000001A`, soft shadow (light only). Short label: r 8 `cover-label-bg`
(white 92%), 13 / 700 `on-subject-bar`. Name 18 / 700 and count 14 / 600, both
in **`on-subject-bar` (`#26232A`)**, not iOS's white. White on these bars
measures 1.96–2.56:1 (3.68–4.62 even under iOS's black gradient), while
charcoal gives 6.05–7.90:1. This also drops the gradient and the text shadow.
Hover: lift (shadow 8 → 18 blur). Click → `filter(class-id)`. Columns: `cols =
max(2, floor((pane − 64 + 16) / 216))`, built with `for r in ceil(n / cols)` /
`for c in cols` and an index guard.

Empty (no classes): the existing "Add your first class" pill, centred, with
"Notes live in a notebook per class." above it.

---

## 6. Architecture

### 6.1 New theme tokens (`ui/theme.slint`)

Every value is either copied from Swift (source named) or an existing desktop
value reused on purpose.

```slint
// ── iOS pastels (Design/Theme+Profile.swift `Tile`, Theme+Today.swift) ──
out property <color> tile-sage:     dark ? #2C352E : #E3EBE1;
out property <color> tile-lavender: dark ? #302C3C : #E5E0F0;
out property <color> tile-butter:   dark ? #38332A : #F2EAD6;
// Theme+Profile.swift brandWash: 13% light, 22% dark (brand-soft is 16 / 22).
out property <color> brand-wash: brand.with-alpha(dark ? 0.22 : 0.13);
// Theme+Today.swift goodInk: green *text*; `good` fails on sage (2.60:1).
out property <color> good-ink: dark ? #B6CDA5 : #456F3D;

// ── PillPicker fills (Design/Theme+Pills.swift, D-88) ──────────────────
out property <color> pill-pink: #E85D8A;
out property <color> pill-pink-ink: #26232A;   // 4.69:1 (white is 3.30)
out property <color> pill-ocean: #2A6BA8;
out property <color> pill-ocean-ink: #FFFFFF;  // 5.57:1
out property <color> pill-light: #F5F3EF;
out property <color> pill-light-ink: #3A3530;  // 10.94:1
// iOS uses charcoal #26232A; the desktop's Dark *is* true black, so the
// pill shows what you'd get: the dark card colour.
out property <color> pill-dark: #0E0E10;
out property <color> pill-dark-ink: #FFFFFF;   // 19.28:1

// ── on the hero gradient (ProfileHero.swift, AccountView.swift) ────────
out property <color> hero-ring: #FFFFFFBF;     // white 75%, avatar ring
out property <color> hero-track: #FFFFFF4D;    // white 30%, bar track + divider
out property <color> hero-glow: #FFFFFF0F;     // white 6%, replaces HeroCard's literal
out property <color> hero-chip: #00000080;     // "EDIT" chip on the photo

// ── notebooks (Components/SubjectBook.swift, Notes/NotebookPieces.swift)
out property <color> on-subject-bar: #26232A;  // text on a full subject colour
out property <color> cover-label-bg: #FFFFFFEB;
out property <color> book-pages: #F5F0E5;
out property <color> book-shadow: #0000002E;
out property <color> book-spine: #0000001A;
```

Also tokenise the literals already in `components.slint` (`#FFFFFF` in
`PillButton` white and `Icon` tints, `#FFFFFF0F` in `HeroCard`) and in
`app.slint` (`#FFFFFF` on New), per the "colours only from theme.slint" rule.

**Add these pairs to the contrast test** in `crates/domain/src/contrast.rs`
(`text_tokens_pass_aa_in_every_theme_and_accent`): `ink` / `muted` /
`brand-ink` on each of `tile-sage`, `tile-lavender`, `tile-butter`,
`brand-wash` (composited over `canvas`); `good-ink` on `tile-sage`; each
`pill-*-ink` on its `pill-*`; `on-brand` on `hero-from` / `hero-to`
composited with `hero-glow`; `on-subject-bar` on every `subject-bar`. And for
3:1 UI: `brand-ink` icons on every tile.

### 6.2 Contrast results (run 2026-11-21)

A one-off script (WCAG 2.x, alpha composited over the real backdrop) produced
these numbers. The permanent check is the `contrast.rs` test once the §6.1
pairs are added. All **proposed** pairs pass.

| Pair | Light | Dark | |
|---|---|---|---|
| ink on sage / lavender / butter | 9.95 / 9.38 / 10.11 | 12.68 / 13.54 / 12.54 | pass |
| ink on brand-wash (pink / ocean) | 8.88 / 8.76 | 16.67 / 17.10 | pass |
| muted on all four tiles | 6.23 – 7.19 | 7.07 – 9.64 | pass |
| brand-ink text on tiles | 4.87 – 5.64 | 4.96 – 7.79 | pass |
| **brand icon (raw) on light tiles** | **2.42 – 2.93 (pink all, ocean wash)** | 3.09 – 5.05 | **fails, so icons use brand-ink** |
| good-ink on sage | 4.80 | 7.41 | pass |
| **good (existing) on sage** | **2.60** | 6.01 | **fails, so add good-ink** |
| white on hero-from / hero-to (pink) | 4.63 / 6.64 | same | pass |
| white on hero-from / hero-to (ocean) | 4.97 / 8.70 | same | pass |
| **white 92% on hero-from** | **4.16 pink, 4.48 ocean** | | **fails, so solid white** |
| white over 6% glow at the top-right (30% along) | 4.65 pink, 5.14 ocean | | pass (12% glow: 3.85, fails) |
| **white on the iOS brand gradient** | **3.30 pink, 4.06 ocean** | | **fails, so hero-grad** |
| Pills: pink / ocean / light / dark | 4.69 / 5.57 / 10.94 / 19.28 | | pass |
| Done pill (ink fill, canvas text) | 10.10 | 21.00 | pass |
| ink / muted on subject pastels | 9.18 – 9.52 / 6.53 – 6.77 | 15.99 – 16.84 / 9.01 – 9.49 | pass |
| **iOS subjectSub caps on pastels** | **3.06 – 3.54** | | **fails, so use subject-text** |
| **white on notebook bars** | **1.96 – 2.56** | | **fails, so on-subject-bar (6.05 – 7.90)** |
| **existing `Chip` on-state (white on brand)** | **3.30 pink, 4.06 ocean** | | **existing bug, see §7** |

### 6.3 New and changed components (`ui/components.slint`)

```slint
export struct PillOption { title: string, fill: color, ink: color }

export enum PillKind { brand, soft, white, ink, neutral }   // + ink, neutral
//   ink:     background Theme.ink, text Theme.canvas   (iOS "Done")
//   neutral: background Theme.card, text Theme.ink, 1px Theme.line (iOS "Later")

export enum IconName { …existing…, check, pencil, leaf, info, camera, person }

export component PillPicker inherits Rectangle {
    in property <string> label;                 // "Theme", "App colour"
    in property <[PillOption]> options;
    in property <int> selected;
    callback choose(int);
}

export component ProfileHero inherits Pressable {
    in property <string> name;                  // "" → "Add your name"
    in property <string> line;                  // "Synced · 5 classes"
    in property <string> term-title;            // "Fall 2026"
    in property <string> term-week;             // "Week 10 of 15"
    in property <float> term-fraction;          // 0..1
    in property <bool> has-term;
    in property <image> avatar-image;
    in property <bool> has-avatar;
    in property <string> initials;
    in property <bool> horizontal;              // narrow layout
    in property <bool> selected;
    callback set-dates();
}

export component PastelTile inherits Pressable {
    in property <IconName> icon;
    in property <string> value;
    in property <string> caption;               // optional
    in property <string> title;                 // "Grades & GPA" (Pressable.label = title + ", " + value)
    in property <color> tint;
    in property <bool> selected;
    // @children = accessory, drawn above the value
}

export component AppearanceSwatches inherits HorizontalLayout {
    in property <bool> dark;                    // which theme swatch
}

export component StudentPass inherits Rectangle {
    in property <string> name;
    in property <string> term-name;
    in property <string> status;                // "Synced just now"
    in property <string> status-tone;           // "good" | "danger"
    in property <string> error;
    in property <image> avatar-image;
    in property <bool> has-avatar;
    in property <string> initials;
    callback pick-avatar();
    callback remove-avatar();
}

export component GroupLabel inherits Text { }  // 12.5 / 700 / tracking 1.2 / muted
export component GroupRow inherits Pressable {
    in property <IconName> icon;
    in property <string> title;
    in property <string> detail;
    in property <string> aside;
    in property <bool> selected;
    in property <bool> last;                    // no divider under the last row
}

// Today
export component StatusCard inherits Rectangle {
    in property <string> mood;                  // "free" | "busy" | "outside"
    in property <string> caps;
    in property <string> title;
    in property <string> line;
    in property <string> join-url;
    in property <string> join-label;
    callback join(string);
}
export component UpFirstCard inherits Rectangle {
    in property <TodayData> data;               // uses up-first-* fields
    in property <bool> celebrating;
    callback done(string);
    callback later(string);
    callback open(string);
}
export component ExamTile inherits Pressable {
    in property <ExamTileRow> item;
}
export component ClassChip inherits Pressable { in property <ClassChipRow> item; }
export component AddChip inherits Pressable { }

// Notes
export component SubjectBook inherits Rectangle {
    in property <int> color-index;
    in property <string> short;
    in property <bool> compact;                 // 56 wide instead of 64
}
export component NotebookCover inherits Pressable {
    in property <NotebookRow> item;
}
```

`Chip` (forms.slint) stays for multi-select filters (Tasks, import choices) but
gets the AA fix in §7.

### 6.4 New data from Rust (and where the logic lives)

Pure logic goes in `crates/domain`; `crates/app` only formats it into the Slint
structs. Every function takes `now` or `today`.

**Profile** (`SettingsData` gains):

```slint
hero-line: string,        // "Synced · 5 classes"
term-title: string,       // "Fall 2026" | "This term" | "Set your term dates"
term-week: string,        // "Week 10 of 15" | "16 weeks long" | "Term ended" | ""
term-fraction: float,     // 0..1
has-term: bool,
gpa-value: string,        // "3.62" | "—"
gpa-caption: string,      // "" | "No grades yet"
finals-value: string,     // "23 days" | "1 day" | "Today" | "—"
finals-caption: string,   // "Dec 14" | "Pick a date" | "Finals are done"
reminders-value: string,  // "Quiet" | "Always"
reminders-caption: string,// "10 PM – 7 AM" | "No quiet hours"
initials: string,
```

```rust
// crates/domain/src/term.rs. Port of ProfileHero.swift `weekText` and the
// title fallback (iOS-only look; the web has no hero, so the iOS file is the
// named source). Uses the existing `term_progress`.
pub struct HeroTerm {
    pub title: String,
    pub week: String,
    pub fraction: Option<f64>,
}
pub fn hero_term(
    term_name: Option<&str>,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    today: NaiveDate,
) -> HeroTerm;

// crates/domain/src/profile_hub.rs (new). The tiles' values.
pub struct HubTiles {
    pub gpa: Option<f64>,
    pub finals_days: Option<i64>,     // None = no date; negative = past
    pub finals_date: Option<NaiveDate>,
    pub quiet_hours: bool,
}
pub fn hub_tiles(
    profile: &Profile,
    classes: &[ClassItem],
    grades: &[GradeItem],
    scale: &[ScaleBand],
    today: NaiveDate,
) -> HubTiles;                           // gpa via gpa::overall_gpa

/// "Synced · 5 classes", "On this device · 1 class".
pub fn hero_line(sync_label: &str, class_count: usize) -> String;
```

Tests: `hero_term` before / during / after / unset / inverted; `hub_tiles` with
no grades, finals today, finals passed; `hero_line` singular and plural.

**Today** (`TodayData` gains; `has-next` / `next-*` stay for the StatusCard's
Join):

```slint
status-mood: string, status-caps: string, status-title: string, status-line: string,
up-first-id: string, up-first-title: string, up-first-meta: string,
up-first-urgent: bool, up-first-color: int, up-first-exam: bool, up-first-can-later: bool,
up-first-caps: string,
exams: [ExamTileRow],      // { id, count: string, unit: string, title, detail, color: int, finals: bool, progress: float }
class-chips: [ClassChipRow], // { id, name, color: int }
```

```rust
// crates/domain/src/today.rs. Port of TodayView.swift `status(_:_:)`.
pub enum Mood { Free, Busy, Outside }
pub struct DayStatus {
    pub mood: Mood,
    pub caps: String,
    pub title: String,
    pub line: Option<String>,
}
pub fn day_status(
    classes: &[ClassItem],
    profile: &Profile,
    day: NaiveDate,
    now: NaiveDateTime,
) -> DayStatus;

// Port of HomeSections.swift `UpFirstCard` selection. `skipped` is the
// session-only Later set, held in crates/app state, never saved.
pub fn up_first<'a>(
    tasks: &'a [TaskItem],
    skipped: &BTreeSet<String>,
    now: NaiveDateTime,
) -> Option<UpFirst<'a>>;               // { task, can_put_off: bool }

// Port of HomeSections.swift `ExamsAhead.makeTiles`: up to 3 open future
// exams by deadline, then finals if finals_days >= 0.
pub fn exams_ahead(
    tasks: &[TaskItem],
    classes: &[ClassItem],
    profile: &Profile,
    now: NaiveDateTime,
) -> Vec<ExamTile>;
```

New `AppWindow` callbacks: `up-first-later(string)`. Reuse `tick`, `edit-task`,
`edit-class`, `menu-choose("class")`.

**Notes** (`AppWindow` gains `notes-home: NotesHomeData`):

```slint
export struct NotebookRow { id: string, name: string, short: string, color: int, count: int }
export struct RecentNoteRow { id: string, title: string, detail: string, color: int, inbox: bool }
export struct NotesHomeData {
    has-up-next: bool, up-next-id: string, up-next-caps: string, up-next-name: string,
    up-next-short: string, up-next-color: int, up-next-detail: string, up-next-live: bool,
    recent: [RecentNoteRow], books: [NotebookRow], quick-count: int,
}
```

```rust
// crates/domain/src/notes/home.rs. Port of NotesView.swift upNext / recent / notebooks.
pub fn up_next(classes: &[ClassItem], profile: &Profile, now: NaiveDateTime) -> Option<UpNext>;
pub fn recently_edited(notes: &[Note], n: usize) -> Vec<&Note>;   // by updated_at desc
pub fn notebook_counts(classes: &[ClassItem], notes: &[Note]) -> Vec<(String, usize)>;
```

New callback: `note-start(string)` (create a note in that class; while the
class is live, reopen today's note instead of filing a blank twin, as iOS
does).

### 6.5 Navigation (`crates/app/src/nav.rs`)

- Move the Profile section into Rust: `AppWindow.profile-section: string`
  (`""` = hub). `go(Screen.settings)` sets it to `""` in narrow and keeps the
  last one (default `"account"`) in wide.
- `command_for`: **Esc** on `Screen::Settings` with no sheet and a section open
  → `Command::ProfileBack`; **⌘[** (Ctrl+[ on Windows) the same. Test it beside
  `escape_closes_only_when_something_is_open`.
- ⌘, already opens Profile.

### 6.6 Motion (Slint 1.19)

| What | How | Why |
|---|---|---|
| Press (all `Pressable`) | existing: scale 0.97, 450 ms `cubic-bezier(0.34, 1.56, 0.64, 1)` | the signature spring |
| Tile / cover hover | `animate drop-shadow-blur, drop-shadow-offset-y { 200ms ease-out }` | shows "clickable" without moving the layout |
| PillPicker choose | ring and check `animate opacity { 150ms }`; fill unchanged | the choice is marked by shape, instantly |
| Hero bar | `property <bool> shown; init => { shown = true; }`, fill `width: shown ? fraction × track : 0`, `animate width { 600ms cubic-bezier(0.22, 1, 0.36, 1) }` | the term bar "fills" once: a small moment of progress |
| Section open (wide) | each detail pane: `opacity 0 → 1` and `y +8px → 0` on `init`, 180 ms ease-out; no exit animation | spatial continuity; exit faster than enter |
| Section open (narrow) | the same, from `x +24px` | reads as a push, like iOS |
| Up first swap | the card cross-fades on `up-first-id` change (opacity 180 ms) | iOS `.snappy` swap |
| Photo set | the avatar `transform-scale 0.92 → 1`, spring 450 ms | the celebration moment |
| Reduce motion | every duration uses `Theme.reduce-motion ? 0ms : …`; offsets become 0 and only the opacity fade stays (120 ms) | Kelvin's rule: fade, don't cut |

---

## 7. Fixes outside the three pages

1. **`Chip` on-state fails AA**: white on `brand` is 3.30:1 (pink) and 4.06
   (ocean). Change the on fill to `Theme.hero-from` (4.63 / 4.97), or switch
   single-choice uses to PillPicker (done above). Tasks filters and import
   choices keep `Chip` with the new fill.
2. Remove the Today search button until search exists (a dead control).
3. Tokenise the hex literals in `components.slint` and `app.slint` (§6.1).

## 8. Build order (small commits)

1. Tokens + contrast test pairs (it fails first, then passes).
2. `PillPicker`, `PillKind.ink/neutral`, icons, the `Chip` fix.
3. Domain: `hero_term`, `hub_tiles`, `hero_line` + tests.
4. Profile: `ProfileHero`, `PastelTile`, `StudentPass`, `GroupRow`, the
   master–detail layout, `profile-section` in Rust + Esc / ⌘[.
5. Domain: `day_status`, `up_first`, `exams_ahead` + tests.
6. Today: `StatusCard`, `UpFirstCard`, `ExamTile`, chips, emoji swaps.
7. Domain `notes/home.rs` + tests; Notes home pane.
8. Checks: `cargo fmt --all --check`, clippy `-D warnings`, `cargo test
   --workspace` (with `CLASSPING_DB` on a scratch file), release build, then
   screenshots at 960, 1200 and 1440 in light and dark, Baby Pink and Ocean.

## 9. Open questions for Kelvin

1. **Hero vs Student Pass.** iOS `ProfileView.swift` on `main` actually opens
   on a plain summary row with grouped lists. `ProfileHero` and `HubTile`
   exist but nothing calls them. The wiki describes the hero + tiles hub. This
   spec follows the wiki (hero + tiles on the hub, Student Pass inside
   Account). In wide mode, both cards are on screen when Account is selected.
   Is that OK, or should the wide default section be Appearance?
2. **Reminders tile value.** iOS has no defined value. Proposed: "Quiet" /
   "Always" with "10 PM – 7 AM" under it.
3. **Exams on Up first.** iOS offers "Plan study" before exam day. Desktop has
   the study timer but no study planner, so this spec shows "Open" + "Later".
   Port the planner later?
4. **Dark pastel values.** Copied from Swift (tuned for charcoal). On true
   black they pass AA, but they're a step brighter than iOS would show. Keep
   them, or deepen them by about 30%?

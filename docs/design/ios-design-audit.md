---
title: "iOS → desktop design audit"
date: 2026-11-22
---

# iOS → desktop design audit

How the iOS app *looks and behaves to the hand*, whether the desktop does the
same, and what was decided. The feature half is
[ios-feature-audit.md](ios-feature-audit.md); the earlier spec and its
decisions are in [ios-desktop-redesign.md](ios-desktop-redesign.md).

Written before any code of this pass, on `fe22ec8` (committed as `844d3eb`),
then updated with the commit that built each row.

- iOS read at `fc011cd`, paths under `ClassPing/ClassPing/AppSources/`.
- Desktop read at `fe22ec8` and rendered with `CLASSPING_SNAPSHOT`.
- Only differences seen in code or in a snapshot are listed.
- **Status**: have, partial, missing, or *different* (on purpose).

## Standing decisions, kept

| Decision | Why |
|---|---|
| Light is the web's warm cream, dark is true black (`Theme.canvas`), not iOS's charcoal `#26232A` | Wiki decision 2, C-1 |
| White text sits on `hero-grad`, not iOS's `brand → brandDeep` (3.30:1) | AA; redesign §2.1 |
| Accent text and icons use `brand-ink`, class caps use `subject-text` (iOS `subjectSub` is 3.06–3.54:1) | AA; redesign §2.4 |
| Charcoal on notebook covers, not white | AA; redesign §5 |
| Profile hub layout, Appearance as the wide default | redesign §3 |
| Sidebar, side-by-side panes, sheets in the middle, ⌘/Ctrl shortcuts, hover | desktop manners |
| No bottom tab bar, speed dial, swipe or haptics | phone-only; the equivalents are the sidebar, the **+ New** menu, hover buttons and the press spring |
| Week is its own screen, not a fold inside Today | redesign §1 |
| Emoji become icons from the one outline family | signature |

## Ranked gaps

| # | What iOS has | iOS source | Desktop | Status before | Decision |
|---|---|---|---|---|---|
| 1 | Every typing field is a rounded accent **well** with accent text and caret | `Design/Theme+Fields.swift` `inputField` | `forms.slint` `Field` and 30 other std `LineEdit`/`TextEdit`s: square white boxes with a system-blue focus line, in both accents | missing | implemented in `09cc97c` (`ui/fields.slint`; the note body keeps its own input, which the format bar needs) |
| 2 | Tasks as **Widgets** (cards) or **List** | `Tasks/AssignmentsView.swift:83,346–436` | `tasks.slint` list only | missing | implemented in `dacd7a8` (`domain/task_view.rs`, `ui/tasks.slint`), remembered with the filters on this device. Starts as the list, as the web is (C-1); iOS starts with widgets |
| 3 | Notebooks as Widgets or List | `Screens/NotesView.swift:66,132–200` | `notes.slint` covers only | missing | implemented in `fb1aec8` (`domain/layout.rs`, `ui/notes.slint`) as Widgets or Covers: iOS calls the covers "List". Starts with the covers |
| 4 | The little **SubjectBook** drawing for a class | `Components/SubjectBook.swift`; Today's class cards, Grades header, Notes widgets | `ClassBadge` square; a flat notebook on Notes' Up next | missing | implemented in `09cc97c` (`SubjectBook`), used in `dacd7a8`, `fb1aec8` and `ce9458d`. The letters are the class initials in `ink`: iOS's `subjectInk` on the tinted cover is 4.11–4.74:1 on the desktop's card, below AA in four colours |
| 5 | **Icons inside buttons** (Done ✓, Add task +, Start studying, Delete, Tidy, Start class note) | `Label(…, systemImage:)` throughout | `PillButton` is words only, one uses the text character ✓ | missing | implemented in `09cc97c` (`PillButton.icon`, 17 new icons in the one outline set) and used everywhere since |
| 6 | Each **+** action has its own icon, and the pills are dealt in with a spring | `Components/SpeedDial.swift:33,136–156` | `sheets.slint` `NewMenu`: a plus on every pill, no motion | partial | implemented in `09cc97c` |
| 7 | Opening a class's notes shows its **notebook page**: pastel panel, name, meetings, Edit, note cards with a preview, "Take today's note, class is on" | `Notes/CourseNotesView.swift` | filtering by class leaves the same home on the right | missing | implemented in `fb1aec8`. iOS's folder tabs are the rail; Slint can't dash a border, so New note has a solid edge |
| 8 | The week strip shows **class-colour dots** under each day, equal columns | `Week/WeekStrip.swift:72–112` | words only; columns uneven (Sat is narrower) | partial, defect | implemented in `dacd7a8`. The caption and the amber due dot stay (C-1) |
| 9 | A class card **opens in place** to days, time, room, teacher, notes | `Today/ClassCard.swift:40,141–178` | clicking goes to Notes | missing | implemented in `dacd7a8`, with Open notes and Edit class inside |
| 10 | Exam in Up first: **Plan study** → "Study planned", **Review** | `Today/HomeSections.swift:259–300` | "Open" | partial | implemented in `dacd7a8`; "no gap" is said on the card, not in an alert; Study planned opens the task |
| 11 | "Overdue · was due Fri, Nov 20" | `HomeSections.swift:303` | "Overdue" | missing | implemented in `dacd7a8` |
| 12 | Check-in card is **sage**, caps "HOW DID IT GO?" | `HomeSections.swift:320` | glass, small label | partial | implemented in `dacd7a8` |
| 13 | Quote card: caps "A LITTLE PUSH" / "YOUR REMINDER", upright 18 semibold, pencil in an accent disc | `Today/QuoteBanner.swift:53` | italic (Archivo has no italic face, so it's faked), quote marks | partial | implemented in `dacd7a8`; also under the first-run steps, as on iOS (`93963d5`) |
| 14 | Just-ended banner: faint accent wash and accent hairline | `Today/TodayView.swift:392` | glass with a tint | partial | implemented in `dacd7a8` |
| 15 | Post-class prompt: centred, icon tile, caps line, big question, stacked buttons | `Prompt/PostClassPrompt.swift` | a plain form sheet | partial | implemented in `dacd7a8` |
| 16 | **Semester overview**: a charcoal timeline card (name, week, bar, start / finals / end, "26 days left · finals in 22 days"); date rows with coloured dots | `Profile/SemesterSection.swift:110–190` | three fields and a line | missing | implemented in `ce9458d` (`profile_hub::semester`), dates in iOS's order with its dots |
| 17 | Settings rows lead with an **icon tile** (reminders, calendar, data, clear) | `RemindersSection.swift:163`, `CalendarCard.swift:72`, `DataSection.swift` | words only | missing | implemented in `ce9458d` |
| 18 | Recently Deleted: an icon per kind, blue "went with its class" note, two-step "Delete for good?", an illustrated empty state | `Profile/RecentlyDeletedView.swift` | words only, one-step delete, a line of text | partial | implemented in `ce9458d`, with the two-step on Delete all too |
| 19 | Kind badges: Exam amber, **Quiz blue** (`infoSoft`/`infoInk`) | `AssignmentsView.swift:517`, `Theme+Tasks.swift` | Quiz in the accent | partial | implemented in `dacd7a8`; the same colours on grades and handout rows in `ce9458d` |
| 20 | Task rows: hairlines between rows, a class dot on class groups, accent "Today/Tomorrow", a summary line ("Completed · 3 of 9", Clear, Show open) | `AssignmentsView.swift:242,325,443` | none of these; "Due tomorrow" red | partial | implemented in `dacd7a8` (`task_view::due_tone`). "Show open" isn't copied: Open / Completed is always in view. Slint can't strike text through, so a finished row's line is drawn over it |
| 21 | Quick add's sentence sits in one outlined capture box; kind chips fill with ink; the other actions are **icon tiles** | `Add/QuickCaptureSheet.swift:160,300,340` | fields and text links | partial | implemented in `ce9458d`. Class, date and time stay as fields under the box (keyboard first), not chips inside it |
| 22 | The grade dial's ring **is** the score | `Grades/GradeFormView.swift:163–240` | a full static ring, its fields off-centre and touching it | partial, defect | implemented in `ce9458d`. The fields stay the control; iOS's drag round the ring is a touch gesture |
| 23 | A class's grade header: pastel, SubjectBook, big percent with a letter pill, bar | `Grades/CourseGradesView.swift:219` | name, small average, big letter | partial | implemented in `ce9458d` |
| 24 | Focus mode shows a thin progress line | `Study/StudyTimerView.swift:420` | none | missing | implemented in `ce9458d` |
| 25 | Study: rest is green, sound chips equal width, Silent quiet grey | `StudySetupView.swift:153` | Silent looks chosen like a sound | partial | implemented in `ce9458d` |
| 26 | Notes header: the date over the title, round New note and Search buttons | `NotesView.swift:202` | a cramped title 16 px from the window's edge, "←" as an icon | partial | implemented in `fb1aec8`. Search stays in view instead of behind a button |
| 27 | Note tools are icons with names | `Notes/NoteView.swift:66–88` | six pills in two tight rows | partial | implemented in `fb1aec8`, each icon with a tooltip and a spoken name |
| 28 | Sheets rise, prompts fade, the Undo bar slides in, cards swap with `.snappy` | `.sheet`, `PostClassPrompt`, `UndoBar`, `UpFirstCard` | everything appears at once | missing | implemented in `09cc97c` and `ce9458d`. The Up first swap keeps its cross-fade |
| 29 | Task detail: struck-through title when done, step rows in wells, a + beside "Add a smaller step" | `Tasks/AssignmentDetailView.swift:89,207,234` | none of these | partial | implemented in `ce9458d`. The sheet title isn't struck through (Slint can't); a finished task says so in its panel |
| 30 | Task form footer says the date in words ("Due Friday, Nov 27") | `Tasks/AssignmentFormView.swift:147` | only the typed date | missing | implemented in `ce9458d` (`task_form::due_words`) |
| 31 | Subject ring around the chosen colour with a gap | `Courses/CourseFormView.swift:349` | a border on the colour | partial | implemented in `09cc97c` |
| 32 | Highlighter is a yellow field | `Theme+Notes.swift` | ink only | *different* | Slint's styled text has no background colour (recorded in `theme.slint`) |
| 33 | Chips' right-click menu (Edit, Delete) | `HomeSections.swift:429` | click edits; Delete is in the sheet | *different* | one click from the same place; no menu |
| 34 | "How it meets" is one segmented choice | `CourseFormView.swift:161` | link, self-paced and "not known yet" apart | *different* | the web's form (C-1): a link is kept for any class |
| 35 | Native date and time pickers | `DatePicker` | typed dates that also read "tomorrow" | *different* | keyboard-first; a calendar pop-up is a later idea |
| 36 | Undo bar is a card | `Components/UndoBar.swift` | a dark pill | *different* | the web's toast; kept |
| 37 | Charcoal "Dark" pill | `Theme+Pills.swift` | true black | *different* | shows what you get |
| 38 | Class format footers, App Store rating, scan, camera | various | — | n/a | phone-only |
| 39 | Notes' Up next has a big tilted notebook behind its words | `Notes/NotebookPieces.swift:29` | a small flat notebook | *different* | the class book instead: at 960 px the tilted one would sit under the button |
| 40 | A Handouts library link on Notes | `NotesView.swift:71` | Import a handout in the rail | *different* | the library's page images need OCR (feature audit, row 23) |

## Screen by screen

| Screen | iOS | Desktop | Verdict |
|---|---|---|---|
| Today | `Today/*`, `Week/WeekStrip` | `today.slint`, `today_extras.slint` | order and cards match; gaps 4, 8–15, all built |
| Week | `Week/WeekGrid`, `CourseSheet` | `week.slint` | grid matches; the class sheet now has the book |
| Tasks | `Tasks/AssignmentsView` | `tasks.slint` | gaps 2, 5, 19, 20, all built |
| Task detail | `AssignmentDetailView`, `PlanningCards`, `TaskReminderCard`, `StudyTimeCard` | `task_detail.slint` | all cards there in two columns; gaps 5, 29 built |
| Task form | `AssignmentFormView` | `tasks.slint` `TaskEditor` | gaps 1, 30 built |
| Class form | `CourseFormView`, `MeetingFields` | `classes.slint` | gaps 1, 31 built, 34 different |
| Quick add | `QuickCaptureSheet`, `CapturePrompts` | `capture.slint` | gaps 1, 21 built |
| Notes home | `NotesView`, `NotebookPieces` | `notes.slint` | gaps 3, 4, 7, 26 built |
| Note | `NoteView`, `NoteReaderView`, `NoteFormatBar` | `notes.slint` | reader matches; gap 27 built, 32 different |
| Tidy, quick task, study a note | `NoteTidySheet`, `QuickTaskSheet`, outline | `note_tools.slint` | matches; gap 1 built |
| Grades | `Grades/*` | `grades.slint` | gaps 22, 23 built |
| Study | `Study/*` | `study.slint` | gaps 24, 25 built |
| Profile | `Profile/*` | `profile.slint`, `settings.slint`, `profile_more.slint` | hub matches; gaps 16–18 built |
| Import, paste, handout, term | `Import/*` | `setup.slint`, `handout.slint` | matches; gap 1 built |

## Tokens

| iOS | Desktop before | Decision |
|---|---|---|
| `dangerSoft`, `warnSoft`, `infoSoft`, `infoInk` | ad-hoc alphas of other tokens | added |
| `fieldInk` on `brandSoft` | none | `field-well`, `field-ink`, `field-edge` |
| Radii 13 / 15 / 18 / 20 / 22 / 24 / 26 | literals matching them | kept as they are |
| `goodSoft`, `addedBackground` | alpha of good-ink | `good-soft`, `good-fill`, `on-good` |
| Book pages and shadow | `book-spine` only | `book-pages`, `book-shadow` |
| Semester card `#2B2825` | none | `slate-card` |
| — | white on accents | `accent-fill`, `on-accent`, `star` (AA) |
| SF Pro | Archivo | kept: the brand's face |

## Defects found while looking

| # | Defect | Fixed |
|---|---|---|
| 1 | White on `good` ("Now", 3.1:1 light, 2.1:1 dark), on `brand` (the Tasks badge, 3.3:1) and on dark mode's `brand-ink` (filter count, 2.1:1) | `good-fill`/`on-good`, `accent-fill`/`on-accent`, tested, `09cc97c` |
| 2 | A ticked task's white check on a pastel box, about 2:1 | charcoal, tested, `09cc97c` |
| 3 | Review stars: an amber outline at 1.9:1 on the card | `star` token and `control-edge` outline, 3:1 or better, `09cc97c` |
| 4 | White at 85–92% on the Grades hero and the picked day, against redesign §2.2 | solid white, `09cc97c` |
| 5 | Profile's Term & finals and Your data ran past the window at 1100 px | `09cc97c` (fields shrink), `ce9458d` (rows, not three pills) |
| 6 | New Grade: the score fields touched the ring and sat left of centre | `ce9458d` |
| 7 | The empty `FormError` left an 18 px hole in five sheets | shown only with a message, `09cc97c` |
| 8 | The paste row's error started under the tick; the tick sat level with the labels | `ce9458d` |
| 9 | The 30-second clock rebuilt every list, so a focused row or field lost the keyboard; handout and paste ticks redrew all rows | `rows::keep`, `dacd7a8` and `ce9458d` |
| 10 | Uneven columns in the week strip, Exams ahead, My classes and the covers; the bell off the tags' edge | placed by hand, `dacd7a8`, `fb1aec8` |
| 11 | Today: "Start" on Tonight looked like a button and did nothing; Tonight and Coming up rows couldn't be opened | `dacd7a8` |
| 12 | The note's class picker never showed the chosen class; scroll bars across it and the format bar | `fb1aec8` |
| 13 | `ClassListScreen` was unreachable and promised "phase 2" | removed, `09cc97c` |
| 14 | The Reminders tile said "10 PM – 7 AM" whatever the quiet hours were | reads the saved times, `ce9458d` |
| 15 | Goal chips (A, B, C, D) had no visible fill on their panel | `ce9458d` |
| 16 | Delete now and Delete all now removed things for good on one click | two steps, `ce9458d` |

Kept: Recent pings cuts class codes to five characters ("BIO 1"), the web's
rule, pinned by a test (C-1). "In 1 weeks" is the web's wording, pinned too.

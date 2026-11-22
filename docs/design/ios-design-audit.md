---
title: "iOS → desktop design audit"
date: 2026-11-22
---

# iOS → desktop design audit

How the iOS app *looks and behaves to the hand*, whether the desktop does the
same, and what was decided. The feature half is
[ios-feature-audit.md](ios-feature-audit.md); the earlier spec and its
decisions are in [ios-desktop-redesign.md](ios-desktop-redesign.md).

Written before any code of this pass, on `fe22ec8`, then updated with commits.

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
| 1 | Every typing field is a rounded accent **well** with accent text and caret | `Design/Theme+Fields.swift` `inputField` | `forms.slint` `Field` and 30 other std `LineEdit`/`TextEdit`s: square white boxes with a system-blue focus line, in both accents | missing | build `TextBox` / `TextArea` (well, hairline, accent focus ring, clear placeholder) and use them everywhere except the note body |
| 2 | Tasks as **Widgets** (cards) or **List** | `Tasks/AssignmentsView.swift:83,346–436` | `tasks.slint` list only | missing | build, with the choice remembered on this device |
| 3 | Notebooks as Widgets or List | `Screens/NotesView.swift:66,132–200` | `notes.slint` covers only | missing | build: covers, or compact rows |
| 4 | The little **SubjectBook** drawing for a class | `Components/SubjectBook.swift`; Today's class cards, Grades header, Notes widgets | `ClassBadge` square; a flat notebook on Notes' Up next | missing | build `SubjectBook`, use it where iOS does |
| 5 | **Icons inside buttons** (Done ✓, Add task +, Start studying, Delete, Tidy, Start class note) | `Label(…, systemImage:)` throughout | `PillButton` is words only, one uses the text character ✓ | missing | `PillButton.icon`, outline family |
| 6 | Each **+** action has its own icon, and the pills are dealt in with a spring | `Components/SpeedDial.swift:33,136–156` | `sheets.slint` `NewMenu`: a plus on every pill, no motion | partial | icon per action; pills spring in, 35 ms apart; fade only with Reduce motion |
| 7 | Opening a class's notes shows its **notebook page**: pastel panel, name, meetings, Edit, note cards with a preview, "Take today's note, class is on" | `Notes/CourseNotesView.swift` | filtering by class leaves the same home on the right | missing | build as the right pane for a chosen class or the Inbox |
| 8 | The week strip shows **class-colour dots** under each day, equal columns | `Week/WeekStrip.swift:72–112` | words only; columns uneven (Sat is narrower) | partial, defect | dots, equal columns; the caption stays (C-1) |
| 9 | A class card **opens in place** to days, time, room, teacher, notes | `Today/ClassCard.swift:40,141–178` | clicking goes to Notes | missing | open in place, with Open notes inside |
| 10 | Exam in Up first: **Plan study** → "Study planned", **Review** | `Today/HomeSections.swift:259–300` | "Open" | partial | Plan study, with the "no free time" message inline |
| 11 | "Overdue · was due Fri, Nov 20" | `HomeSections.swift:303` | "Overdue" | missing | build |
| 12 | Check-in card is **sage**, caps "HOW DID IT GO?" | `HomeSections.swift:320` | glass, small label | partial | sage card, caps |
| 13 | Quote card: caps "A LITTLE PUSH" / "YOUR REMINDER", upright 18 semibold, pencil in an accent disc | `Today/QuoteBanner.swift:53` | italic (Archivo has no italic face, so it's faked), quote marks | partial | build |
| 14 | Just-ended banner: faint accent wash and accent hairline | `Today/TodayView.swift:392` | glass with a tint | partial | build |
| 15 | Post-class prompt: centred, icon tile, caps line, big question, stacked buttons | `Prompt/PostClassPrompt.swift` | a plain form sheet | partial | build |
| 16 | **Semester overview**: a charcoal timeline card (name, week, bar, start / finals / end, "26 days left · finals in 22 days"); date rows with coloured dots | `Profile/SemesterSection.swift:110–190` | three fields and a line | missing | build the card; dots on the date fields |
| 17 | Settings rows lead with an **icon tile** (reminders, calendar, data, clear) | `RemindersSection.swift:163`, `CalendarCard.swift:72`, `DataSection.swift` | words only | missing | build |
| 18 | Recently Deleted: an icon per kind, blue "went with its class" note, two-step "Delete for good?", an illustrated empty state | `Profile/RecentlyDeletedView.swift` | words only, one-step delete, a line of text | partial | build |
| 19 | Kind badges: Exam amber, **Quiz blue** (`infoSoft`/`infoInk`) | `AssignmentsView.swift:517`, `Theme+Tasks.swift` | Quiz in the accent | partial | info tokens |
| 20 | Task rows: hairlines between rows, a class dot on class groups, accent "Today/Tomorrow", a summary line ("Completed · 3 of 9", Clear, Show open) | `AssignmentsView.swift:242,325,443` | none of these; "Due tomorrow" red | partial | build; due soon stays red only when overdue or today |
| 21 | Quick add's sentence sits in one outlined capture box; kind chips fill with ink; the other actions are **icon tiles** | `Add/QuickCaptureSheet.swift:160,300,340` | fields and text links | partial | build |
| 22 | The grade dial's ring **is** the score | `Grades/GradeFormView.swift:163–240` | a full static ring, its fields off-centre and touching it | partial, defect | an arc for the score, centred |
| 23 | A class's grade header: pastel, SubjectBook, big percent with a letter pill, bar | `Grades/CourseGradesView.swift:219` | name, small average, big letter | partial | build in the panel |
| 24 | Focus mode shows a thin progress line | `Study/StudyTimerView.swift:420` | none | missing | build from `ring-ratio` |
| 25 | Study: rest is green, sound chips equal width, Silent quiet grey | `StudySetupView.swift:153` | Silent looks chosen like a sound | partial | quiet fill for Silent |
| 26 | Notes header: the date over the title, round New note and Search buttons | `NotesView.swift:202` | a cramped title 16 px from the window's edge, "←" as an icon | partial | build in the rail |
| 27 | Note tools are icons with names | `Notes/NoteView.swift:66–88` | six pills in two tight rows | partial | icons, one calm bar |
| 28 | Sheets rise, prompts fade, the Undo bar slides in, cards swap with `.snappy` | `.sheet`, `PostClassPrompt`, `UndoBar`, `UpFirstCard` | everything appears at once | missing | sheets, the New menu and Undo enter with a short spring; Reduce motion: fade |
| 29 | Task detail: struck-through title when done, step rows in wells, a + beside "Add a smaller step" | `Tasks/AssignmentDetailView.swift:89,207,234` | none of these | partial | build |
| 30 | Task form footer says the date in words ("Due Friday, Nov 27") | `Tasks/AssignmentFormView.swift:147` | only the typed date | missing | build, updates as you type |
| 31 | Subject ring around the chosen colour with a gap | `Courses/CourseFormView.swift:349` | a border on the colour | partial | ring with a gap, 44 px target |
| 32 | Highlighter is a yellow field | `Theme+Notes.swift` | ink only | *different* | Slint's styled text has no background colour (recorded in `theme.slint`) |
| 33 | Chips' right-click menu (Edit, Delete) | `HomeSections.swift:429` | click edits; Delete is in the sheet | *different* | one click from the same place; no menu |
| 34 | "How it meets" is one segmented choice | `CourseFormView.swift:161` | link, self-paced and "not known yet" apart | *different* | the web's form (C-1): a link is kept for any class |
| 35 | Native date and time pickers | `DatePicker` | typed dates that also read "tomorrow" | *different* | keyboard-first; a calendar pop-up is a later idea |
| 36 | Undo bar is a card | `Components/UndoBar.swift` | a dark pill | *different* | the web's toast; kept |
| 37 | Charcoal "Dark" pill | `Theme+Pills.swift` | true black | *different* | shows what you get |
| 38 | Class format footers, App Store rating, scan, camera | various | — | n/a | phone-only |

## Screen by screen

| Screen | iOS | Desktop | Verdict |
|---|---|---|---|
| Today | `Today/*`, `Week/WeekStrip` | `today.slint`, `today_extras.slint` | order and cards match; gaps 4, 8–14 |
| Week | `Week/WeekGrid`, `CourseSheet` | `week.slint` | grid matches; class sheet lacks the book and class notes |
| Tasks | `Tasks/AssignmentsView` | `tasks.slint` | gaps 2, 5, 19, 20 |
| Task detail | `AssignmentDetailView`, `PlanningCards`, `TaskReminderCard`, `StudyTimeCard` | `task_detail.slint` | all cards there in two columns; gaps 5, 29 |
| Task form | `AssignmentFormView` | `tasks.slint` `TaskEditor` | gaps 1, 30 |
| Class form | `CourseFormView`, `MeetingFields` | `classes.slint` | gaps 1, 31, 34 |
| Quick add | `QuickCaptureSheet`, `CapturePrompts` | `capture.slint` | gaps 1, 21 |
| Notes home | `NotesView`, `NotebookPieces` | `notes.slint` | gaps 3, 4, 7, 26 |
| Note | `NoteView`, `NoteReaderView`, `NoteFormatBar` | `notes.slint` | reader matches; gaps 27, 32 |
| Tidy, quick task, study a note | `NoteTidySheet`, `QuickTaskSheet`, outline | `note_tools.slint` | matches; gap 1 |
| Grades | `Grades/*` | `grades.slint` | gaps 22, 23 |
| Study | `Study/*` | `study.slint` | gaps 24, 25 |
| Profile | `Profile/*` | `profile.slint`, `settings.slint`, `profile_more.slint` | hub matches; gaps 16–18 |
| Import, paste, handout, term | `Import/*` | `setup.slint`, `handout.slint` | matches; gap 1 |

## Tokens

| iOS | Desktop before | Decision |
|---|---|---|
| `dangerSoft`, `warnSoft`, `infoSoft`, `infoInk` | ad-hoc alphas of other tokens | added |
| `fieldInk` on `brandSoft` | none | `field-well`, `field-ink`, `field-edge` |
| Radii 13 / 15 / 18 / 20 / 22 / 24 / 26 | literals matching them | kept as they are |
| `goodSoft`, `addedBackground` | alpha of good-ink | `good-soft` |
| Book pages and shadow | `book-spine` only | `book-pages`, `book-shadow` |
| Semester card `#2B2825` | none | `slate-card` |
| SF Pro | Archivo | kept: the brand's face |

## Defects found while looking

1. White on `good` ("Now", 3.1:1 light, 2.1:1 dark), on `brand` (the Tasks
   badge, 3.3:1) and on dark mode's `brand-ink` (filter count, 2.1:1): below AA.
2. A ticked task's white check on a pastel box: about 2:1.
3. Review stars: an amber outline at 1.9:1 on the card.
4. Profile's **Term & finals** and **Your data** run past the window at
   1100 px wide, with a sideways scroll bar.
5. New Grade: the score fields touch the ring and sit left of centre.
6. The empty `FormError` leaves an 18 px hole in the class, task, detail and
   restore sheets.
7. The paste row's error starts under the tick, not under its fields.
8. The 30-second clock rebuilds every list, so a focused row or field in
   Tasks, Today and the task detail loses the keyboard; handout and paste
   ticks redraw all their rows.
9. Today's week strip columns are uneven; the "11:21 PM" bell sits off the
   edge the Now and Done tags share.
10. The note's class picker never shows which class is chosen, and its bar and
    the format bar each carry a scroll bar.
11. `ClassListScreen` in `classes.slint` is unreachable and promises "phase 2".
12. Recent pings cuts class codes ("BIO 1").

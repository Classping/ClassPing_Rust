---
title: "iOS → desktop feature audit"
date: 2026-11-22
---

# iOS → desktop feature audit

What the iOS app does, whether the desktop does it, and what was decided.
Written before any code on `feat/ios-feature-parity`, then updated as each
feature landed.

- iOS read at `fc011cd` (`fix/sync-keeps-phone-only-fields`), paths under
  `ClassPing/ClassPing/AppSources/`.
- Desktop read at `d40917a`.
- Web read at `833bd2d`; where iOS and the web disagree the web wins (C-1).
- **Status** is what the desktop had on `d40917a`: have, partial, missing or
  n/a (phone-only).

## Already there (checked, not redone)

| iOS area | iOS source | Desktop evidence | Notes |
|---|---|---|---|
| Today: greeting, status card, week strip, day's classes, Up first, My classes, Exams ahead | `Screens/Today/*` | `domain/home.rs`, `app/today.rs`, `ui/today.slint` | have |
| Week grid and class sheet | `Screens/Week/*` | `domain/week.rs`, `ui/week.slint` | have |
| Task list, filters, Open/Done, tick, undo | `Screens/Tasks/AssignmentsView.swift` | `domain/task_view.rs`, `app/tasks.rs` | have; see "Tasks grouping" below |
| Task form, estimate, checklist, repeat | `AssignmentFormView.swift` | `domain/task_form.rs`, `recurrence.rs` | have |
| Class form, meetings, colour, link, archive | `Courses/CourseFormView.swift` | `domain/class_form.rs` | partial, see below |
| Notes: editor, format bar, reader, columns, tables, search, notebooks, up next, recent | `Screens/Notes/*`, `NoteFormat`, `NoteMarkdown` | `domain/notes/*`, `ui/notes.slint` | have; desktop adds print and Word |
| Grades, GPA, goals, scales, past terms, finals date | `Screens/Grades/*`, `GPA.swift`, `ScaleDraft.swift` | `gpa.rs`, `grade_form.rs`, `grade_view.rs` | have |
| Study timer, Pomodoro, focus mode, sessions | `Screens/Study/*`, `Study.swift` | `domain/study.rs`, `ui/study.slint` | have except sound |
| Reminders: class, after class, task nag, leads, check-ins, quiet hours | `Reminders.swift`, `ReminderPlan.swift` | `domain/reminders.rs` | rules have; task controls missing |
| Online classes: link, Join window | `OnlineClass.swift` | `domain/online.rs` | have |
| ICS and CSV import, live feeds and reconcile | `ICSImport`, `CSVImport`, `FeedReconcile`, `FeedRefreshView` | `domain/imports.rs`, `sync/imports.rs` | have |
| Backup v4, restore preview, Recently Deleted, undo | `Backup.swift`, `Recovery.swift` | `domain/backup.rs`, `recovery.rs` | have; planning data and undo-restore missing |
| Sign-in, sync, merge, planner storage switch | `Sync/*`, `Merge.swift` | `crates/sync` | have; conflict review is still open on every client (`ONLINE_FIRST_PLAN.md` step 5) |
| Profile hub, appearance, photo | `Screens/Profile/*` | `domain/profile_hub.rs`, `ui/profile.slint` | have |
| Deep links, notification routes | `PostClass.swift` routes | `integrations/deep_link.rs` | have |

## Gaps

| # | iOS feature | iOS source | What it does | Desktop before | Decision |
|---|---|---|---|---|---|
| 1 | Task detail page | `Tasks/AssignmentDetailView.swift` | Read view of one task: class, deadline, Complete, brief, details, checklist, linked notes, Open class, Delete | missing (only the edit form) | todo |
| 2 | Task reminder card | `Tasks/TaskReminderCard.swift`, `Store+Planning.swift` | Daily nudge switch, warn me early (1 week, 3 days, 2 days), snooze presets, Wake it | missing (rules exist in `reminders.rs`) | todo |
| 3 | Exam prep | `Logic/ExamPrep.swift`, `ExamPrepCard` (web `lib/exam-prep.ts`) | Five-step ladder written to the checklist, minutes focused against planned, "Study on …" | missing | todo |
| 4 | Plan the work | `PlanWorkCard` (web `lib/planning.ts`) | One work day per task, synced in `task_plans` | missing (rows only kept whole) | todo |
| 5 | Study time: estimate, override, study blocks | `PersonalPlanning.swift`, `StudyScheduler.swift`, `StudyTimeCard.swift` | Typical minutes from your own history, planning minutes, blocks in free time | missing | todo |
| 6 | Grade follow-up | `Logic/AcademicFollowUp.swift`, `GradeFollowUpCard` | Five days after finishing graded work: "How did it go?" card and one notification; the grade links to the task | missing | todo |
| 7 | Device-only fields survive a pull | `Store+Sync.swift` (`fc011cd`) | `createdAt`, `completedAt`, `planningOverrideMinutes`, `gradeFollowUpSkippedAt`, grade→task link kept when the server's row has none | missing (would be wiped) | todo |
| 8 | Smart Capture V3 | `Logic/Capture/*`, `QuickCaptureSheet`, `CapturePrompts` | One sentence to a task, with chips that ask instead of guessing | missing | todo |
| 9 | Post-class prompt | `Screens/Prompt/PostClassPrompt.swift`, `PostClass.swift` | "Did this class come with an assignment?" → form with the class picked, or a sign-off naming the next class; banner can be dismissed | partial (banner opens an empty form, can't be dismissed) | todo |
| 10 | Ambient sound | `Logic/Ambient.swift`, `Audio/AmbientPlayer.swift` (web `lib/ambient.ts`) | Rain, Deep noise, Waves under the timer | missing | todo |
| 11 | Class form details | `CourseFormView.swift` | Teacher, credits, notes, class format, reminder switch, check-in rhythm, Save & add another | missing (kept in `extra`) | todo |
| 12 | Term setup sheet | `Import/TermSetupSheet.swift` | Once, after the first class or import | missing | todo |
| 13 | Start a new term | `Profile/SemesterSection.swift`, `Store+Profile.archiveTerm` | Archives every class under a term name, clears the dates | missing | todo |
| 14 | Paste schedule | `PasteSchedule.swift`, `PasteScheduleView.swift` (web `lib/paste-schedule.ts`) | Paste a timetable, review rows, add | missing | todo |
| 15 | Calendar export | `CalendarExport.swift`, `CalendarCard.swift` (web `lib/calendar.ts`) | `classping.ics` | missing | todo |
| 16 | Term report | `GradeReport.swift`, `TermReportCard.swift` (web `lib/report.ts`) | `classping-grades.csv` | missing | todo |
| 17 | Quotes | `Quotes.swift`, `QuoteBanner.swift` (web `lib/quotes.ts`) | A line that changes every two hours, your own list | missing (synced only) | todo |
| 18 | Tidy note | `NoteTidy.swift`, `NoteTidySheet.swift` (web `lib/tidy-note.ts`, `line-diff.ts`) | On-device layout tidy with a diff, Apply and Undo | missing | todo |
| 19 | Quick task from a note | `QuickTask.swift`, `QuickTaskSheet.swift` | Bell and plus file work for the note's class | missing | todo |
| 20 | Note ↔ task links | `AssignmentDetailView` linked notes | Link, unlink, new linked note | missing (field kept) | todo |
| 21 | New page near the limit | `NoteView.swift` | Past 90% of 20,000 characters: count and New page | missing | todo |
| 22 | Handout import | `HandoutImport*.swift`, `HandoutWorkflow.swift` (web `lib/handout.ts`) | Text of a handout → note and dated work to review | missing | todo (subset) |
| 23 | Handout library, search, outline, citations | `HandoutLibraryView`, `HandoutSearch`, `HandoutOutline`, `HandoutCitation` | Saved page images and block positions, searched and outlined | missing | todo |
| 24 | Clear all data | `DataSection.swift`, `Store+Backup.clearData` | Empties the planner, keeps preferences, two steps | missing | todo |
| 25 | Undo a restore | `Store+Backup.undoRestore` | Puts back exactly what was here | missing | todo |
| 26 | Quiet-hours times | `RemindersSection.swift` | From / until editing and the live line | partial (on/off only) | todo |
| 27 | Email preferences | `EmailPrefsCard.swift` (web `app/api/email/prefs`) | One switch per email stream, held by the server | missing | todo |
| 28 | Review card | `ReviewCard.swift` (web `app/api/feedback`) | Stars and a comment, emailed to Kelvin | missing | todo |
| 29 | Name from the account | `AccountName.swift` | Fills an empty Student Pass name on sign-in | missing | todo |
| 30 | Delete account | `AccountCard.swift` (web `app/api/account`) | Two steps, then account, server and device data | missing | todo |
| 31 | Photo upload | `WebAPI.uploadAvatar` (web `app/api/avatar`) | Photo to https, data URI as fallback | partial (data URI only, syncs) | todo |
| 32 | Tasks grouping, remembered filters, compact Up first | `TaskGroups.swift`, `AssignmentsView` | Group by due date or by class, choices remembered | partial | todo |
| 33 | Calendar planning of exams on Up first | `HomeSections.UpFirstCard` | "Plan study" before an exam | partial ("Open") | covered by 1 and 3 |
| 34 | Brightspace grade import (D-014) | `BrightspaceImport*.swift`, `BrightspaceClient.swift` | Isolated WebView SSO, session cookies in the Keychain, read-only API | missing | todo |
| 35 | Google Classroom | web `lib/classroom*.ts` | Not on iOS either | n/a | skipped: not an iOS feature |
| 36 | Widgets, Live Activities, haptics, camera scan, Vision OCR, share sheet, lock-screen controls, App Store rating | various | Phone hardware and OS surfaces | n/a | skipped: phone-only |
| 37 | Smart Capture V1/V2 parsers | `SmartCapture.swift`, `SmartCaptureV2.swift` | Older engines behind the `capture.engine` switch | n/a | skipped: V3 replaces them on iOS too |
| 38 | Game state (XP, pet, boss) | `GameBlobs` (D-011) | Kept opaquely on iOS, as here | have | skipped: not an iOS feature |

## iOS and web disagreements

Filled in as they were found; the web won unless it says otherwise.

| Where | iOS | Web | Desktop |
|---|---|---|---|

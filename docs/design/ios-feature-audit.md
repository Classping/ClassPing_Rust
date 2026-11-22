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
| Task list, filters, Open/Done, tick, undo | `Screens/Tasks/AssignmentsView.swift` | `domain/task_view.rs`, `app/tasks.rs` | have; grouping in row 32 |
| Task form, estimate, checklist, repeat | `AssignmentFormView.swift` | `domain/task_form.rs`, `recurrence.rs` | have |
| Class form, meetings, colour, link, archive | `Courses/CourseFormView.swift` | `domain/class_form.rs` | partial, see row 11 |
| Notes: editor, format bar, reader, columns, tables, search, notebooks, up next, recent | `Screens/Notes/*`, `NoteFormat`, `NoteMarkdown` | `domain/notes/*`, `ui/notes.slint` | have; desktop adds print and Word |
| Grades, GPA, goals, scales, past terms, finals date | `Screens/Grades/*`, `GPA.swift`, `ScaleDraft.swift` | `gpa.rs`, `grade_form.rs`, `grade_view.rs` | have |
| Study timer, Pomodoro, focus mode, sessions | `Screens/Study/*`, `Study.swift` | `domain/study.rs`, `ui/study.slint` | have except sound (row 10) |
| Reminders: class, after class, task nag, leads, check-ins, quiet hours | `Reminders.swift`, `ReminderPlan.swift` | `domain/reminders.rs` | rules have; task controls in row 2 |
| Online classes: link, Join window | `OnlineClass.swift` | `domain/online.rs` | have |
| ICS and CSV import, live feeds and reconcile | `ICSImport`, `CSVImport`, `FeedReconcile`, `FeedRefreshView` | `domain/imports.rs`, `sync/imports.rs` | have |
| Backup v4, restore preview, Recently Deleted, undo | `Backup.swift`, `Recovery.swift` | `domain/backup.rs`, `recovery.rs` | have; planning data (rows 5, 7) and undo-restore (row 25) added |
| Sign-in, sync, merge, planner storage switch | `Sync/*`, `Merge.swift` | `crates/sync` | have; conflict review is still open on every client (`ONLINE_FIRST_PLAN.md` step 5) |
| Profile hub, appearance, photo | `Screens/Profile/*` | `domain/profile_hub.rs`, `ui/profile.slint` | have |
| Deep links, notification routes | `PostClass.swift` routes | `integrations/deep_link.rs` | have |

## Gaps

| # | iOS feature | iOS source | What it does | Desktop before | Decision |
|---|---|---|---|---|---|
| 1 | Task detail page | `Tasks/AssignmentDetailView.swift` | Read view of one task: class, deadline, Complete, brief, details, checklist, linked notes, Open class, Delete | missing (only the edit form) | implemented in `95b49db` (`app/task_detail.rs`, `ui/task_detail.slint`) |
| 2 | Task reminder card | `Tasks/TaskReminderCard.swift`, `Store+Planning.swift` | Daily nudge switch, warn me early (1 week, 3 days, 2 days), snooze presets, Wake it | missing (rules exist in `reminders.rs`) | implemented in `4f054f1` (`domain/task_reminders.rs`) and `95b49db` |
| 3 | Exam prep | `Logic/ExamPrep.swift`, `ExamPrepCard` (web `lib/exam-prep.ts`) | Five-step ladder written to the checklist, minutes focused against planned, "Study on …" | missing | implemented in `4f054f1` (`domain/exam_prep.rs`) and `95b49db` |
| 4 | Plan the work | `PlanWorkCard` (web `lib/planning.ts`) | One work day per task, synced in `task_plans` | missing (rows only kept whole) | implemented in `4f054f1` (`domain/planning.rs`) and `95b49db`; `task_plans` syncs as before |
| 5 | Study time: estimate, override, study blocks | `PersonalPlanning.swift`, `StudyScheduler.swift`, `StudyTimeCard.swift` | Typical minutes from your own history, planning minutes, blocks in free time | missing | partial, `4f054f1` (`personal_planning.rs`, `study_scheduler.rs`) and `95b49db`: estimates, override and study blocks work. Not ported: iOS's shadow quantile model, which nothing on screen reads and which rebuilds itself from the saved examples |
| 6 | Grade follow-up | `Logic/AcademicFollowUp.swift`, `GradeFollowUpCard` | Five days after finishing graded work: "How did it go?" card and one notification; the grade links to the task | missing | implemented in `4f054f1` (`domain/follow_up.rs`) and `8f43722` (card, notification, grade → task link) |
| 7 | Device-only fields survive a pull | `Store+Sync.swift` (`fc011cd`) | `createdAt`, `completedAt`, `planningOverrideMinutes`, `gradeFollowUpSkippedAt`, grade→task link kept when the server's row has none | missing (would be wiped) | implemented in `4f054f1` (`domain/device_fields.rs`, migration 0009, `sync/engine.rs`) |
| 8 | Smart Capture V3 | `Logic/Capture/*`, `QuickCaptureSheet`, `CapturePrompts` | One sentence to a task, with chips that ask instead of guessing | missing | implemented in `6c3561e` (`domain/capture/`, the fixture both phones share) and `414cc2f` (Quick add, ⌘/Ctrl+K) |
| 9 | Post-class prompt | `Screens/Prompt/PostClassPrompt.swift`, `PostClass.swift` | "Did this class come with an assignment?" → form with the class picked, or a sign-off naming the next class; banner can be dismissed | partial (banner opens an empty form, can't be dismissed) | implemented in `8f43722` (`app/today_extras.rs`); Yes opens the task form with the class picked |
| 10 | Ambient sound | `Logic/Ambient.swift`, `Audio/AmbientPlayer.swift` (web `lib/ambient.ts`) | Rain, Deep noise, Waves under the timer | missing | implemented in `414cc2f` (`domain/ambient.rs`, `integrations/sound.rs`); Windows playback not tried |
| 11 | Class form details | `CourseFormView.swift` | Teacher, credits, notes, class format, reminder switch, check-in rhythm, Save & add another | missing (kept in `extra`) | implemented in `9ca196e` (`domain/class_form.rs`, `ui/classes.slint`) |
| 12 | Term setup sheet | `Import/TermSetupSheet.swift` | Once, after the first class or import | missing | implemented in `6344ade` (`domain/term_setup.rs`) and `9ca196e` (`app/setup.rs`) |
| 13 | Start a new term | `Profile/SemesterSection.swift`, `Store+Profile.archiveTerm` | Archives every class under a term name, clears the dates | missing | implemented in `6344ade` and `9ca196e` (Profile → Term & finals) |
| 14 | Paste schedule | `PasteSchedule.swift`, `PasteScheduleView.swift` (web `lib/paste-schedule.ts`) | Paste a timetable, review rows, add | missing | implemented in `6344ade` (`domain/paste_schedule.rs`) and `9ca196e` (`ui/setup.slint`) |
| 15 | Calendar export | `CalendarExport.swift`, `CalendarCard.swift` (web `lib/calendar.ts`) | `classping.ics` | missing | implemented in `6344ade` (`domain/calendar_export.rs`) and `7b9e915` (Profile → Reminders) |
| 16 | Term report | `GradeReport.swift`, `TermReportCard.swift` (web `lib/report.ts`) | `classping-grades.csv` | missing | implemented in `6344ade` (`domain/grade_report.rs`) and `969ec38` (Grades header). CSV only, as on iOS; the web's printable PDF is made by its server and needs a paid route |
| 17 | Quotes | `Quotes.swift`, `QuoteBanner.swift` (web `lib/quotes.ts`) | A line that changes every two hours, your own list | missing (synced only) | implemented in `8f43722` (`domain/quotes.rs`) |
| 18 | Tidy note | `NoteTidy.swift`, `NoteTidySheet.swift` (web `lib/tidy-note.ts`, `line-diff.ts`) | On-device layout tidy with a diff, Apply and Undo | missing | implemented in `6344ade` (`domain/notes/tidy.rs`) and `ad7ea6f` |
| 19 | Quick task from a note | `QuickTask.swift`, `QuickTaskSheet.swift` | Bell and plus file work for the note's class | missing | implemented in `6344ade` (`domain/quick_task.rs`) and `ad7ea6f` |
| 20 | Note ↔ task links | `AssignmentDetailView` linked notes | Link, unlink, new linked note | missing (field kept) | implemented in `95b49db` (in the task detail) |
| 21 | New page near the limit | `NoteView.swift` | Past 90% of 20,000 characters: count and New page | missing | implemented in `ad7ea6f`, with saving half a second after typing stops |
| 22 | Handout import | `HandoutImport*.swift`, `HandoutWorkflow.swift` (web `lib/handout.ts`) | Text of a handout → note and dated work to review | missing | partial, `969ec38` (`domain/handout.rs`, `app/handout.rs`, `app/pdf.rs`): pasted text, text files and PDFs with text, reviewed into tasks, a note and the class format. Missing: scans and photos, which need an OCR engine |
| 23 | Handout library, search, outline, citations | `HandoutLibraryView`, `HandoutSearch`, `HandoutOutline`, `HandoutCitation` | Saved page images and block positions, searched and outlined | missing | partial, `9d982ec` (`domain/handout_study.rs`): search inside a note, review outline (definitions, examples, questions) with the citation rules, copy with its page. Missing: page images, the positions to highlight on them, corrections and scan confidence, which exist only where OCR ran; and the library, because iOS's is a list of saved page images while here a handout is a note in its class |
| 24 | Clear all data | `DataSection.swift`, `Store+Backup.clearData` | Empties the planner, keeps preferences, two steps | missing | implemented in `a5915ab` (one transaction), `7b9e915` (Profile → Your data) and `9d982ec` (empty progress written as the web writes it). Synced planners clear only while connected |
| 25 | Undo a restore | `Store+Backup.undoRestore` | Puts back exactly what was here | missing | implemented in `7b9e915`; in memory, until it's kept, used or the app quits, as on iOS |
| 26 | Quiet-hours times | `RemindersSection.swift` | From / until editing and the live line | partial (on/off only) | implemented in `7b9e915` |
| 27 | Email preferences | `EmailPrefsCard.swift` (web `app/api/email/prefs`) | One switch per email stream, held by the server | missing | implemented in `a5915ab` (`domain/web_account.rs`, `sync/account_client.rs`) and `7b9e915`; tested against a mock server only |
| 28 | Review card | `ReviewCard.swift` (web `app/api/feedback`) | Stars and a comment, emailed to Kelvin | missing | implemented in `a5915ab` and `7b9e915`; mock server only |
| 29 | Name from the account | `AccountName.swift` | Fills an empty Student Pass name on sign-in | missing | implemented in `a5915ab` and `7b9e915`, after the pull, never over a typed or synced name |
| 30 | Delete account | `AccountCard.swift` (web `app/api/account`) | Two steps, then account, server and device data | missing | implemented in `a5915ab`, `7b9e915` and `9d982ec`; mock server only. If the session is older than 10 minutes the server asks for a fresh sign-in, so it says to sign out and in again |
| 31 | Photo upload | `WebAPI.uploadAvatar` (web `app/api/avatar`) | Photo to https, data URI as fallback | partial (data URI only, syncs) | implemented in `a5915ab` and `7b9e915`; mock server only, the data URI stays when the upload fails |
| 32 | Tasks grouping, remembered filters, compact Up first | `TaskGroups.swift`, `AssignmentsView` | Group by due date or by class, choices remembered | partial | implemented in `9d982ec` (`domain/task_view.rs`): group by due date or class, tab, filters and grouping remembered per planner on this device, compact Up first. Not copied: iOS's Widgets / List switch, a layout choice left to the design pass |
| 33 | Calendar planning of exams on Up first | `HomeSections.UpFirstCard` | "Plan study" before an exam | partial ("Open") | implemented in `4f054f1` and `95b49db` (rows 1 and 3) |
| 34 | Brightspace grade import (D-014) | `BrightspaceImport*.swift`, `BrightspaceClient.swift` | Isolated WebView SSO, session cookies in the Keychain, read-only API | missing | skipped: UMS sign-in is SSO inside an isolated `WKWebView`, and the client reuses that view's session cookies (`BrightspaceImportView.swift`, `BrightspaceClient.swift`). The desktop has no embedded web view, adding one (wry/WebView2) is the heavyweight dependency the rules exclude, and the system browser can't hand its cookies over. There is no server route or API key to use instead |
| 35 | Google Classroom | web `lib/classroom*.ts` | Not on iOS either | n/a | skipped: not an iOS feature |
| 36 | Widgets, Live Activities, haptics, camera scan, Vision OCR, share sheet, lock-screen controls, App Store rating | various | Phone hardware and OS surfaces | n/a | skipped: phone-only |
| 37 | Smart Capture V1/V2 parsers | `SmartCapture.swift`, `SmartCaptureV2.swift` | Older engines behind the `capture.engine` switch | n/a | skipped: V3 replaces them on iOS too |
| 38 | Game state (XP, pet, boss) | `GameBlobs` (D-011) | Kept opaquely on iOS, as here | have | skipped: not an iOS feature |

## iOS and web disagreements

Filled in as they were found; the web won unless it says otherwise.

| Where | iOS | Web | Desktop |
|---|---|---|---|
| New self-paced class, check-in | every 2 days | off | web: off |
| Meeting link | kept only for a "live" class | kept for any | web |
| Handout → tasks | `HandoutWorkflow.swift` over Smart Capture V2, one candidate per paragraph, any cue word | `lib/handout.ts`, one per line, needs a date or "due" | web |
| Class format cues | no "remote class", "remote course", "asynchronous class" or "in person course" | `lib/class-format.ts` | web |
| Task list by due date | Overdue, This week, Next week, Later, No deadline | Overdue, Today, Next 7 days, Later, No deadline | web; by class is iOS's, which the web lacks |
| Email streams | five | six (online check-ins) | web: six |
| Quick add | on-device Smart Capture V3 | `/api/parse/task`, a server model | iOS: it works offline, and the shared fixture pins it |
| Clear all data, progress | trophies, XP and boss removed from the document | written as empty states | web, so another device reads "none" |
| Clear all data, server | deletes follow at the next sync | deleted at once | deletes are pushed before the next pull, and only while connected |
| A question's quoted evidence in a review outline | the whole paragraph, so a long one can't be verified | no such screen | the sentence it was made from |
| Check-in card and prompt | emoji in the text | no emoji | icons |
| Due-time reminder hint | "needs a due date and time before it" | no such control | "after it", which is what the rule does |

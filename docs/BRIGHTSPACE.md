---
title: " UMS Brightspace import"
date: 2026-12-05
generated_by: skills-for-architects
---

# UMS Brightspace import

Profile → Import → **UMS Brightspace**. Ported from iOS
`BrightspaceImportView` (decision D-014), and extended from grades to a
whole semester. Read-only: ClassPing never writes to Brightspace.

## The flow

1. **Sign in.** The University of Maine System sign-in opens inside the
   sheet (WKWebView on macOS, WebView2 on Windows). Two-step verification
   happens there. If this device is still signed in, the step is skipped.
2. **Pick a semester.** Courses are grouped by Brightspace's semester, then
   the term in the course's name or code, then the season of its start
   date. The one running today is chosen first.
3. **Check the classes.** A **Classes to import** table lists every course
   with its code and section, where it goes (new class, an existing class,
   or skipped), its meeting times and how much work and how many grades it
   has. Below it, each course is a new class, one you already have
   (suggested when the code or name matches), or skipped. Meeting times are
   recognised, in order of trust, from:
   - the course calendar: the same weekday and times in two or more weeks;
   - the course description (`TuTh 11:00-12:15 PM`, `MWF 10-10:50am`);
   - a schedule the student pastes (MaineStreet or any timetable), matched
     to courses by code or name.

   Anything missing can be typed in, or left blank and added later. A
   ticked time that can't be read blocks Next, and the row says why.
4. **Choose work and grades.** One table per class (subject): assignments
   (dropbox folders), quizzes, and exams that exist only as calendar events,
   with columns Item, Type, Due, Grade (score and percentage), Weight and
   **What happens**. Each grade sits on the row of the work it marks: the
   folder Brightspace links it to, else the same title in that course; a
   grade with no work of its own gets its own row
   (`domain::brightspace::review`, the same matching as the import).
   Upcoming work is ticked; past and undated work isn't, unless its grade
   is. Released numeric grades are ticked unless already imported (here or
   on a phone: the ids match iOS). A row's tick covers its work and grade
   together, and each class has All and None.
5. **Add.** One transaction: classes, tasks, grades and (if chosen) the
   semester's dates. Nothing is half-saved. Importing again adds only what's
   new.

## Where the code is

| Part | File |
| --- | --- |
| Rules (titles, semesters, times, the import plan, the review tables) | `crates/domain/src/brightspace/` |
| API reads, paging, limits, errors | `crates/sync/src/brightspace.rs` |
| Web view and the fetch bridge (R-7) | `crates/app/src/brightspace_web.rs` |
| Sheet state, background reads, import | `crates/app/src/brightspace.rs` |
| Layout | `ui/brightspace.slint` |

## Privacy and safety

- Reads run as same-origin `fetch` calls inside the signed-in Brightspace
  page; only the JSON comes back. ClassPing never sees the cookies, so they
  can't reach the planner database, a log or cloud sync.
- Only HTTPS pages on `maine.edu`, `brightspace.com`, `duosecurity.com` and
  Microsoft's sign-in hosts may open. Anything else is stopped and named.
- Only `/d2l/api/` paths on `courses.maine.edu` are requested, and only the
  Brightspace page may answer them.
- The sign-in stays in the web view's own store (on Windows, under
  ClassPing's local data folder) until UMS ends it. **Forget my UMS
  sign-in** clears it.

## Limits

- At most 60 records per course per list, 4 requests at a time, 8 MB per
  answer, 40 s per request.
- Pass/fail, text and ungraded values aren't imported (the sheet counts
  them). Weights come from Brightspace when the course is weighted, else 1.
- A course that refuses grades still brings its class and work.
- If a quiz or calendar page is malformed, repeats, leaves the UMS API, or
  exceeds the page limit, the preview keeps records already read and warns
  that the course is incomplete. Review those rows before adding them.
- Older selected courses get their description when the semester is read,
  even if they were beyond the 60 course-detail reads used to build the
  semester picker.
- Linux builds show the sheet but can't sign in.

## Acceptance check (needs a UMS account)

1. `cargo run --release`, Profile → Import → Import from Brightspace →
   Sign in with UMS. Sign in, including Duo or Microsoft MFA.
2. The semester list shows this term first. Pick it.
3. Each class shows its code and section; times appear for classes whose
   calendar has lectures. Paste a MaineStreet schedule and press Read
   times: the rest fill in.
4. Next: upcoming work is ticked, grades listed with points. Add.
5. The classes, tasks and grades appear; graded tasks are finished.
6. Import the same semester again: nothing new is added.
7. Close and reopen ClassPing, open the import: no sign-in needed.
   **Forget my UMS sign-in**, open again: sign-in needed.
8. Repeat 1–5 on Windows.

To open the real sign-in straight away:
`CLASSPING_DB=/tmp/scratch.sqlite CLASSPING_SHEET=brightspace-signin cargo run --release`.

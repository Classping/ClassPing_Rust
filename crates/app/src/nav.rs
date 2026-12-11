//! Where the window is, and what a key press or menu choice does.
//!
//! Mirrors the web's `components/Sidebar.tsx` (four destinations, Profile at
//! the foot) and `components/NewMenu.tsx` (the "+ New" choices, Esc closes).
//! Kept as plain Rust with no Slint types so every rule is tested without a
//! window; `main.rs` converts to and from the generated Slint enums.

use classping_domain::TaskKind;

/// The screens, in sidebar order. The web's routes are in brackets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    /// `/home`
    #[default]
    Today,
    /// `/classes`
    Notes,
    /// `/tasks`
    Tasks,
    /// `/grades`
    Grades,
    /// `/settings`, reached from your name at the foot of the column.
    Settings,
    About,
    /// Recently Deleted, reached from Settings and the class list.
    Trash,
    /// `/week`: the full planner grid, reached from Today's week strip.
    Week,
}

impl Screen {
    /// The four sidebar destinations, the ones ⌘/Ctrl+1–4 reach.
    pub const NAV: [Self; 4] = [Self::Today, Self::Notes, Self::Tasks, Self::Grades];

    /// For the `CLASSPING_SCREEN` dev switch: a name ("tasks") or the old
    /// number (0 Today … 4 About), so existing screenshot scripts keep working.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "0" | "today" => Some(Self::Today),
            "1" | "notes" => Some(Self::Notes),
            "2" | "tasks" => Some(Self::Tasks),
            "3" | "grades" => Some(Self::Grades),
            "4" | "about" => Some(Self::About),
            "5" | "settings" => Some(Self::Settings),
            "trash" | "deleted" => Some(Self::Trash),
            "week" | "planner" => Some(Self::Week),
            _ => None,
        }
    }
}

/// What floats above the current screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sheet {
    #[default]
    None,
    NewMenu,
    ClassEditor,
    TaskEditor,
    GradeEditor,
    /// The restore preview, after a backup file is picked.
    Restore,
    /// The study timer, opened from a saved task's sheet.
    Study,
    /// A class's details, opened from a block on the week grid.
    ClassDetail,
    /// Recent pings, opened from the bell on Today.
    Pings,
    /// One task in full, opened from any list.
    TaskDetail,
    /// "Did this class come with an assignment?"
    PostClass,
    /// Quick add: one sentence.
    Capture,
    /// "When does your semester run?", once.
    TermSetup,
    /// Pasting a timetable.
    Paste,
    /// Tidying the open note.
    Tidy,
    /// A reminder or an assignment for the open note's class.
    QuickTask,
    /// Importing a handout.
    Handout,
    /// The open note's review outline and search.
    StudyNote,
    /// Importing a semester from UMS Brightspace.
    Brightspace,
}

/// Something the student asked for, by key or by menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Go(Screen),
    OpenNewMenu,
    /// Quick add, one sentence at a time.
    Capture,
    NewTask(TaskKind),
    NewClass,
    NewGrade,
    /// Esc: close whatever is on top.
    Close,
}

/// One key press, as Slint reports it.
#[derive(Debug, Clone, Default)]
pub struct KeyPress<'a> {
    pub text: &'a str,
    pub control: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Slint's text for the Escape key (`Key.Escape`).
pub const ESCAPE: &str = "\u{1b}";

/// The shortcut a key press means, if any.
///
/// "Primary" is ⌘ on a Mac and Ctrl on Windows. Rather than guess which flag
/// the toolkit sets for ⌘ on each OS, either one counts, but never with Alt:
/// on Windows Ctrl+Alt is AltGr, which types characters such as `@`.
pub fn command_for(key: &KeyPress<'_>, sheet: Sheet) -> Option<Command> {
    if key.text == ESCAPE {
        return (sheet != Sheet::None).then_some(Command::Close);
    }
    let primary = (key.control || key.meta) && !key.alt;
    if !primary {
        return None;
    }
    match key.text.to_ascii_lowercase().as_str() {
        // ⌘N makes a task, like the web's default New choice (Assignment).
        "n" if !key.shift => Some(Command::NewTask(TaskKind::Assignment)),
        // ⇧⌘N for a class: the second most common thing to add.
        "n" => Some(Command::NewClass),
        // ⌘K, where many apps keep "type what you want".
        "k" if !key.shift => Some(Command::Capture),
        "," => Some(Command::Go(Screen::Settings)),
        digit => digit
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| Screen::NAV.get(i).copied())
            .map(Command::Go),
    }
}

/// Esc or ⌘[ (Ctrl+[ on Windows) on Profile steps back from a section to the
/// hub, like the iOS back swipe. Only with nothing floating on top: then Esc
/// belongs to the sheet. The caller checks that a section is actually open.
pub fn profile_back(key: &KeyPress<'_>, sheet: Sheet, screen: Screen) -> bool {
    if screen != Screen::Settings || sheet != Sheet::None {
        return false;
    }
    let primary = (key.control || key.meta) && !key.alt;
    key.text == ESCAPE || (primary && key.text == "[")
}

/// How a new screen comes in. It moves along the sidebar, so the page travels
/// the same way the highlight just did: down the column, it rises into place;
/// up the column, it settles down from above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entrance {
    /// Shown at once: a shortcut, or nothing changed.
    Instant,
    FromBelow,
    FromAbove,
}

impl Screen {
    /// Top-to-bottom place in the window's column. Week sits just under Today
    /// (its tab stays lit there), Profile and what it opens sit at the foot.
    const fn depth(self) -> u8 {
        match self {
            Self::Today => 0,
            Self::Week => 1,
            Self::Notes => 2,
            Self::Tasks => 3,
            Self::Grades => 4,
            Self::Settings => 5,
            Self::About => 6,
            Self::Trash => 7,
        }
    }
}

/// How `to` arrives after `from`. Shortcuts (⌘1–4, ⌘,) arrive instantly:
/// they are pressed far too often to wait on, and the hand is on the keys,
/// not watching the sidebar.
pub fn entrance(from: Screen, to: Screen, by_key: bool) -> Entrance {
    if by_key || from == to {
        Entrance::Instant
    } else if to.depth() > from.depth() {
        Entrance::FromBelow
    } else {
        Entrance::FromAbove
    }
}

/// Where the window ends up after a command: (screen, sheet).
///
/// Going to a screen closes any sheet, so a shortcut never leaves an editor
/// floating over a screen it doesn't belong to.
pub fn apply(screen: Screen, cmd: Command) -> (Screen, Sheet) {
    match cmd {
        Command::Go(to) => (to, Sheet::None),
        Command::OpenNewMenu => (screen, Sheet::NewMenu),
        Command::Capture => (screen, Sheet::Capture),
        Command::NewTask(_) => (screen, Sheet::TaskEditor),
        Command::NewClass => (screen, Sheet::ClassEditor),
        Command::NewGrade => (screen, Sheet::GradeEditor),
        Command::Close => (screen, Sheet::None),
    }
}

/// The "+ New" menu's choices, everyday ones first (NewMenu.tsx). "More"
/// reveals the rest. Note joins when the menu can open a new note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuChoice {
    pub label: &'static str,
    pub command: Command,
}

pub fn new_menu(more: bool) -> Vec<MenuChoice> {
    let mut items = vec![
        MenuChoice {
            label: "Quick add",
            command: Command::Capture,
        },
        MenuChoice {
            label: "Assignment",
            command: Command::NewTask(TaskKind::Assignment),
        },
        MenuChoice {
            label: "Exam",
            command: Command::NewTask(TaskKind::Exam),
        },
        MenuChoice {
            label: "Reminder",
            command: Command::NewTask(TaskKind::Reminder),
        },
    ];
    if more {
        items.push(MenuChoice {
            label: "Class",
            command: Command::NewClass,
        });
        items.push(MenuChoice {
            label: "Grade",
            command: Command::NewGrade,
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_arrives_from_the_side_of_the_column_it_sits_on() {
        assert_eq!(entrance(Screen::Today, Screen::Tasks, false), Entrance::FromBelow);
        assert_eq!(
            entrance(Screen::Grades, Screen::Notes, false),
            Entrance::FromAbove
        );
        // Profile is at the foot of the column, under every tab.
        assert_eq!(
            entrance(Screen::Grades, Screen::Settings, false),
            Entrance::FromBelow
        );
        assert_eq!(
            entrance(Screen::Settings, Screen::Today, false),
            Entrance::FromAbove
        );
        // The planner opens under Today, so Notes is still further down.
        assert_eq!(entrance(Screen::Today, Screen::Week, false), Entrance::FromBelow);
        assert_eq!(entrance(Screen::Week, Screen::Notes, false), Entrance::FromBelow);
    }

    #[test]
    fn shortcuts_and_staying_put_arrive_instantly() {
        assert_eq!(entrance(Screen::Today, Screen::Tasks, true), Entrance::Instant);
        assert_eq!(entrance(Screen::Tasks, Screen::Tasks, false), Entrance::Instant);
    }

    #[test]
    fn the_week_planner_has_a_dev_name() {
        assert_eq!(Screen::parse("week"), Some(Screen::Week));
        assert_eq!(Screen::parse("Planner"), Some(Screen::Week));
    }

    fn key(text: &str) -> KeyPress<'_> {
        KeyPress {
            text,
            ..KeyPress::default()
        }
    }

    fn primary(text: &str) -> KeyPress<'_> {
        KeyPress {
            text,
            control: true,
            ..KeyPress::default()
        }
    }

    #[test]
    fn number_shortcuts_reach_the_four_destinations() {
        assert_eq!(
            command_for(&primary("1"), Sheet::None),
            Some(Command::Go(Screen::Today))
        );
        assert_eq!(
            command_for(&primary("2"), Sheet::None),
            Some(Command::Go(Screen::Notes))
        );
        assert_eq!(
            command_for(&primary("3"), Sheet::None),
            Some(Command::Go(Screen::Tasks))
        );
        assert_eq!(
            command_for(&primary("4"), Sheet::None),
            Some(Command::Go(Screen::Grades))
        );
        assert_eq!(command_for(&primary("5"), Sheet::None), None);
        assert_eq!(command_for(&primary("0"), Sheet::None), None);
    }

    #[test]
    fn command_or_control_both_count_as_primary() {
        let mac = KeyPress {
            text: "n",
            meta: true,
            ..KeyPress::default()
        };
        assert_eq!(
            command_for(&mac, Sheet::None),
            Some(Command::NewTask(TaskKind::Assignment))
        );
        assert_eq!(
            command_for(&primary("N"), Sheet::None),
            Some(Command::NewTask(TaskKind::Assignment))
        );
    }

    #[test]
    fn shift_n_makes_a_class() {
        let k = KeyPress {
            shift: true,
            ..primary("N")
        };
        assert_eq!(command_for(&k, Sheet::None), Some(Command::NewClass));
    }

    #[test]
    fn plain_keys_and_altgr_are_left_alone() {
        assert_eq!(command_for(&key("n"), Sheet::None), None);
        assert_eq!(command_for(&key("1"), Sheet::None), None);
        // Ctrl+Alt is AltGr on Windows: typing, not a shortcut.
        let altgr = KeyPress {
            alt: true,
            ..primary("2")
        };
        assert_eq!(command_for(&altgr, Sheet::None), None);
    }

    #[test]
    fn escape_closes_only_when_something_is_open() {
        assert_eq!(command_for(&key(ESCAPE), Sheet::None), None);
        assert_eq!(command_for(&key(ESCAPE), Sheet::NewMenu), Some(Command::Close));
        assert_eq!(command_for(&key(ESCAPE), Sheet::TaskEditor), Some(Command::Close));
    }

    #[test]
    fn profile_back_only_on_profile_with_nothing_on_top() {
        let cmd_bracket = KeyPress {
            text: "[",
            meta: true,
            ..KeyPress::default()
        };
        assert!(profile_back(&key(ESCAPE), Sheet::None, Screen::Settings));
        assert!(profile_back(&cmd_bracket, Sheet::None, Screen::Settings));
        assert!(!profile_back(&key("["), Sheet::None, Screen::Settings));
        assert!(!profile_back(&key(ESCAPE), Sheet::Restore, Screen::Settings));
        assert!(!profile_back(&key(ESCAPE), Sheet::None, Screen::Today));
    }

    #[test]
    fn going_somewhere_closes_the_sheet() {
        assert_eq!(
            apply(Screen::Today, Command::Go(Screen::Tasks)),
            (Screen::Tasks, Sheet::None)
        );
        assert_eq!(
            apply(Screen::Notes, Command::NewClass),
            (Screen::Notes, Sheet::ClassEditor)
        );
        assert_eq!(apply(Screen::Notes, Command::Close), (Screen::Notes, Sheet::None));
        assert_eq!(
            apply(Screen::Grades, Command::NewGrade),
            (Screen::Grades, Sheet::GradeEditor)
        );
    }

    #[test]
    fn menu_shows_everyday_choices_first_and_class_behind_more() {
        let short: Vec<_> = new_menu(false).iter().map(|c| c.label).collect();
        assert_eq!(short, ["Quick add", "Assignment", "Exam", "Reminder"]);
        let long: Vec<_> = new_menu(true).iter().map(|c| c.label).collect();
        assert_eq!(
            long,
            ["Quick add", "Assignment", "Exam", "Reminder", "Class", "Grade"]
        );
    }

    #[test]
    fn screen_parses_names_and_old_numbers() {
        assert_eq!(Screen::parse("tasks"), Some(Screen::Tasks));
        assert_eq!(Screen::parse(" About "), Some(Screen::About));
        assert_eq!(Screen::parse("4"), Some(Screen::About));
        assert_eq!(Screen::parse("settings"), Some(Screen::Settings));
        assert_eq!(Screen::parse("trash"), Some(Screen::Trash));
        assert_eq!(Screen::parse("month"), None);
    }
}

//! A note edited on two devices at once keeps both bodies (web
//! `lib/store.tsx`, the note merge): the server's version keeps the original
//! row, and this device's unsent version becomes a new note beside it, titled
//! "Conflicted copy, …". Nobody's typing is thrown away, and there's no merge
//! screen to discover: the student reads both.

use classping_domain::notes::{Note, conflict_title};

use crate::merge::Conflict;

/// This device's side of each conflict, as a new note with a fresh id.
pub fn conflict_copies(
    conflicts: &[Conflict<Note>],
    mut new_id: impl FnMut() -> String,
    now_ms: i64,
) -> Vec<Note> {
    conflicts
        .iter()
        .map(|c| Note {
            id: new_id(),
            title: conflict_title(&c.local.title),
            updated_at: now_ms,
            ..c.local.clone()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, title: &str, body: &str) -> Note {
        Note {
            id: id.into(),
            class_id: "bio".into(),
            task_id: None,
            date: "2026-11-19".into(),
            title: title.into(),
            body: body.into(),
            updated_at: 1,
            deleted_at: None,
        }
    }

    #[test]
    fn keeps_this_devices_body_as_a_titled_copy() {
        let c = Conflict {
            id: "n1".into(),
            local: note("n1", "Lecture 4", "my notes"),
            server: note("n1", "Lecture 4", "laptop notes"),
        };
        let mut n = 0;
        let copies = conflict_copies(
            &[c],
            || {
                n += 1;
                format!("new{n}")
            },
            99,
        );
        assert_eq!(copies.len(), 1);
        let copy = &copies[0];
        assert_eq!((copy.id.as_str(), copy.body.as_str()), ("new1", "my notes"));
        assert_eq!(copy.title, conflict_title("Lecture 4"));
        assert_eq!((copy.class_id.as_str(), copy.updated_at), ("bio", 99));
    }
}

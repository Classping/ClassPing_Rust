//! Reading a PDF's text, in a process of its own.
//!
//! A PDF is a stranger's file, and the release build aborts on a panic, so a
//! malformed one must never be parsed inside the planner. ClassPing starts
//! itself again with a hidden argument; that copy prints the text and exits,
//! and if it crashes or hangs, only the import fails.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use classping_domain::handout::Page;

const ARG: &str = "--classping-read-pdf";
const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// Far more text than any syllabus, and well within memory.
const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
const PAGE_BREAK: char = '\u{c}';

const UNREADABLE: &str = "This PDF couldn't be read. Try an unlocked one, or paste its text.";

/// The child's half: true when this launch was only to read a PDF.
pub fn ran_as_reader() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != ARG) {
        return false;
    }
    let read = args
        .next()
        .and_then(|path| pdf_extract::extract_text_by_pages(Path::new(&path)).ok());
    if let Some(pages) = read {
        let text = pages.join(&PAGE_BREAK.to_string());
        let _ = std::io::stdout().write_all(text.as_bytes());
    } else {
        std::process::exit(1);
    }
    true
}

/// The parent's half. Blocks: call it off the UI thread.
pub fn read(path: &Path) -> Result<Vec<Page>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("Could not open the file: {e}"))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err("That PDF is over 25 MB. Try a smaller one.".into());
    }
    let exe = std::env::current_exe().map_err(|_| UNREADABLE.to_owned())?;
    let mut child = Command::new(exe)
        .arg(ARG)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UNREADABLE.to_owned())?;
    // Read on a thread of its own, or a full pipe would stall the child.
    let out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(out) = out {
            let _ = out.take(MAX_TEXT_BYTES).read_to_end(&mut text);
        }
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    let finished = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    if !finished {
        return Err(UNREADABLE.into());
    }
    pages(&text)
}

fn pages(text: &str) -> Result<Vec<Page>, String> {
    let pages: Vec<Page> = text
        .split(PAGE_BREAK)
        .enumerate()
        .map(|(i, t)| Page {
            page: i + 1,
            text: tidy(t),
        })
        .filter(|p| !p.text.is_empty())
        .collect();
    if pages.is_empty() {
        // A scan is a picture of text, and reading those needs OCR.
        return Err("No text was found in this PDF. It may be a scan; try pasting its text.".into());
    }
    Ok(pages)
}

/// The extractor pads lines and leaves the page's empty space as blank lines.
fn tidy(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        if !(line.is_empty() && out.last().is_none_or(|l| l.is_empty())) {
            out.push(line);
        }
    }
    out.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_keep_their_numbers_and_lose_the_padding() {
        let text = "\n\n  Syllabus  \n\n\n\nQuiz 1 \u{c}   \n \u{c}Page three";
        let p = pages(text).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].page, p[0].text.as_str()), (1, "Syllabus\n\nQuiz 1"));
        assert_eq!((p[1].page, p[1].text.as_str()), (3, "Page three"));
        assert!(pages("\n \u{c} ").unwrap_err().contains("scan"));
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_crash() {
        assert!(read(Path::new("/no/such/file.pdf")).is_err());
    }
}

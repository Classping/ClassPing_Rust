//! The PDF helper is the app itself, started with a hidden argument: check it
//! prints a PDF's text, and that a broken file is an error and nothing worse.

use std::path::PathBuf;
use std::process::{Command, Output};

/// One page in a standard font, written by hand so no binary fixture is kept.
fn pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_owned(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let xref = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for at in offsets {
        out += &format!("{at:010} 00000 n \n");
    }
    out += &format!(
        "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    );
    out.into_bytes()
}

fn read(name: &str, bytes: &[u8]) -> Output {
    let path: PathBuf = std::env::temp_dir().join(format!("classping-test-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_classping"))
        .arg("--classping-read-pdf")
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    out
}

#[test]
fn prints_the_pdfs_text() {
    let out = read("good.pdf", &pdf("Database exam due Dec 3 at 5pm."));
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Database exam due Dec 3 at 5pm."));
}

#[test]
fn a_broken_file_fails_without_opening_the_app() {
    let out = read("bad.pdf", b"%PDF-1.4 this is not one");
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}

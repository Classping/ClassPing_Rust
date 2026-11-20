//! A local visual text editor inside the native Notes screen.
//!
//! Slint's TextInput has one style for the whole field. The OS web view gives
//! students normal selection, formatted text, undo and keyboard shortcuts;
//! the web app's lib/notes.ts conversion keeps the saved and synced body in
//! the existing Markdown format. No remote page or script is loaded.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;
use slint::ComponentHandle;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{Rect, WebView, WebViewBuilder};

use crate::{
    AppWindow, RichEditorBounds, State, Theme, export_note_word, note_status, print_note, save_note_draft,
    show_notes,
};

const MARKDOWN_JS: &str = include_str!("../../../ui/note-markdown.js");
const EDITOR_JS: &str = include_str!("../../../ui/rich-editor.js");

#[derive(Default)]
pub struct Controller {
    view: Option<WebView>,
    note_id: String,
    bounds: Option<Rect>,
    theme: Option<String>,
}

fn color(c: slint::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

fn js_string(text: &str) -> String {
    // An embedded script may contain a student's text, so a closing tag must
    // stay data instead of ending the script element.
    serde_json::to_string(text)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('<', "\\u003c")
}

fn document_page(note_id: &str, body: &str, theme_css: &str) -> String {
    let id = js_string(note_id);
    let body = js_string(body);
    format!(
        r##"<!doctype html><html><head><meta charset="utf-8"><style>
        :root{{{theme_css}}}
        *{{box-sizing:border-box}}
        html,body{{margin:0;width:100%;height:100%;background:var(--canvas);color:var(--ink);font:16px/1.55 Archivo,Arial,sans-serif}}
        #editor{{min-height:100%;padding:0 0 36px;outline:none;white-space:normal;overflow-wrap:anywhere;caret-color:var(--brand)}}
        #editor:empty:before{{content:'Start writing…';color:var(--muted)}}
        h1,h2,h3{{line-height:1.25;margin:0.8em 0 0.35em}}h1{{font-size:1.7em}}h2{{font-size:1.35em}}h3{{font-size:1.15em}}
        p{{margin:0.3em 0}}ul,ol{{padding-left:1.7em}}blockquote{{border-left:3px solid var(--brand);margin:0.6em 0;padding-left:1em;color:var(--muted)}}
        mark{{background:#fff3a3;color:#3a2f00}}code,pre{{font-family:Menlo,Consolas,monospace;background:var(--soft);border-radius:5px}}
        pre{{padding:12px;white-space:pre-wrap}}a{{color:var(--brand);text-decoration:underline}}
        table{{border-collapse:collapse;width:100%;margin:12px 0}}td,th{{border:1px solid var(--line);padding:7px;min-width:55px;text-align:left}}th{{background:var(--soft)}}
        .note-cols{{display:flex;gap:20px}}.note-col{{min-width:0;flex:1;border-right:1px solid var(--line);padding-right:16px}}.note-col:last-child{{border:0}}
        ul[data-checklist]{{list-style:none;padding-left:1.7em}}ul[data-checklist]>li{{position:relative}}ul[data-checklist]>li:before{{content:'☐';position:absolute;left:-1.45em;color:var(--brand);cursor:pointer}}ul[data-checklist]>li[data-checked=true]:before{{content:'☑'}}
        </style></head><body><div id="editor" contenteditable="true" role="textbox" aria-label="Note body" aria-multiline="true" spellcheck="true"></div>
        <script>var exports={{}};{MARKDOWN_JS};window.ClassPingNotes=exports;</script>
        <script>{EDITOR_JS};window.ClassPingEditor.setDocument({id},{body});</script>
        </body></html>"##
    )
}

fn rect(bounds: &RichEditorBounds) -> Option<Rect> {
    let (x, y, width, height) = (
        bounds.get_x(),
        bounds.get_y(),
        bounds.get_width(),
        bounds.get_height(),
    );
    if width < 30 || height < 30 {
        return None;
    }
    Some(Rect {
        position: LogicalPosition::new(f64::from(x), f64::from(y)).into(),
        size: LogicalSize::new(f64::from(width), f64::from(height)).into(),
    })
}

impl Controller {
    pub fn command(&self, action: &str) {
        let Some(view) = &self.view else { return };
        let action = js_string(action);
        if let Err(error) = view.evaluate_script(&format!("window.ClassPingEditor?.command({action})")) {
            eprintln!("note command failed: {error}");
        }
    }

    pub fn request(&self, action: &str) -> bool {
        let Some(view) = &self.view else { return false };
        if self.note_id.is_empty() {
            return false;
        }
        let action = js_string(action);
        if let Err(error) = view.evaluate_script(&format!("window.ClassPingEditor?.request({action})")) {
            eprintln!("note action failed: {error}");
            return false;
        }
        true
    }

    pub fn sync(&mut self, window: &AppWindow, state: &Rc<RefCell<State>>) -> Result<(), String> {
        let s = state.borrow();
        let visible = s.screen == crate::nav::Screen::Notes
            && !s.note_reading
            && s.note_draft.is_some()
            && window.window().is_visible();
        let Some(note) = s.note_draft.as_ref().filter(|_| visible) else {
            if let Some(view) = &self.view {
                let _ = view.set_visible(false);
            }
            self.note_id.clear();
            return Ok(());
        };
        let Some(bounds) = rect(&window.global::<RichEditorBounds>()) else {
            return Ok(());
        };
        if self.view.is_none() {
            let weak = window.as_weak();
            let st = Rc::clone(state);
            let html = document_page(&note.id, &note.body, &theme_css(window));
            let handle = window.window().window_handle();
            let view = WebViewBuilder::new()
                .with_html(html)
                .with_bounds(bounds)
                .with_visible(true)
                .with_navigation_handler(|url| url == "about:blank" || url.starts_with("data:text/html"))
                .with_ipc_handler(move |request| {
                    let Ok(message) = serde_json::from_str::<Value>(request.body()) else {
                        return;
                    };
                    let (Some(kind), Some(id), Some(body)) = (
                        message.get("type").and_then(Value::as_str),
                        message.get("id").and_then(Value::as_str),
                        message.get("body").and_then(Value::as_str),
                    ) else {
                        return;
                    };
                    let Ok(mut s) = st.try_borrow_mut() else { return };
                    let Some(note) = s.note_draft.as_mut().filter(|n| n.id == id) else {
                        return;
                    };
                    note.body = body.into();
                    let action = matches!(kind, "save" | "word" | "print" | "close" | "preview" | "create")
                        || kind.starts_with("select:");
                    let blank_new = (kind == "close" || kind == "create" || kind.starts_with("select:"))
                        && s.note_draft.as_ref().is_some_and(|draft| {
                            draft.title.trim().is_empty()
                                && draft.body.trim().is_empty()
                                && !s.notes.iter().any(|n| n.id == draft.id)
                        });
                    if action && !blank_new {
                        save_note_draft(&mut s);
                    }
                    let export = if action && s.note_error.is_empty() {
                        s.note_draft.clone()
                    } else {
                        None
                    };
                    drop(s);
                    let result = match (kind, export.as_ref()) {
                        ("word", Some(note)) => {
                            export_note_word(note).map_err(|e| format!("Could not export this note: {e}"))
                        }
                        ("print", Some(note)) => {
                            print_note(note).map_err(|e| format!("Could not print this note: {e}"))
                        }
                        _ => Ok(()),
                    };
                    let Ok(mut s) = st.try_borrow_mut() else { return };
                    if let Err(error) = result {
                        s.note_error = error;
                    }
                    if s.note_error.is_empty() {
                        match kind {
                            "close" => {
                                s.note_draft = None;
                                s.note_filter = "*".into();
                            }
                            "preview" => s.note_reading = true,
                            "create" => {
                                s.note_reading = false;
                                s.note_draft = Some(crate::Note {
                                    id: crate::new_id(),
                                    class_id: if s.note_filter == "*" {
                                        String::new()
                                    } else {
                                        s.note_filter.clone()
                                    },
                                    task_id: None,
                                    date: crate::now().date().to_string(),
                                    title: String::new(),
                                    body: String::new(),
                                    updated_at: crate::now_ms(),
                                    deleted_at: None,
                                });
                            }
                            _ => {}
                        }
                        if let Some(id) = kind.strip_prefix("select:") {
                            s.note_draft = s
                                .notes
                                .iter()
                                .find(|n| n.id == id && n.deleted_at.is_none())
                                .cloned();
                            s.note_reading = false;
                        }
                    }
                    if let Some(w) = weak.upgrade() {
                        if action {
                            show_notes(&w, &s);
                        } else {
                            w.set_note_status(note_status(&s, false));
                        }
                    }
                })
                .build_as_child(&handle)
                .map_err(|e| format!("Could not open the visual note editor: {e}"))?;
            self.view = Some(view);
            self.note_id = note.id.clone();
        }
        let Some(view) = &self.view else { return Ok(()) };
        if self.note_id != note.id {
            let id = js_string(&note.id);
            let body = js_string(&note.body);
            view.evaluate_script(&format!("window.ClassPingEditor?.setDocument({id},{body})"))
                .map_err(|e| e.to_string())?;
            self.note_id = note.id.clone();
        }
        if self.bounds != Some(bounds) {
            view.set_bounds(bounds).map_err(|e| e.to_string())?;
            self.bounds = Some(bounds);
        }
        let css = theme_css(window);
        if self.theme.as_ref() != Some(&css) {
            view.evaluate_script(&format!(
                "document.documentElement.style.cssText = {}",
                js_string(&css)
            ))
            .map_err(|e| e.to_string())?;
            self.theme = Some(css);
        }
        view.set_visible(true).map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn theme_css(window: &AppWindow) -> String {
    let theme = window.global::<Theme>();
    format!(
        "--canvas:{};--ink:{};--muted:{};--line:{};--brand:{};--soft:{}",
        color(theme.get_canvas()),
        color(theme.get_ink()),
        color(theme.get_muted()),
        color(theme.get_line()),
        color(theme.get_brand_ink()),
        color(theme.get_brand_soft()),
    )
}

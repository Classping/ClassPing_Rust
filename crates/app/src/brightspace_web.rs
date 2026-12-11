//! The UMS sign-in web view, and the bridge every Brightspace read goes
//! through (decision R-7).
//!
//! The OS web view (WKWebView on macOS, WebView2 on Windows) is placed inside
//! the ClassPing window, over the sheet's sign-in area. Once the student is
//! signed in it's hidden but kept, because it *is* the session: each API
//! read is a same-origin `fetch` run by the Brightspace page, and only the
//! JSON comes back over wry's IPC channel. ClassPing never reads the
//! cookies, so they can't end up in the planner, a log or cloud sync.
//!
//! Why not read the cookies and call the API directly, as iOS does? wry's
//! cookie read blocks while pumping the OS event loop, and doing that inside
//! a Slint (winit) callback makes winit panic, which aborts a release build.
//! Everything here is non-blocking on the UI thread: worker threads wait on
//! channels, and the web view's handlers only post events.
//!
//! The web view keeps its own data store, so a sign-in lasts until UMS ends
//! the session. "Forget my UMS sign-in" clears it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

use classping_sync::brightspace::{BrightspaceError, Transport, bridge_script};
use serde_json::Value;

type Reply = Result<Value, BrightspaceError>;

/// Requests waiting for the page's answer, by id. Shared by the worker
/// threads that wait and the IPC handler (UI thread) that answers.
static PENDING: LazyLock<Mutex<HashMap<u64, mpsc::Sender<Reply>>>> = LazyLock::new(Default::default);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// How long one read may take before it's treated as a lost connection.
const REPLY_TIMEOUT: Duration = Duration::from_secs(40);

fn pending() -> std::sync::MutexGuard<'static, HashMap<u64, mpsc::Sender<Reply>>> {
    PENDING.lock().unwrap_or_else(|p| p.into_inner())
}

/// Hands request `id` its answer, if anyone still waits for it.
fn answer(id: u64, reply: Reply) {
    if let Some(tx) = pending().remove(&id) {
        let _ = tx.send(reply);
    }
}

/// Fails every waiting request: the web view is gone.
fn fail_all() {
    for (_, tx) in pending().drain() {
        let _ = tx.send(Err(BrightspaceError::Network(
            "The sign-in window closed.".into(),
        )));
    }
}

/// The host of a URL, for messages and checks. Empty when it has none.
pub fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The transport the API client uses: each GET runs in the signed-in page.
/// Call it from a worker thread, never the UI thread (it waits for the UI
/// thread to run the script).
pub struct Bridge;

impl Transport for Bridge {
    fn get(&self, path: &str) -> Reply {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let script = bridge_script(id, path).ok_or(BrightspaceError::Unexpected)?;
        let (tx, rx) = mpsc::channel();
        pending().insert(id, tx);
        if slint::invoke_from_event_loop(move || imp::run(id, &script)).is_err() {
            pending().remove(&id);
            return Err(BrightspaceError::Network("ClassPing is closing.".into()));
        }
        match rx.recv_timeout(REPLY_TIMEOUT) {
            Ok(reply) => reply,
            Err(_) => {
                pending().remove(&id);
                Err(BrightspaceError::Network(
                    "Brightspace didn't answer in time.".into(),
                ))
            }
        }
    }
}

pub use imp::{close, forget, load_login, set_area, set_visible};

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod imp {
    use std::cell::RefCell;

    use classping_domain::brightspace::{HOST, LOGIN_URL, may_open_in_sign_in};
    use classping_sync::brightspace::{BrightspaceError, read_bridge_reply};
    use slint::ComponentHandle;

    use super::{answer, fail_all, host_of};
    use crate::{AppWindow, Brightspace};

    struct Web {
        view: wry::WebView,
        // Kept for the web view's lifetime (WebView2's data folder).
        _context: wry::WebContext,
    }

    // The web view isn't `Send`: it lives on the UI thread, here.
    thread_local! {
        static WEB: RefCell<Option<Web>> = const { RefCell::new(None) };
    }

    /// WebView2 needs a writable folder of its own (next to the .exe isn't,
    /// under Program Files). WKWebView keeps its store per app and ignores it.
    fn data_dir() -> Option<std::path::PathBuf> {
        directories::ProjectDirs::from("space", "classping", "ClassPing")
            .map(|d| d.data_local_dir().join("brightspace-web"))
    }

    fn build(w: &AppWindow, url: &str) -> Result<Web, String> {
        let handle = w.window().window_handle();
        let mut context = wry::WebContext::new(data_dir());
        let (on_blocked, on_loaded) = (w.as_weak(), w.as_weak());
        let view = wry::WebViewBuilder::new_with_web_context(&mut context)
            .with_url(url)
            .with_visible(false)
            .with_devtools(false)
            // Only HTTPS pages on the university's sign-in hosts. Anything
            // else is refused and named on screen.
            .with_navigation_handler(move |url| {
                let ok = may_open_in_sign_in(&url);
                if !ok {
                    let host = host_of(&url);
                    let _ = on_blocked.upgrade_in_event_loop(move |w| {
                        w.global::<Brightspace>().invoke_blocked(host.into())
                    });
                }
                ok
            })
            // A pop-up sign-in step opens here instead, if it's allowed at all.
            .with_new_window_req_handler(|url, _| {
                if may_open_in_sign_in(&url) {
                    let _ = slint::invoke_from_event_loop(move || navigate(&url));
                }
                wry::NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    let _ = on_loaded.upgrade_in_event_loop(move |w| {
                        w.global::<Brightspace>().invoke_page_loaded(url.into())
                    });
                }
            })
            // Answers to bridge requests. Only the Brightspace page may answer.
            .with_ipc_handler(|request: wry::http::Request<String>| {
                if request.uri().host() != Some(HOST) {
                    return;
                }
                if let Some((id, reply)) = read_bridge_reply(request.body()) {
                    answer(id, reply);
                }
            })
            .build_as_child(&handle)
            .map_err(|e| format!("The sign-in window couldn't open: {e}"))?;
        Ok(Web {
            view,
            _context: context,
        })
    }

    /// Opens (or reopens) the UMS sign-in, hidden until the sheet places it.
    pub fn load_login(w: &AppWindow) -> Result<(), String> {
        let loaded = WEB.with(|web| web.borrow().as_ref().map(|x| x.view.load_url(LOGIN_URL)));
        match loaded {
            Some(r) => r.map_err(|e| e.to_string()),
            None => {
                let web = build(w, LOGIN_URL)?;
                WEB.with(|x| *x.borrow_mut() = Some(web));
                Ok(())
            }
        }
    }

    pub fn is_open() -> bool {
        WEB.with(|x| x.borrow().is_some())
    }

    fn navigate(url: &str) {
        WEB.with(|x| {
            if let Some(web) = x.borrow().as_ref() {
                let _ = web.view.load_url(url);
            }
        });
    }

    /// Lays the web view over the sheet's sign-in area (logical pixels).
    pub fn set_area(x: f32, y: f32, width: f32, height: f32) {
        WEB.with(|web| {
            if let Some(web) = web.borrow().as_ref() {
                let _ = web.view.set_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(f64::from(x), f64::from(y)).into(),
                    size: wry::dpi::LogicalSize::new(f64::from(width.max(1.0)), f64::from(height.max(1.0)))
                        .into(),
                });
            }
        });
    }

    pub fn set_visible(visible: bool) {
        WEB.with(|web| {
            if let Some(web) = web.borrow().as_ref() {
                let _ = web.view.set_visible(visible);
                if visible {
                    let _ = web.view.focus();
                }
            }
        });
    }

    /// Runs request `id`'s script, if the page is still Brightspace's.
    pub(super) fn run(id: u64, script: &str) {
        let sent = WEB.with(|web| {
            let web = web.borrow();
            let Some(web) = web.as_ref() else {
                return Err(BrightspaceError::Network("The sign-in window closed.".into()));
            };
            // A page on another host (the SSO) can't make same-origin calls.
            if host_of(&web.view.url().unwrap_or_default()) != HOST {
                return Err(BrightspaceError::SessionExpired);
            }
            web.view
                .evaluate_script(script)
                .map_err(|e| BrightspaceError::Network(e.to_string()))
        });
        if let Err(e) = sent {
            answer(id, Err(e));
        }
    }

    /// Drops the web view. Its data store (the sign-in) stays on disk.
    pub fn close() {
        WEB.with(|x| x.borrow_mut().take());
        fail_all();
    }

    /// Clears the stored sign-in, then closes.
    pub fn forget(w: &AppWindow) -> Result<(), String> {
        if !is_open() {
            let web = build(w, "about:blank")?;
            WEB.with(|x| *x.borrow_mut() = Some(web));
        }
        let cleared = WEB.with(|x| x.borrow().as_ref().map(|web| web.view.clear_all_browsing_data()));
        close();
        cleared.unwrap_or(Ok(())).map_err(|e| e.to_string())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    use crate::AppWindow;

    const UNSUPPORTED: &str = "Brightspace sign-in needs ClassPing for macOS or Windows.";

    pub fn load_login(_: &AppWindow) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
    pub fn set_area(_: f32, _: f32, _: f32, _: f32) {}
    pub fn set_visible(_: bool) {}
    pub(super) fn run(id: u64, _: &str) {
        super::answer(id, Err(classping_sync::brightspace::BrightspaceError::Unexpected));
    }
    pub fn close() {
        super::fail_all();
    }
    pub fn forget(_: &AppWindow) -> Result<(), String> {
        Ok(())
    }
}

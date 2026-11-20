//! `classping-native://` links: how the OS hands them to ClassPing.
//!
//! Windows starts a new `ClassPing.exe "<link>"` (the installer registers the
//! scheme under the user's `Software\Classes`); `link_from_args` finds it and
//! the single-instance channel forwards it to the running copy. macOS sends
//! the running app (launching it first if needed) an Apple Event instead, so
//! `listen` installs a handler for it (the scheme is declared in Info.plist).

/// The scheme this app registers. The Tauri app keeps `classping://`.
pub const SCHEME: &str = "classping-native";

/// Longest link accepted: a sign-in ticket is a few hundred characters.
const MAX_LINK: usize = 4096;

/// A link this app should handle, or `None`. Scheme case is ignored, as URL
/// schemes are; control characters and oversized input are refused.
pub fn accept_link(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    let ok = scheme.eq_ignore_ascii_case(SCHEME)
        && !rest.is_empty()
        && raw.len() <= MAX_LINK
        && !raw.chars().any(char::is_control);
    ok.then(|| format!("{SCHEME}://{rest}"))
}

/// The link Windows passed on the command line, if any.
pub fn link_from_args(args: impl IntoIterator<Item = String>) -> Option<String> {
    args.into_iter().skip(1).find_map(|arg| accept_link(&arg))
}

/// Start receiving links from macOS. `on_link` runs on the main thread with
/// each accepted link. Elsewhere this does nothing: links arrive as arguments.
pub fn listen(on_link: impl Fn(String) + Send + Sync + 'static) {
    #[cfg(target_os = "macos")]
    mac::listen(Box::new(on_link));
    #[cfg(not(target_os = "macos"))]
    let _ = on_link;
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    //! The one place ClassPing speaks Objective-C directly. AppKit has no
    //! safe Rust wrapper for "handle Get URL Apple Events" without pulling in
    //! CoreServices, so this registers a tiny NSObject subclass with
    //! NSAppleEventManager using `msg_send!`. Every call is a documented
    //! Foundation method with the argument types its header declares.

    use std::sync::OnceLock;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AllocAnyThread, define_class, msg_send, sel};
    use objc2_foundation::NSString;

    type OnLink = Box<dyn Fn(String) + Send + Sync>;
    static ON_LINK: OnceLock<OnLink> = OnceLock::new();

    /// `kInternetEventClass` and `kAEGetURL` are both the four-char code 'GURL'.
    const GURL: u32 = u32::from_be_bytes(*b"GURL");
    /// `keyDirectObject`, the event parameter that holds the URL.
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and this class
        // has no instance variables and no Drop.
        #[unsafe(super(NSObject))]
        #[name = "ClassPingURLHandler"]
        struct UrlHandler;

        impl UrlHandler {
            // SAFETY: the selector and argument types match what
            // NSAppleEventManager calls: two NSAppleEventDescriptor objects.
            #[unsafe(method(handleGetURLEvent:withReplyEvent:))]
            fn handle(&self, event: &AnyObject, _reply: &AnyObject) {
                // SAFETY: `paramDescriptorForKeyword:` takes an AEKeyword
                // (UInt32) and returns a nullable NSAppleEventDescriptor.
                let param: Option<Retained<AnyObject>> =
                    unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
                // SAFETY: `stringValue` returns a nullable NSString.
                let text: Option<Retained<NSString>> =
                    param.and_then(|p| unsafe { msg_send![&*p, stringValue] });
                if let (Some(text), Some(on_link)) = (text, ON_LINK.get())
                    && let Some(link) = super::accept_link(&text.to_string())
                {
                    on_link(link);
                }
            }
        }
    );

    pub fn listen(on_link: OnLink) {
        if ON_LINK.set(on_link).is_err() {
            return; // Already listening.
        }
        // SAFETY: plain `[[UrlHandler alloc] init]` on an NSObject subclass.
        let handler: Retained<UrlHandler> = unsafe { msg_send![UrlHandler::alloc(), init] };
        // SAFETY: `+sharedAppleEventManager` returns the process's manager.
        let manager: Retained<AnyObject> =
            unsafe { msg_send![objc2::class!(NSAppleEventManager), sharedAppleEventManager] };
        // SAFETY: the handler implements the selector registered below, with
        // the signature the manager expects; event class and ID are UInt32.
        unsafe {
            let _: () = msg_send![
                &*manager,
                setEventHandler: &*handler,
                andSelector: sel!(handleGetURLEvent:withReplyEvent:),
                forEventClass: GURL,
                andEventID: GURL
            ];
        }
        // The manager doesn't retain its handler; it must live as long as the app.
        std::mem::forget(handler);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_apps_scheme_is_accepted() {
        let link = "classping-native://auth?ticket=abc&state=def";
        assert_eq!(accept_link(link).as_deref(), Some(link));
        assert_eq!(
            accept_link("CLASSPING-NATIVE://auth?x=1").as_deref(),
            Some("classping-native://auth?x=1")
        );
        for bad in [
            "classping://auth?ticket=a",
            "https://classping.space",
            "classping-native://",
            "classping-native://auth\n?x=1",
            "--hidden",
        ] {
            assert_eq!(accept_link(bad), None, "{bad}");
        }
        assert_eq!(
            accept_link(&format!("classping-native://{}", "a".repeat(MAX_LINK))),
            None
        );
    }

    #[test]
    fn the_link_is_found_among_the_arguments() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            link_from_args(args(&["ClassPing.exe", "classping-native://auth?t=1"])).as_deref(),
            Some("classping-native://auth?t=1")
        );
        assert_eq!(link_from_args(args(&["ClassPing.exe", "--hidden"])), None);
        // The program name is never taken for a link, whatever it looks like.
        assert_eq!(link_from_args(args(&["classping-native://x"])), None);
    }
}

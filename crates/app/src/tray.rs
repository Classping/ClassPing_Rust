//! The menu-bar (macOS) / notification-area (Windows) icon and its menu.
//!
//! Closing the window hides it; ClassPing keeps running here so reminders
//! still ring. The menu opens the window, toggles "Open at login" and quits.
//! Clicks arrive on the OS's thread, so each is posted to the UI as an
//! `external` action string, the same path a second launch uses.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What a tray click asks for, as the string the UI callback receives.
pub const SHOW: &str = "show";
pub const LOGIN: &str = "login";
pub const QUIT: &str = "quit";

/// The live icon and the one menu item whose state the app changes.
pub struct Tray {
    _icon: TrayIcon,
    login: CheckMenuItem,
}

impl Tray {
    pub fn set_login(&self, on: bool) {
        self.login.set_checked(on);
    }
}

/// RGB or RGBA pixels as RGBA, opaque where the image had no alpha.
pub fn to_rgba(pixels: &[u8], has_alpha: bool) -> Vec<u8> {
    if has_alpha {
        return pixels.to_vec();
    }
    pixels
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|[r, g, b]| [*r, *g, *b, 255])
        .collect()
}

fn icon() -> Result<Icon, String> {
    let bytes = include_bytes!("../../../packaging/tray.png");
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes[..]))
        .read_info()
        .map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("tray icon too large")?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let has_alpha = match info.color_type {
        png::ColorType::Rgba => true,
        png::ColorType::Rgb => false,
        other => return Err(format!("unsupported tray icon colour type {other:?}")),
    };
    let rgba = to_rgba(&buf[..info.buffer_size()], has_alpha);
    Icon::from_rgba(rgba, info.width, info.height).map_err(|e| e.to_string())
}

/// Build the icon and route its clicks to `post`. `None` (with a logged
/// reason) when the OS has no tray, so the caller keeps quit-on-close.
pub fn build(
    open_at_login: bool,
    post: impl Fn(&'static str) + Send + Sync + Clone + 'static,
) -> Option<Tray> {
    let result = (|| -> Result<Tray, String> {
        let show = MenuItem::new("Open ClassPing", true, None);
        let login = CheckMenuItem::new("Open at login", true, open_at_login, None);
        let quit = MenuItem::new("Quit ClassPing", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &PredefinedMenuItem::separator(),
            &login,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(|e| e.to_string())?;
        let ids = [
            (show.id().clone(), SHOW),
            (login.id().clone(), LOGIN),
            (quit.id().clone(), QUIT),
        ];
        let on_menu = post.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some((_, action)) = ids.iter().find(|(id, _)| *id == event.id) {
                on_menu(action);
            }
        }));
        // Windows opens a tray app's window on a left click and keeps the menu
        // for the right; macOS shows the menu on any click, as menu-bar apps do.
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && cfg!(target_os = "windows")
            {
                post(SHOW);
            }
        }));
        let icon = TrayIconBuilder::new()
            .with_icon(icon()?)
            .with_tooltip("ClassPing")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(!cfg!(target_os = "windows"))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Tray { _icon: icon, login })
    })();
    result.map_err(|e| eprintln!("no tray icon: {e}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_pixels_become_opaque_rgba() {
        assert_eq!(to_rgba(&[1, 2, 3, 4, 5, 6], false), [1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(to_rgba(&[1, 2, 3, 9], true), [1, 2, 3, 9]);
    }

    #[test]
    fn the_bundled_icon_decodes() {
        assert!(icon().is_ok());
    }
}

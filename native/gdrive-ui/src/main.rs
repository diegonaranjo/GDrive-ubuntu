//! GDrive native GTK4/libadwaita UI.
//!
//! Presents the six-page libadwaita desktop window and communicates with
//! `gdrive-daemon` over D-Bus (`com.gdrive.Daemon1`). The system tray lives
//! directly inside `gdrive-daemon`, so closing the window leaves sync and the
//! tray running at minimal footprint.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod account;
mod activity;
mod config;
mod dbus_client;
mod helpers;
mod i18n;
mod selective;
mod settings;
mod status;
mod sync_settings;
mod widgets;
mod window;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use adw::prelude::*;

use crate::config::{get_bool, get_string, load_config};
use crate::helpers::ensure_daemon;
use crate::i18n::{from_code, Lang};
use crate::window::DriveWindow;

/// Application ID for the GTK4 window (`com.gdrive.ClientUI`).
const APP_ID: &str = "com.gdrive.ClientUI";
/// Built-in CSS fallback so styling works regardless of working directory.
const EMBEDDED_CSS: &str = include_str!("../../../theme/theme.css");

/// Application entry-point.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--background") {
        // Autostart mode: ensure the daemon (and its integrated tray) is up
        // and stay hidden without opening a GTK window when start_hidden=true.
        ensure_daemon();
        let cfg = load_config();
        if get_bool(&cfg, "start_hidden") {
            return ExitCode::SUCCESS;
        }
    }

    let start_on_settings = args.iter().any(|a| a == "--settings");

    let app = adw::Application::builder().application_id(APP_ID).build();
    let win_slot: Rc<RefCell<Option<Rc<RefCell<DriveWindow>>>>> = Rc::new(RefCell::new(None));

    app.connect_startup({
        let win_slot = win_slot.clone();
        move |application| {
            gtk4::Window::set_default_icon_name("google-drive");
            load_theme();
            ensure_daemon();
            register_actions(application, &win_slot);
        }
    });

    app.connect_activate({
        let start_on_settings = RefCell::new(start_on_settings);
        move |application| {
            let win = ensure_window(application, &win_slot);
            if start_on_settings.replace(false) {
                win.borrow().switch_page("settings");
            }
            win.borrow().present();
        }
    });

    // Pass only the binary name to GTK so custom flags (--settings/--background)
    // do not cause GTK/GApplication option-parsing errors.
    let app_args: Vec<String> = args.into_iter().take(1).collect();
    app.run_with_args(&app_args);
    ExitCode::SUCCESS
}

fn ensure_window(
    app: &adw::Application,
    slot: &Rc<RefCell<Option<Rc<RefCell<DriveWindow>>>>>,
) -> Rc<RefCell<DriveWindow>> {
    if let Some(existing) = slot.borrow().as_ref() {
        return existing.clone();
    }
    let client = dbus_client::DaemonClient::connect().expect("session bus unavailable");
    let win = DriveWindow::new(app, client, configured_lang());
    *slot.borrow_mut() = Some(win.clone());
    win
}

fn register_actions(app: &adw::Application, slot: &Rc<RefCell<Option<Rc<RefCell<DriveWindow>>>>>) {
    add_action(app, "quit", &["<Control>q"], {
        let slot = slot.clone();
        let app = app.clone();
        move || {
            if let Some(w) = slot.borrow().as_ref() {
                w.borrow().close();
            }
            app.quit();
        }
    });

    add_action(app, "sync-now", &["<Control>s"], {
        let slot = slot.clone();
        move || {
            if let Some(w) = slot.borrow().as_ref() {
                w.borrow().sync_now();
            }
        }
    });

    add_action(app, "toggle-pause", &["<Control>r"], {
        let slot = slot.clone();
        move || {
            if let Some(w) = slot.borrow().as_ref() {
                w.borrow().toggle_pause();
            }
        }
    });

    add_action(app, "go-settings", &["<Control>comma"], {
        let slot = slot.clone();
        let app = app.clone();
        move || {
            let win = ensure_window(&app, &slot);
            win.borrow().switch_page("settings");
            win.borrow().present();
        }
    });

    add_action(app, "refresh-account", &["F5"], {
        let slot = slot.clone();
        move || {
            if let Some(w) = slot.borrow().as_ref() {
                w.borrow().refresh_account();
            }
        }
    });
}

fn add_action<F>(app: &adw::Application, name: &str, accels: &[&str], handler: F)
where
    F: Fn() + 'static,
{
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| handler());
    app.add_action(&action);
    if !accels.is_empty() {
        app.set_accels_for_action(&format!("app.{name}"), accels);
    }
}

fn configured_lang() -> Lang {
    let cfg = load_config();
    from_code(&get_string(&cfg, "language"))
}

fn load_theme() {
    use gtk4::gdk;

    let css = gtk4::CssProvider::new();
    let mut loaded = false;
    let exe = std::env::current_exe().ok();
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);

    for cand in theme_candidates(exe.as_deref(), appdir.as_deref()) {
        if cand.is_file() {
            css.load_from_path(&cand);
            loaded = true;
            break;
        }
    }
    if !loaded {
        css.load_from_data(EMBEDDED_CSS);
    }

    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let icon_theme = gtk4::IconTheme::for_display(&display);
        for dir in icon_search_dirs() {
            if dir.is_dir() {
                icon_theme.add_search_path(&dir);
            }
        }
    }
}

fn theme_candidates(
    exe: Option<&std::path::Path>,
    appdir: Option<&std::path::Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(appdir) = appdir.filter(|p| !p.as_os_str().is_empty()) {
        candidates.push(appdir.join("usr/share/gdrive/theme/theme.css"));
    }
    if let Some(exe) = exe {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("theme/theme.css"));
            candidates.push(dir.join("../share/gdrive/theme/theme.css"));
            candidates.push(dir.join("../../../theme/theme.css"));
        }
    }
    candidates.push(PathBuf::from("theme/theme.css"));
    candidates.push(PathBuf::from("/usr/share/gdrive/theme/theme.css"));
    candidates
}

fn icon_search_dirs() -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    icon_search_dirs_for(
        exe.as_deref(),
        appdir.as_deref(),
        xdg_data_home.as_deref(),
        home.as_deref(),
    )
}

fn icon_search_dirs_for(
    exe: Option<&std::path::Path>,
    appdir: Option<&std::path::Path>,
    xdg_data_home: Option<&std::path::Path>,
    home: Option<&std::path::Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(appdir) = appdir.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(appdir.join("usr/share/gdrive/icons"));
    }
    if let Some(exe) = exe {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.join("icons"));
            dirs.push(dir.join("../share/gdrive/icons"));
            dirs.push(dir.join("../../../icons"));
        }
    }
    dirs.push(PathBuf::from("icons"));
    if let Some(p) = xdg_data_home.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(p.join("gdrive/icons"));
    }
    if let Some(p) = home.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(p.join(".local/share/gdrive/icons"));
    }
    dirs.push(PathBuf::from("/usr/share/gdrive/icons"));
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_candidates_cover_appdir_layout() {
        let cands = theme_candidates(
            Some(std::path::Path::new("/app/usr/bin/gdrive-ui")),
            Some(std::path::Path::new("/app")),
        );
        assert_eq!(
            cands[0],
            PathBuf::from("/app/usr/share/gdrive/theme/theme.css")
        );
        assert!(cands.contains(&PathBuf::from(
            "/app/usr/bin/../share/gdrive/theme/theme.css"
        )));
    }

    #[test]
    fn icon_search_dirs_cover_appdir_layout() {
        let dirs = icon_search_dirs_for(
            Some(std::path::Path::new("/app/usr/bin/gdrive-ui")),
            Some(std::path::Path::new("/app")),
            None,
            None,
        );
        assert_eq!(dirs[0], PathBuf::from("/app/usr/share/gdrive/icons"));
        assert!(dirs.contains(&PathBuf::from("/app/usr/bin/../share/gdrive/icons")));
    }
}

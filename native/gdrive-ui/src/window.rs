//! Main window shell: sidebar navigation, six live pages, toasts, and
//! first-run sign-in prompt.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{Box as GtkBox, Image, Label, Orientation, Separator};
use gtk4 as gtk;

use crate::account::AccountPage;
use crate::activity::ActivityPage;
use crate::config::{get_bool, get_u64, load_config, save_config, set_u64};
use crate::dbus_client::DaemonClient;
use crate::helpers::{rclone_is_authorized, rclone_sign_in};
use crate::i18n::{t, Lang};
use crate::selective::SelectiveSyncPage;
use crate::settings::{RebuildFn, SettingsPage};
use crate::status::StatusPage;
use crate::sync_settings::{SyncSettingsPage, ToastFn};
use crate::widgets::{show_confirm_dialog, SidebarButton};

/// Sidebar item: (tag, i18n label key, icon name).
const NAV_ITEMS: [(&str, &str, &str); 6] = [
    ("status", "sidebar.status", "info-symbolic"),
    ("account", "sidebar.account", "user-symbolic"),
    ("sync", "sidebar.sync", "refresh-symbolic"),
    ("selective", "sidebar.selective", "folder-symbolic"),
    ("settings", "sidebar.settings", "settings-symbolic"),
    ("activity", "sidebar.activity", "clock-pause-symbolic"),
];

/// Main application window.
pub struct DriveWindow {
    window: adw::ApplicationWindow,
    toolbar: adw::ToolbarView,
    toast_overlay: adw::ToastOverlay,
    content_box: RefCell<GtkBox>,
    buttons: RefCell<HashMap<&'static str, SidebarButton>>,
    pages: RefCell<HashMap<&'static str, gtk::Widget>>,
    current: RefCell<Option<&'static str>>,
    status_page: RefCell<StatusPage>,
    account_page: RefCell<AccountPage>,
    activity_page: RefCell<ActivityPage>,
    client: DaemonClient,
}

impl DriveWindow {
    /// Builds the window shell, populates all six pages, and wires signals.
    pub fn new(app: &adw::Application, client: DaemonClient, lang: Lang) -> Rc<RefCell<Self>> {
        let cfg = load_config();
        let width = get_u64(&cfg, "window_width").max(800) as i32;
        let height = get_u64(&cfg, "window_height").max(520) as i32;

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Google Drive")
            .default_width(width)
            .default_height(height)
            .resizable(true)
            .build();

        let toast_overlay = adw::ToastOverlay::new();
        window.set_content(Some(&toast_overlay));

        let toolbar = adw::ToolbarView::new();
        toast_overlay.set_child(Some(&toolbar));

        let header = adw::HeaderBar::new();
        toolbar.add_top_bar(&header);

        let dummy_box = GtkBox::new(Orientation::Vertical, 0);
        let dummy_status = StatusPage::new(client.clone(), lang);
        let dummy_account = AccountPage::new(lang);
        let dummy_activity = ActivityPage::new(lang);

        let me = Rc::new(RefCell::new(DriveWindow {
            window: window.clone(),
            toolbar,
            toast_overlay,
            content_box: RefCell::new(dummy_box),
            buttons: RefCell::new(HashMap::new()),
            pages: RefCell::new(HashMap::new()),
            current: RefCell::new(None),
            status_page: RefCell::new(dummy_status),
            account_page: RefCell::new(dummy_account),
            activity_page: RefCell::new(dummy_activity),
            client: client.clone(),
        }));

        Self::build_content(&me, lang, "status");

        // Status dot and sync completion feedback.
        {
            let me_weak = Rc::downgrade(&me);
            client.on_status_changed(move |status, _| {
                if let Some(me) = me_weak.upgrade() {
                    if let Some(btn) = me.borrow().buttons.borrow().get("status") {
                        btn.set_badge_status(&status);
                    }
                }
            });
        }
        {
            let me_weak = Rc::downgrade(&me);
            let app_clone = app.clone();
            client.on_sync_finished(move |ok, msg| {
                if let Some(me) = me_weak.upgrade() {
                    let me_ref = me.borrow();
                    me_ref.activity_page.borrow().reload();
                    let cfg = load_config();
                    let cur_lang =
                        crate::i18n::from_code(&crate::config::get_string(&cfg, "language"));
                    let title = if ok {
                        t(cur_lang, "sync.finished_ok")
                    } else {
                        t(cur_lang, "sync.finished_error")
                    };
                    if get_bool(&cfg, "notifications_enabled") {
                        let notif = gio::Notification::new(title);
                        notif.set_body(Some(&msg));
                        app_clone.send_notification(None, &notif);
                    }
                    me_ref.toast(title);
                }
            });
        }

        // Persist window size when closing.
        window.connect_close_request(move |win| {
            let mut cfg = load_config();
            let (w, h) = win.default_size();
            if w > 0 && h > 0 {
                set_u64(&mut cfg, "window_width", w as u64);
                set_u64(&mut cfg, "window_height", h as u64);
                save_config(&cfg);
            }
            glib::Propagation::Proceed
        });

        // Async first-run Google Drive auth check.
        check_auth_async(&me, lang);

        me
    }

    fn build_content(me: &Rc<RefCell<Self>>, lang: Lang, initial_tag: &'static str) {
        let client = me.borrow().client.clone();
        let main_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .build();

        // ── Sidebar ─────────────────────────────────────────────────────────
        let sidebar = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .width_request(170)
            .hexpand(false)
            .css_classes(["sidebar"])
            .build();
        main_box.append(&sidebar);

        let logo_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .margin_top(10)
            .margin_bottom(16)
            .margin_start(10)
            .margin_end(10)
            .build();
        sidebar.append(&logo_row);

        let logo = Image::from_icon_name("google-drive");
        logo.set_pixel_size(32);
        logo_row.append(&logo);

        let title = Label::builder().xalign(0.0).build();
        title.set_markup("<span size=\"large\" weight=\"bold\">Google Drive</span>");
        logo_row.append(&title);

        let sep = Separator::builder().margin_start(8).margin_end(8).build();
        sidebar.append(&sep);

        // ── Pages ───────────────────────────────────────────────────────────
        let toast_fn: ToastFn = {
            let me_weak = Rc::downgrade(me);
            Rc::new(move |msg: &str| {
                if let Some(m) = me_weak.upgrade() {
                    m.borrow().toast(msg);
                }
            })
        };
        let rebuild_fn: RebuildFn = {
            let me_weak = Rc::downgrade(me);
            Rc::new(move |new_lang: Lang, target_tag: &'static str| {
                if let Some(m) = me_weak.upgrade() {
                    Self::build_content(&m, new_lang, target_tag);
                }
            })
        };

        let status_pg = StatusPage::new(client.clone(), lang);
        let account_pg = AccountPage::new(lang);
        let sync_pg = SyncSettingsPage::new(client.clone(), lang, toast_fn.clone());
        let selective_pg = SelectiveSyncPage::new(client.clone(), lang);
        let settings_pg = SettingsPage::new(client.clone(), lang, toast_fn, rebuild_fn);
        let activity_pg = ActivityPage::new(lang);

        let mut buttons = HashMap::new();
        let mut pages: HashMap<&'static str, gtk::Widget> = HashMap::new();

        for (tag, label_key, icon) in NAV_ITEMS {
            let label = t(lang, label_key);
            let btn = SidebarButton::new(label, icon);
            sidebar.append(&btn.button);
            buttons.insert(tag, btn);

            let page: gtk::Widget = match tag {
                "status" => status_pg.widget().clone().upcast(),
                "account" => account_pg.widget().clone().upcast(),
                "sync" => sync_pg.widget().clone().upcast(),
                "selective" => selective_pg.widget().clone().upcast(),
                "settings" => settings_pg.widget().clone().upcast(),
                "activity" => activity_pg.widget().clone().upcast(),
                _ => status_pg.widget().clone().upcast(),
            };
            pages.insert(tag, page);
        }

        if let Ok(st) = client.get_status() {
            if let Some(btn) = buttons.get("status") {
                btn.set_badge_status(&st.state);
            }
        }

        let vsep = Separator::builder()
            .orientation(Orientation::Vertical)
            .build();
        main_box.append(&vsep);

        let content_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .build();
        main_box.append(&content_box);

        {
            let b = me.borrow();
            *b.content_box.borrow_mut() = content_box;
            *b.buttons.borrow_mut() = buttons;
            *b.pages.borrow_mut() = pages;
            *b.current.borrow_mut() = None;
            *b.status_page.borrow_mut() = status_pg;
            *b.account_page.borrow_mut() = account_pg;
            *b.activity_page.borrow_mut() = activity_pg;
            b.toolbar.set_content(Some(&main_box));
        }

        for (tag, btn) in me.borrow().buttons.borrow().iter() {
            let tag = *tag;
            let me_weak = Rc::downgrade(me);
            btn.button.connect_clicked(move |_| {
                if let Some(m) = me_weak.upgrade() {
                    m.borrow().switch_page(tag);
                }
            });
        }

        me.borrow().switch_page(initial_tag);
    }

    /// Presents the window to the user.
    pub fn present(&self) {
        self.window.present();
    }

    /// Closes the window (exiting the UI process cleanly while `gdrive-daemon`
    /// keeps running the tray in the background).
    pub fn close(&self) {
        self.window.close();
    }

    /// Switches the visible page by tag.
    pub fn switch_page(&self, tag: &'static str) {
        if *self.current.borrow() == Some(tag) {
            return;
        }
        if let Some(cur) = *self.current.borrow() {
            if let Some(btn) = self.buttons.borrow().get(cur) {
                btn.set_active(false);
            }
        }
        *self.current.borrow_mut() = Some(tag);
        if let Some(btn) = self.buttons.borrow().get(tag) {
            btn.set_active(true);
        }

        let content_box = self.content_box.borrow();
        while let Some(child) = content_box.first_child() {
            content_box.remove(&child);
        }
        if let Some(page) = self.pages.borrow().get(tag) {
            content_box.append(page);
        }
        if tag == "activity" {
            self.activity_page.borrow().reload();
        }
    }

    /// Shows a toast notification.
    pub fn toast(&self, msg: &str) {
        let t = adw::Toast::builder().title(msg).timeout(2).build();
        self.toast_overlay.add_toast(t);
    }

    /// Triggers manual sync from keyboard shortcut.
    pub fn sync_now(&self) {
        self.status_page.borrow().do_sync();
    }

    /// Toggles pause/resume from keyboard shortcut.
    pub fn toggle_pause(&self) {
        self.status_page.borrow().do_toggle_pause();
    }

    /// Refreshes account storage/email from `F5` shortcut.
    pub fn refresh_account(&self) {
        self.account_page.borrow().refresh();
    }
}

fn check_auth_async(me: &Rc<RefCell<DriveWindow>>, lang: Lang) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ok = rclone_is_authorized();
        let _ = tx.send(ok);
    });
    let me_weak = Rc::downgrade(me);
    glib::idle_add_local(move || match rx.try_recv() {
        Ok(true) => glib::ControlFlow::Break,
        Ok(false) => {
            if let Some(m) = me_weak.upgrade() {
                let win = m.borrow().window.clone().upcast::<gtk::Window>();
                let m_toast = Rc::downgrade(&m);
                show_confirm_dialog(
                    Some(&win),
                    lang,
                    t(lang, "signin.title"),
                    t(lang, "signin.body"),
                    Some(t(lang, "signin.confirm")),
                    false,
                    move || {
                        if let Some(m) = m_toast.upgrade() {
                            m.borrow().toast(t(lang, "signin.opening_browser"));
                        }
                        let (tx2, rx2) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let ok = rclone_sign_in();
                            let _ = tx2.send(ok);
                        });
                        let m_done = m_toast.clone();
                        glib::idle_add_local(move || match rx2.try_recv() {
                            Ok(ok) => {
                                if let Some(m) = m_done.upgrade() {
                                    let msg = if ok {
                                        t(lang, "signin.success")
                                    } else {
                                        t(lang, "signin.failed")
                                    };
                                    m.borrow().toast(msg);
                                    if ok {
                                        m.borrow().refresh_account();
                                    }
                                }
                                glib::ControlFlow::Break
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                glib::ControlFlow::Continue
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                glib::ControlFlow::Break
                            }
                        });
                    },
                );
            }
            glib::ControlFlow::Break
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
    });
}

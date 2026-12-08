//! General settings page — general options, language, network, cache,
//! security, logs, and about/reset actions.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use serde_json::Value;

use crate::config::{
    config_dir, config_file, defaults, get_bool, get_string, get_u64, load_config, save_config,
    set_bool, set_string, set_u64,
};
use crate::dbus_client::DaemonClient;
use crate::helpers::{export_logs_zip, open_url, rclone_cleancache, toggle_autostart};
use crate::i18n::{from_code, t, Lang};
use crate::sync_settings::ToastFn;
use crate::widgets::show_confirm_dialog;

/// Callback invoked when language or config reset requires rebuilding the UI.
pub type RebuildFn = Rc<dyn Fn(Lang, &'static str)>;

/// The Settings page widget.
pub struct SettingsPage {
    root: gtk::Box,
}

impl SettingsPage {
    /// Builds the Settings page.
    pub fn new(client: DaemonClient, lang: Lang, on_toast: ToastFn, on_rebuild: RebuildFn) -> Self {
        let config = Rc::new(RefCell::new(load_config()));

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .vexpand(true)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .build();
        root.append(&scroll);
        let clamp = adw::Clamp::builder()
            .hexpand(true)
            .margin_top(20)
            .margin_bottom(20)
            .margin_start(24)
            .margin_end(24)
            .build();
        scroll.set_child(Some(&clamp));
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(20)
            .build();
        clamp.set_child(Some(&col));

        let title = gtk::Label::builder().xalign(0.0).build();
        title.set_markup(&format!(
            "<span size=\"xx-large\" weight=\"bold\">{}</span>",
            t(lang, "settings.title")
        ));
        col.append(&title);

        // ── General ─────────────────────────────────────────────────────────
        let g1 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.general"))
            .build();
        col.append(&g1);

        let sw_notif = adw::SwitchRow::builder()
            .title(t(lang, "settings.notifications"))
            .active(get_bool(&config.borrow(), "notifications_enabled"))
            .build();
        g1.add(&sw_notif);
        wire_bool_switch(
            &sw_notif,
            &config,
            &client,
            &on_toast,
            "notifications_enabled",
            true,
            lang,
        );

        let sw_startup = adw::SwitchRow::builder()
            .title(t(lang, "settings.startup"))
            .active(get_bool(&config.borrow(), "launch_on_startup"))
            .build();
        g1.add(&sw_startup);
        {
            let cfg = config.clone();
            let toast = on_toast.clone();
            sw_startup.connect_active_notify(move |row| {
                let active = row.is_active();
                set_bool(&mut cfg.borrow_mut(), "launch_on_startup", active);
                save_config(&cfg.borrow());
                toggle_autostart(active);
                toast(t(lang, "settings.config_saved"));
            });
        }

        let sw_hidden = adw::SwitchRow::builder()
            .title(t(lang, "settings.start_hidden"))
            .active(get_bool(&config.borrow(), "start_hidden"))
            .build();
        g1.add(&sw_hidden);
        wire_bool_switch(
            &sw_hidden,
            &config,
            &client,
            &on_toast,
            "start_hidden",
            false,
            lang,
        );

        let sw_nautilus = adw::SwitchRow::builder()
            .title(t(lang, "settings.nautilus"))
            .active(get_bool(&config.borrow(), "show_in_file_manager"))
            .build();
        g1.add(&sw_nautilus);
        wire_bool_switch(
            &sw_nautilus,
            &config,
            &client,
            &on_toast,
            "show_in_file_manager",
            false,
            lang,
        );

        // ── Language ────────────────────────────────────────────────────────
        let g_lang = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.language"))
            .build();
        col.append(&g_lang);

        let lang_codes = ["es", "en"];
        let lang_model = gtk::StringList::new(&["Español", "English"]);
        let lang_row = adw::ComboRow::builder()
            .title(t(lang, "settings.language"))
            .subtitle(t(lang, "settings.language_subtitle"))
            .model(&lang_model)
            .build();
        let current_lang = get_string(&config.borrow(), "language");
        lang_row.set_selected(
            lang_codes
                .iter()
                .position(|c| *c == current_lang)
                .unwrap_or(0) as u32,
        );
        g_lang.add(&lang_row);
        {
            let cfg = config.clone();
            let cli = client.clone();
            let rebuild = on_rebuild.clone();
            lang_row.connect_selected_notify(move |row| {
                let idx = row.selected() as usize;
                let new_code = lang_codes.get(idx).copied().unwrap_or("es");
                let old_code = get_string(&cfg.borrow(), "language");
                if new_code != old_code {
                    set_string(&mut cfg.borrow_mut(), "language", new_code);
                    save_config(&cfg.borrow());
                    push_kv(&cli, "language", new_code);
                    rebuild(from_code(new_code), "settings");
                }
            });
        }

        // ── Network ─────────────────────────────────────────────────────────
        let g2 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.network"))
            .build();
        col.append(&g2);

        let sw_proxy = adw::SwitchRow::builder()
            .title(t(lang, "settings.use_proxy"))
            .active(get_bool(&config.borrow(), "proxy_enabled"))
            .build();
        g2.add(&sw_proxy);
        wire_bool_switch(
            &sw_proxy,
            &config,
            &client,
            &on_toast,
            "proxy_enabled",
            true,
            lang,
        );

        let proxy_row = adw::ActionRow::builder()
            .title(t(lang, "settings.proxy_url"))
            .build();
        let proxy_entry = gtk::Entry::builder()
            .text(get_string(&config.borrow(), "proxy_url"))
            .placeholder_text("socks5://127.0.0.1:1080")
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        proxy_row.add_suffix(&proxy_entry);
        g2.add(&proxy_row);
        {
            let cfg = config.clone();
            let cli = client.clone();
            proxy_entry.connect_changed(move |e| {
                let txt = e.text().to_string();
                set_string(&mut cfg.borrow_mut(), "proxy_url", &txt);
                save_config(&cfg.borrow());
                push_kv(&cli, "proxy_url", &txt);
            });
        }

        // ── Cache ───────────────────────────────────────────────────────────
        let g3 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.cache"))
            .build();
        col.append(&g3);

        let clear_cache = gtk::Button::builder()
            .label(t(lang, "settings.clear_cache"))
            .css_classes(["flat", "pill"])
            .halign(gtk::Align::Start)
            .build();
        g3.add(&clear_cache);
        {
            let toast = on_toast.clone();
            clear_cache.connect_clicked(move |_| {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let ok = rclone_cleancache();
                    let _ = tx.send(ok);
                });
                let toast = toast.clone();
                glib::idle_add_local(move || match rx.try_recv() {
                    Ok(_) => {
                        toast(t(lang, "settings.cache_cleared"));
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                });
            });
        }

        // ── Security ────────────────────────────────────────────────────────
        let g4 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.security"))
            .build();
        col.append(&g4);

        let sw_enc = adw::SwitchRow::builder()
            .title(t(lang, "settings.encryption"))
            .active(get_bool(&config.borrow(), "encryption_enabled"))
            .build();
        g4.add(&sw_enc);
        wire_bool_switch(
            &sw_enc,
            &config,
            &client,
            &on_toast,
            "encryption_enabled",
            false,
            lang,
        );

        // ── Logs ────────────────────────────────────────────────────────────
        let g5 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.logs"))
            .build();
        col.append(&g5);

        let sw_log = adw::SwitchRow::builder()
            .title(t(lang, "settings.enable_logs"))
            .subtitle(t(lang, "settings.enable_logs_subtitle"))
            .active(get_bool(&config.borrow(), "logging_enabled"))
            .build();
        g5.add(&sw_log);
        wire_bool_switch(
            &sw_log,
            &config,
            &client,
            &on_toast,
            "logging_enabled",
            true,
            lang,
        );

        let levels = ["error", "info", "debug", "trace"];
        let level_model = gtk::StringList::new(&[
            t(lang, "settings.log_level_error"),
            t(lang, "settings.log_level_info"),
            t(lang, "settings.log_level_debug"),
            t(lang, "settings.log_level_trace"),
        ]);
        let log_lvl = adw::ComboRow::builder()
            .title(t(lang, "settings.log_level"))
            .subtitle(t(lang, "settings.log_level_subtitle"))
            .model(&level_model)
            .build();
        let cur_lvl = get_string(&config.borrow(), "log_level");
        log_lvl.set_selected(levels.iter().position(|l| *l == cur_lvl).unwrap_or(1) as u32);
        g5.add(&log_lvl);
        {
            let cfg = config.clone();
            let cli = client.clone();
            let toast = on_toast.clone();
            log_lvl.connect_selected_notify(move |row| {
                let val = levels
                    .get(row.selected() as usize)
                    .copied()
                    .unwrap_or("info");
                set_string(&mut cfg.borrow_mut(), "log_level", val);
                save_config(&cfg.borrow());
                push_kv(&cli, "log_level", val);
                toast(t(lang, "settings.config_saved"));
            });
        }

        let sw_rot = adw::SwitchRow::builder()
            .title(t(lang, "settings.log_rotate"))
            .subtitle(t(lang, "settings.log_rotate_subtitle"))
            .active(get_bool(&config.borrow(), "log_rotate"))
            .build();
        g5.add(&sw_rot);
        wire_bool_switch(
            &sw_rot,
            &config,
            &client,
            &on_toast,
            "log_rotate",
            true,
            lang,
        );

        let sz_row = adw::ActionRow::builder()
            .title(t(lang, "settings.log_max_size"))
            .build();
        let sz_spin = gtk::SpinButton::with_range(1.0, 100.0, 1.0);
        sz_spin.set_value(get_u64(&config.borrow(), "log_max_size_mb").max(1) as f64);
        sz_row.add_suffix(&sz_spin);
        g5.add(&sz_row);
        wire_spin(
            &sz_spin,
            &config,
            &client,
            &on_toast,
            "log_max_size_mb",
            lang,
        );

        let cnt_row = adw::ActionRow::builder()
            .title(t(lang, "settings.log_max_files"))
            .build();
        let cnt_spin = gtk::SpinButton::with_range(1.0, 50.0, 1.0);
        cnt_spin.set_value(get_u64(&config.borrow(), "log_max_files").max(1) as f64);
        cnt_row.add_suffix(&cnt_spin);
        g5.add(&cnt_row);
        wire_spin(
            &cnt_spin,
            &config,
            &client,
            &on_toast,
            "log_max_files",
            lang,
        );

        // ── Log files ───────────────────────────────────────────────────────
        let g6 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.log_files"))
            .build();
        col.append(&g6);

        let logs_dir = config_dir();
        for (name, label_key) in [
            ("activity.log", "settings.log_activity"),
            ("rclone.log", "settings.log_rclone"),
            ("debug.log", "settings.log_debug"),
        ] {
            let path = logs_dir.join(name);
            let path_str = path.to_string_lossy().to_string();
            let row = adw::ActionRow::builder()
                .title(t(lang, label_key))
                .subtitle(&path_str)
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("file-text-symbolic"));
            let btn = gtk::Button::builder()
                .label(t(lang, "settings.open"))
                .css_classes(["flat"])
                .build();
            btn.connect_clicked(move |_| open_url(&path_str));
            row.add_suffix(&btn);
            g6.add(&row);
        }

        let dir_str = logs_dir.to_string_lossy().to_string();
        let folder_row = adw::ActionRow::builder()
            .title(t(lang, "settings.log_folder"))
            .subtitle(&dir_str)
            .build();
        folder_row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
        let fbtn = gtk::Button::builder()
            .label(t(lang, "settings.open_folder"))
            .css_classes(["flat"])
            .build();
        fbtn.connect_clicked(move |_| open_url(&dir_str));
        folder_row.add_suffix(&fbtn);
        g6.add(&folder_row);

        // ── Log actions ─────────────────────────────────────────────────────
        let g7 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.log_actions"))
            .build();
        col.append(&g7);

        let exp = gtk::Button::builder()
            .label(t(lang, "settings.export_logs"))
            .css_classes(["flat", "pill"])
            .halign(gtk::Align::Start)
            .build();
        g7.add(&exp);
        {
            let parent_widget = root.clone();
            let toast = on_toast.clone();
            exp.connect_clicked(move |_| {
                let dialog = gtk::FileDialog::builder()
                    .title(t(lang, "settings.export_logs_title"))
                    .initial_name("gdrive-logs.zip")
                    .build();
                let win = parent_widget.root().and_downcast::<gtk::Window>();
                let toast = toast.clone();
                dialog.save(win.as_ref(), gio::Cancellable::NONE, move |res| {
                    let Ok(gfile) = res else {
                        return;
                    };
                    if let Some(path) = gfile.path() {
                        if export_logs_zip(&path, &config_dir()).is_ok() {
                            toast(t(lang, "settings.logs_exported"));
                        }
                    }
                });
            });
        }

        let clr = gtk::Button::builder()
            .label(t(lang, "settings.delete_all_logs"))
            .css_classes(["destructive-action", "pill"])
            .halign(gtk::Align::Start)
            .build();
        g7.add(&clr);
        {
            let parent_widget = root.clone();
            let toast = on_toast.clone();
            clr.connect_clicked(move |_| {
                let win = parent_widget.root().and_downcast::<gtk::Window>();
                let toast = toast.clone();
                show_confirm_dialog(
                    win.as_ref(),
                    lang,
                    t(lang, "settings.confirm_delete_logs"),
                    t(lang, "settings.confirm_delete_logs_body"),
                    Some(t(lang, "settings.confirm_delete")),
                    true,
                    move || {
                        let dir = config_dir();
                        for name in ["activity.log", "rclone.log", "debug.log"] {
                            let _ = std::fs::remove_file(dir.join(name));
                        }
                        toast(t(lang, "settings.logs_deleted"));
                    },
                );
            });
        }

        // ── About ───────────────────────────────────────────────────────────
        let g8 = adw::PreferencesGroup::builder()
            .title(t(lang, "settings.about"))
            .build();
        col.append(&g8);

        g8.add(
            &adw::ActionRow::builder()
                .title(t(lang, "settings.version"))
                .subtitle(env!("CARGO_PKG_VERSION"))
                .build(),
        );

        let help_row = adw::ActionRow::builder()
            .title(t(lang, "settings.docs"))
            .build();
        help_row.add_prefix(&gtk::Image::from_icon_name("help-circle-symbolic"));
        let hb = gtk::Button::builder()
            .label(t(lang, "settings.open"))
            .css_classes(["flat"])
            .build();
        hb.connect_clicked(|_| open_url("https://github.com/diegonaranjo/GDrive-ubuntu"));
        help_row.add_suffix(&hb);
        g8.add(&help_row);

        let rst = gtk::Button::builder()
            .label(t(lang, "settings.reset_config"))
            .css_classes(["destructive-action", "pill"])
            .halign(gtk::Align::Start)
            .build();
        g8.add(&rst);
        {
            let parent_widget = root.clone();
            let cfg = config;
            let cli = client;
            let toast = on_toast;
            let rebuild = on_rebuild;
            rst.connect_clicked(move |_| {
                let win = parent_widget.root().and_downcast::<gtk::Window>();
                let cfg = cfg.clone();
                let cli = cli.clone();
                let toast = toast.clone();
                let rebuild = rebuild.clone();
                show_confirm_dialog(
                    win.as_ref(),
                    lang,
                    t(lang, "settings.confirm_reset"),
                    t(lang, "settings.confirm_reset_body"),
                    Some(t(lang, "settings.confirm_reset_btn")),
                    true,
                    move || {
                        let _ = std::fs::remove_file(config_file());
                        let fresh = defaults();
                        *cfg.borrow_mut() = fresh.clone();
                        save_config(&fresh);
                        let new_lang = from_code(&get_string(&fresh, "language"));
                        push_kv(&cli, "language", &get_string(&fresh, "language"));
                        push_kv(&cli, "sync_pairs", "[]");
                        rebuild(new_lang, "settings");
                        toast(t(new_lang, "settings.config_reset"));
                    },
                );
            });
        }

        SettingsPage { root }
    }

    /// Returns the root widget (owned by the caller's layout).
    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }
}

fn push_kv(client: &DaemonClient, key: &str, val: &str) {
    let mut changes = HashMap::new();
    changes.insert(key.to_string(), val.to_string());
    let _ = client.update_config(changes);
}

fn wire_bool_switch(
    sw: &adw::SwitchRow,
    config: &Rc<RefCell<HashMap<String, Value>>>,
    client: &DaemonClient,
    on_toast: &ToastFn,
    key: &'static str,
    push_daemon: bool,
    lang: Lang,
) {
    let cfg = config.clone();
    let cli = client.clone();
    let toast = on_toast.clone();
    sw.connect_active_notify(move |row| {
        let active = row.is_active();
        set_bool(&mut cfg.borrow_mut(), key, active);
        save_config(&cfg.borrow());
        if push_daemon {
            push_kv(&cli, key, &active.to_string());
        }
        toast(t(lang, "settings.config_saved"));
    });
}

fn wire_spin(
    spin: &gtk::SpinButton,
    config: &Rc<RefCell<HashMap<String, Value>>>,
    client: &DaemonClient,
    on_toast: &ToastFn,
    key: &'static str,
    lang: Lang,
) {
    let cfg = config.clone();
    let cli = client.clone();
    let toast = on_toast.clone();
    spin.connect_value_changed(move |s| {
        let val = s.value() as u64;
        set_u64(&mut cfg.borrow_mut(), key, val);
        save_config(&cfg.borrow());
        push_kv(&cli, key, &val.to_string());
        toast(t(lang, "settings.config_saved"));
    });
}

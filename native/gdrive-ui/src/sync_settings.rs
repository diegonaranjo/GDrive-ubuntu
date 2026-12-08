//! Synchronization settings page — primary folder, additional bidirectional
//! pairs, mode, interval, bandwidth, advanced options and shortcuts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use serde_json::Value;

use crate::config::{
    get_bool, get_string, get_u64, load_config, save_config, set_bool, set_string, set_sync_pairs,
    set_u64, sync_pairs, SyncPair,
};
use crate::dbus_client::DaemonClient;
use crate::helpers::{open_url, rclone_remote};
use crate::i18n::{t, Lang};

/// Toast callback shared with the window (shows `adw::Toast`).
pub type ToastFn = Rc<dyn Fn(&str)>;

/// The Synchronization page widget.
pub struct SyncSettingsPage {
    root: gtk::Box,
}

impl SyncSettingsPage {
    /// Builds the page; `client` drives daemon side-effects (pause/resume/
    /// config push), `on_toast` reports saved/added/removed feedback.
    pub fn new(client: DaemonClient, lang: Lang, on_toast: ToastFn) -> Self {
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
            t(lang, "sync.title")
        ));
        col.append(&title);

        // Primary location group.
        let g1 = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.location"))
            .build();
        col.append(&g1);

        let folder_row = adw::ActionRow::builder()
            .title(t(lang, "sync.sync_folder"))
            .subtitle(get_string(&config.borrow(), "sync_dir"))
            .build();
        folder_row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
        let change = gtk::Button::builder()
            .label(t(lang, "sync.change"))
            .css_classes(["flat"])
            .build();
        folder_row.add_suffix(&change);
        g1.add(&folder_row);

        {
            let page_folder = folder_row;
            let page_config = config.clone();
            let page_client = client.clone();
            let on_toast = on_toast.clone();
            let parent_widget = root.clone();
            change.connect_clicked(move |_| {
                let dialog = gtk::FileDialog::builder()
                    .title(t(lang, "sync.select_folder"))
                    .build();
                let win = parent_widget.root().and_downcast::<gtk::Window>();
                let page_folder = page_folder.clone();
                let page_config = page_config.clone();
                let page_client = page_client.clone();
                let on_toast = on_toast.clone();
                dialog.select_folder(win.as_ref(), gio::Cancellable::NONE, move |result| {
                    let Ok(gfile) = result else {
                        return;
                    };
                    if let Some(path) = gfile.path() {
                        let p = path.display().to_string();
                        set_string(&mut page_config.borrow_mut(), "sync_dir", &p);
                        save_config(&page_config.borrow());
                        page_folder.set_subtitle(&p);
                        push_kv(&page_client, "sync_dir", &p);
                        on_toast(t(lang, "sync.config_saved"));
                    }
                });
            });
        }

        // Additional bidirectional pairs group.
        let pairs_group = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.extra_folders"))
            .description(t(lang, "sync.extra_folders_desc"))
            .build();
        let add_pair_btn = gtk::Button::builder()
            .label(t(lang, "sync.extra_add"))
            .css_classes(["flat"])
            .build();
        pairs_group.set_header_suffix(Some(&add_pair_btn));
        col.append(&pairs_group);

        let pair_ctx = PairUiCtx {
            group: pairs_group,
            rows: Rc::new(RefCell::new(Vec::new())),
            config: config.clone(),
            client: client.clone(),
            on_toast: on_toast.clone(),
            lang,
        };
        rebuild_pair_rows(&pair_ctx);

        {
            let ctx = pair_ctx;
            let parent_widget = root.clone();
            add_pair_btn.connect_clicked(move |_| {
                let dialog = gtk::FileDialog::builder()
                    .title(t(lang, "sync.select_folder"))
                    .build();
                let win = parent_widget.root().and_downcast::<gtk::Window>();
                let ctx = ctx.clone();
                let win_ref = win.clone();
                dialog.select_folder(win.as_ref(), gio::Cancellable::NONE, move |result| {
                    let Ok(gfile) = result else {
                        return;
                    };
                    if let Some(path) = gfile.path() {
                        prompt_remote_name(win_ref.as_ref(), &path, &ctx);
                    }
                });
            });
        }

        // Mode group (ComboRow).
        let g2 = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.mode"))
            .build();
        col.append(&g2);
        let modes = ["mirror", "selective"];
        let mode_labels: &[&str] = &[t(lang, "sync.mode_mirror"), t(lang, "sync.mode_selective")];
        let model = gtk::StringList::new(mode_labels);
        let mode_row = adw::ComboRow::builder()
            .title(t(lang, "sync.file_mode"))
            .subtitle(t(lang, "sync.file_mode_subtitle"))
            .model(&model)
            .build();
        let current_mode = get_string(&config.borrow(), "sync_mode");
        let sel = modes.iter().position(|m| *m == current_mode).unwrap_or(0) as u32;
        mode_row.set_selected(sel);
        g2.add(&mode_row);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            let on_toast = on_toast.clone();
            mode_row.connect_selected_notify(move |row| {
                let idx = row.selected() as usize;
                let val = modes.get(idx).copied().unwrap_or("mirror");
                set_string(&mut page_config.borrow_mut(), "sync_mode", val);
                save_config(&page_config.borrow());
                push_kv(&page_client, "sync_mode", val);
                on_toast(t(lang, "sync.config_saved"));
            });
        }

        // Scheduling group.
        let g3 = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.scheduling"))
            .build();
        col.append(&g3);
        let intervals = ["manual", "5min", "15min", "30min", "1hr"];
        let interval_labels: &[&str] = &[
            t(lang, "sync.interval_manual"),
            t(lang, "sync.interval_5min"),
            t(lang, "sync.interval_15min"),
            t(lang, "sync.interval_30min"),
            t(lang, "sync.interval_1hr"),
        ];
        let model_i = gtk::StringList::new(interval_labels);
        let interval_row = adw::ComboRow::builder()
            .title(t(lang, "sync.interval"))
            .subtitle(t(lang, "sync.interval_subtitle"))
            .model(&model_i)
            .build();
        let current_iv = get_string(&config.borrow(), "sync_interval");
        let sel = intervals.iter().position(|m| *m == current_iv).unwrap_or(0) as u32;
        interval_row.set_selected(sel);
        g3.add(&interval_row);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            let on_toast = on_toast.clone();
            interval_row.connect_selected_notify(move |row| {
                let idx = row.selected() as usize;
                let val = intervals.get(idx).copied().unwrap_or("manual");
                set_string(&mut page_config.borrow_mut(), "sync_interval", val);
                save_config(&page_config.borrow());
                push_kv(&page_client, "sync_interval", val);
                on_toast(t(lang, "sync.config_saved"));
            });
        }

        // Pause switch (drives daemon pause/resume).
        let pause_sw = adw::SwitchRow::builder()
            .title(t(lang, "sync.pause_sync"))
            .subtitle(t(lang, "sync.pause_subtitle"))
            .active(get_bool(&config.borrow(), "paused"))
            .build();
        g3.add(&pause_sw);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            pause_sw.connect_active_notify(move |row| {
                let active = row.is_active();
                set_bool(&mut page_config.borrow_mut(), "paused", active);
                save_config(&page_config.borrow());
                if active {
                    let _ = page_client.pause();
                } else {
                    let _ = page_client.resume();
                }
            });
        }

        // Watch changes switch.
        let watch_sw = adw::SwitchRow::builder()
            .title(t(lang, "sync.watch_changes"))
            .subtitle(t(lang, "sync.watch_subtitle"))
            .active(get_bool(&config.borrow(), "watch_changes"))
            .build();
        g3.add(&watch_sw);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            let on_toast = on_toast.clone();
            watch_sw.connect_active_notify(move |row| {
                let active = row.is_active();
                set_bool(&mut page_config.borrow_mut(), "watch_changes", active);
                save_config(&page_config.borrow());
                push_kv(&page_client, "watch_changes", &active.to_string());
                on_toast(t(lang, "sync.config_saved"));
            });
        }

        // Bandwidth group.
        let g4 = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.bandwidth"))
            .build();
        col.append(&g4);
        let bw_row = adw::ActionRow::builder()
            .title(t(lang, "sync.global_limit"))
            .subtitle(t(lang, "sync.no_limit"))
            .build();
        let bw_entry = gtk::Entry::builder()
            .placeholder_text(t(lang, "sync.placeholder_bw"))
            .text(get_string(&config.borrow(), "bandwidth_limit"))
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        bw_row.add_suffix(&bw_entry);
        g4.add(&bw_row);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            bw_entry.connect_changed(move |entry| {
                let txt = entry.text().to_string();
                set_string(&mut page_config.borrow_mut(), "bandwidth_limit", &txt);
                save_config(&page_config.borrow());
                push_kv(&page_client, "bandwidth_limit", &txt);
            });
        }

        // Advanced group.
        let g5 = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.advanced"))
            .build();
        col.append(&g5);
        let skip_sw = adw::SwitchRow::builder()
            .title(t(lang, "sync.skip_hidden"))
            .active(get_bool(&config.borrow(), "skip_hidden"))
            .build();
        g5.add(&skip_sw);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            let on_toast = on_toast.clone();
            skip_sw.connect_active_notify(move |row| {
                let active = row.is_active();
                set_bool(&mut page_config.borrow_mut(), "skip_hidden", active);
                save_config(&page_config.borrow());
                push_kv(&page_client, "skip_hidden", &active.to_string());
                on_toast(t(lang, "sync.config_saved"));
            });
        }
        let ts_sw = adw::SwitchRow::builder()
            .title(t(lang, "sync.store_metadata"))
            .active(get_bool(&config.borrow(), "store_metadata"))
            .build();
        g5.add(&ts_sw);
        {
            let page_config = config.clone();
            let page_client = client.clone();
            let on_toast = on_toast.clone();
            ts_sw.connect_active_notify(move |row| {
                let active = row.is_active();
                set_bool(&mut page_config.borrow_mut(), "store_metadata", active);
                save_config(&page_config.borrow());
                push_kv(&page_client, "store_metadata", &active.to_string());
                on_toast(t(lang, "sync.config_saved"));
            });
        }
        let threads_row = adw::ActionRow::builder()
            .title(t(lang, "sync.transfer_threads"))
            .build();
        let spin = gtk::SpinButton::with_range(1.0, 16.0, 1.0);
        spin.set_value(get_u64(&config.borrow(), "num_threads").max(1) as f64);
        threads_row.add_suffix(&spin);
        g5.add(&threads_row);
        {
            let page_config = config.clone();
            let page_client = client;
            let on_toast = on_toast;
            spin.connect_value_changed(move |s| {
                let val = s.value() as u64;
                set_u64(&mut page_config.borrow_mut(), "num_threads", val);
                save_config(&page_config.borrow());
                push_kv(&page_client, "num_threads", &val.to_string());
                on_toast(t(lang, "sync.config_saved"));
            });
        }

        // Shortcuts group.
        let g6 = adw::PreferencesGroup::builder()
            .title(t(lang, "sync.shortcuts"))
            .build();
        col.append(&g6);
        let o1 = adw::ActionRow::builder()
            .title(t(lang, "sync.open_local"))
            .build();
        o1.add_prefix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        let b1 = gtk::Button::builder()
            .label(t(lang, "sync.open"))
            .css_classes(["flat"])
            .build();
        let page_config = config;
        b1.connect_clicked(move |_| {
            let dir = get_string(&page_config.borrow(), "sync_dir");
            open_url(&format!("file://{dir}"));
        });
        o1.add_suffix(&b1);
        g6.add(&o1);

        let o2 = adw::ActionRow::builder()
            .title(t(lang, "sync.open_browser"))
            .build();
        o2.add_prefix(&gtk::Image::from_icon_name("globe-symbolic"));
        let b2 = gtk::Button::builder()
            .label(t(lang, "sync.open"))
            .css_classes(["flat"])
            .build();
        b2.connect_clicked(|_| open_url("https://drive.google.com"));
        o2.add_suffix(&b2);
        g6.add(&o2);

        SyncSettingsPage { root }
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

#[derive(Clone)]
struct PairUiCtx {
    group: adw::PreferencesGroup,
    rows: Rc<RefCell<Vec<gtk::Widget>>>,
    config: Rc<RefCell<HashMap<String, Value>>>,
    client: DaemonClient,
    on_toast: ToastFn,
    lang: Lang,
}

fn persist_pairs(ctx: &PairUiCtx, pairs: &[SyncPair], toast_key: &'static str) {
    set_sync_pairs(&mut ctx.config.borrow_mut(), pairs);
    save_config(&ctx.config.borrow());
    if let Ok(json) = serde_json::to_string(pairs) {
        push_kv(&ctx.client, "sync_pairs", &json);
    }
    rebuild_pair_rows(ctx);
    (ctx.on_toast)(t(ctx.lang, toast_key));
}

fn rebuild_pair_rows(ctx: &PairUiCtx) {
    for row in ctx.rows.borrow().iter() {
        ctx.group.remove(row);
    }
    ctx.rows.borrow_mut().clear();

    let pairs = sync_pairs(&ctx.config.borrow());
    if pairs.is_empty() {
        let empty = adw::ActionRow::builder()
            .title(t(ctx.lang, "sync.extra_empty"))
            .sensitive(false)
            .build();
        ctx.group.add(&empty);
        ctx.rows.borrow_mut().push(empty.upcast());
        return;
    }

    for (idx, pair) in pairs.iter().enumerate() {
        let fallback_name = Path::new(&pair.local_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&pair.local_path);
        let title = if pair.remote_path.is_empty() {
            fallback_name
        } else {
            &pair.remote_path
        };
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(&pair.local_path)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));

        let sw = gtk::Switch::builder()
            .active(pair.enabled)
            .valign(gtk::Align::Center)
            .build();
        {
            let ctx = ctx.clone();
            sw.connect_active_notify(move |switch| {
                let mut updated = sync_pairs(&ctx.config.borrow());
                if let Some(item) = updated.get_mut(idx) {
                    item.enabled = switch.is_active();
                    persist_pairs(&ctx, &updated, "sync.config_saved");
                }
            });
        }
        row.add_suffix(&sw);

        let rm = gtk::Button::builder()
            .label(t(ctx.lang, "sync.extra_remove"))
            .css_classes(["flat"])
            .valign(gtk::Align::Center)
            .build();
        {
            let ctx = ctx.clone();
            rm.connect_clicked(move |_| {
                let mut updated = sync_pairs(&ctx.config.borrow());
                if idx < updated.len() {
                    updated.remove(idx);
                    persist_pairs(&ctx, &updated, "sync.extra_removed");
                }
            });
        }
        row.add_suffix(&rm);

        ctx.group.add(&row);
        ctx.rows.borrow_mut().push(row.upcast());
    }
}

fn prompt_remote_name(parent: Option<&gtk::Window>, local_path: &Path, ctx: &PairUiCtx) {
    let win = gtk::Window::builder()
        .title(t(ctx.lang, "sync.extra_add"))
        .modal(true)
        .default_width(400)
        .build();
    if let Some(p) = parent {
        win.set_transient_for(Some(p));
    }

    let box_layout = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let lbl = gtk::Label::builder()
        .label(t(ctx.lang, "sync.extra_remote_prompt"))
        .xalign(0.0)
        .build();
    let default_name = local_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Folder");
    let entry = gtk::Entry::builder().text(default_name).build();

    let btns = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::End)
        .build();
    let cancel = gtk::Button::builder()
        .label(t(ctx.lang, "sync.extra_cancel"))
        .build();
    let save = gtk::Button::builder()
        .label(t(ctx.lang, "sync.extra_save"))
        .css_classes(["suggested-action"])
        .build();

    let local_str = local_path.to_string_lossy().to_string();
    let commit_fn: Rc<dyn Fn()> = {
        let win = win.clone();
        let entry = entry.clone();
        let ctx = ctx.clone();
        Rc::new(move || {
            let raw = entry.text().trim().to_string();
            if raw.is_empty() {
                return;
            }
            let remote = if raw.contains(':') {
                raw
            } else {
                let base = rclone_remote();
                let prefix = base.trim_end_matches(':');
                format!("{prefix}:{}", raw.trim_matches('/'))
            };
            let mut updated = sync_pairs(&ctx.config.borrow());
            updated.push(SyncPair {
                local_path: local_str.clone(),
                remote_path: remote,
                enabled: true,
            });
            persist_pairs(&ctx, &updated, "sync.extra_added");
            win.close();
        })
    };

    {
        let win = win.clone();
        cancel.connect_clicked(move |_| win.close());
    }
    {
        let commit = commit_fn.clone();
        save.connect_clicked(move |_| commit());
    }
    {
        let commit = commit_fn;
        entry.connect_activate(move |_| commit());
    }

    btns.append(&cancel);
    btns.append(&save);
    box_layout.append(&lbl);
    box_layout.append(&entry);
    box_layout.append(&btns);
    win.set_child(Some(&box_layout));
    win.present();
}

//! Status page — sync status, info and controls.
//!
//! Driven by [`DaemonClient`] over D-Bus. Displays the animated badge,
//! last-sync timestamp, transferred files, errors, speed, progress bar, and
//! Sync/Pause buttons.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk4 as gtk;

use crate::config::{get_string, load_config};
use crate::dbus_client::DaemonClient;
use crate::helpers::format_size;
use crate::i18n::{t, Lang};
use crate::widgets::StatusBadge;

/// Maps a status string to its title/detail i18n keys.
fn status_keys(status: &str) -> (&'static str, &'static str) {
    match status {
        "syncing" => ("status.syncing", "status.detail.syncing"),
        "paused" => ("status.paused", "status.detail.paused"),
        "error" => ("status.error", "status.detail.error"),
        _ => ("status.idle", "status.detail.idle"),
    }
}

/// Creates a small symbolic icon image for an `ActionRow` prefix.
fn info_icon(name: &str) -> gtk::Image {
    gtk::Image::from_icon_name(name)
}

/// The Status page widget.
#[derive(Clone)]
pub struct StatusPage {
    root: gtk::Box,
    client: DaemonClient,
    lang: Lang,
    paused: Rc<Cell<bool>>,
    syncing: Rc<Cell<bool>>,
    title: gtk::Label,
    detail: gtk::Label,
    progress: gtk::ProgressBar,
    last_sync: adw::ActionRow,
    files_row: adw::ActionRow,
    errors_row: adw::ActionRow,
    speed_row: adw::ActionRow,
    sync_btn: gtk::Button,
    pause_btn: gtk::Button,
    badge: StatusBadge,
}

impl StatusPage {
    /// Builds the page, subscribes to the daemon's signals, and performs an
    /// initial status refresh.
    pub fn new(client: DaemonClient, lang: Lang) -> Self {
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

        let badge = StatusBadge::new();
        col.append(badge.widget());

        let title = gtk::Label::builder().halign(gtk::Align::Center).build();
        col.append(&title);

        let detail = gtk::Label::builder()
            .halign(gtk::Align::Center)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .width_chars(40)
            .build();
        detail.add_css_class("dim-label");
        col.append(&detail);

        let progress = gtk::ProgressBar::builder()
            .margin_top(6)
            .margin_start(40)
            .margin_end(40)
            .visible(false)
            .build();
        col.append(&progress);

        // ── Info group ──────────────────────────────────────────────────────
        let info = adw::PreferencesGroup::builder()
            .title(t(lang, "status.info_group"))
            .build();
        col.append(&info);

        let last_sync = adw::ActionRow::builder()
            .title(t(lang, "status.last_sync"))
            .subtitle(t(lang, "status.last_sync_value"))
            .build();
        last_sync.add_prefix(&info_icon("clock-pause-symbolic"));
        info.add(&last_sync);

        let files_row = adw::ActionRow::builder()
            .title(t(lang, "status.files_synced"))
            .subtitle("—")
            .build();
        files_row.add_prefix(&info_icon("check-circle-symbolic"));
        info.add(&files_row);

        let errors_row = adw::ActionRow::builder()
            .title(t(lang, "status.errors"))
            .subtitle("0")
            .build();
        errors_row.add_prefix(&info_icon("alert-circle-symbolic"));
        info.add(&errors_row);

        let speed_row = adw::ActionRow::builder()
            .title(t(lang, "status.speed"))
            .subtitle("—")
            .build();
        speed_row.add_prefix(&info_icon("globe-symbolic"));
        info.add(&speed_row);

        // ── Buttons ─────────────────────────────────────────────────────────
        let btns = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .margin_top(10)
            .build();
        col.append(&btns);

        let sync_btn = gtk::Button::builder()
            .label(t(lang, "status.sync_now"))
            .css_classes(["suggested-action", "pill"])
            .width_request(180)
            .height_request(40)
            .build();
        btns.append(&sync_btn);

        let pause_btn = gtk::Button::builder()
            .label(t(lang, "status.pause"))
            .css_classes(["pill"])
            .width_request(120)
            .height_request(40)
            .build();
        btns.append(&pause_btn);

        let page = StatusPage {
            root,
            client,
            lang,
            paused: Rc::new(Cell::new(false)),
            syncing: Rc::new(Cell::new(false)),
            title,
            detail,
            progress,
            last_sync,
            files_row,
            errors_row,
            speed_row,
            sync_btn,
            pause_btn,
            badge,
        };

        let saved_last = get_string(&load_config(), "last_sync");
        if !saved_last.is_empty() {
            page.last_sync.set_subtitle(&saved_last);
        }

        page.wire_buttons();
        page.wire_signals();
        page.refresh();

        page
    }

    /// Returns the root widget (owned by the caller's layout).
    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Resumes if paused and triggers a manual sync.
    pub fn do_sync(&self) {
        let _ = self.client.resume();
        let _ = self.client.sync_now();
    }

    /// Toggles pause/resume unless a sync is currently running.
    pub fn do_toggle_pause(&self) {
        if self.syncing.get() {
            return;
        }
        if self.paused.get() {
            let _ = self.client.resume();
        } else {
            let _ = self.client.pause();
        }
    }

    /// Re-fetches the daemon status and hydrates every row.
    pub fn refresh(&self) {
        if !self.client.is_available() {
            return;
        }
        if let Ok(status) = self.client.get_status() {
            self.paused.set(status.paused);
            self.syncing.set(status.state == "syncing");
            self.presentation()
                .apply(self.lang, &status.state, status.paused);
            if !status.last_sync.is_empty() {
                self.last_sync.set_subtitle(&status.last_sync);
            }
            self.files_row.set_subtitle(&status.files_synced);
            self.errors_row.set_subtitle(&status.errors);
            if status.state == "syncing" {
                if status.transferred > 0 || status.total > 0 {
                    let txt = format!(
                        "{} / {}",
                        format_size(status.transferred),
                        format_size(status.total)
                    );
                    self.detail.set_text(&txt);
                    if status.total > 0 {
                        self.progress.set_visible(true);
                        self.progress.set_fraction(
                            (status.transferred as f64 / status.total as f64).min(1.0),
                        );
                        self.progress.set_text(Some(&txt));
                        self.progress.set_show_text(true);
                    }
                }
                if !status.speed.is_empty() {
                    self.speed_row.set_subtitle(&status.speed);
                }
            }
        }
    }

    fn wire_buttons(&self) {
        let me = self.clone();
        self.sync_btn.connect_clicked(move |_| me.do_sync());

        let me = self.clone();
        self.pause_btn
            .connect_clicked(move |_| me.do_toggle_pause());
    }

    fn wire_signals(&self) {
        let lang = self.lang;
        let pres = self.presentation();
        let paused_flag = self.paused.clone();
        let syncing_flag = self.syncing.clone();

        self.client.on_status_changed(move |status, paused| {
            paused_flag.set(paused);
            syncing_flag.set(status == "syncing");
            pres.apply(lang, &status, paused);
        });

        let me = self.clone();
        let last_poll = Rc::new(Cell::new(Instant::now()));
        self.client.on_progress(move |text, transferred, total| {
            me.detail.set_text(&text);
            if total > 0 {
                let frac = (transferred as f64 / total as f64).min(1.0);
                me.progress.set_visible(true);
                me.progress.set_fraction(frac);
                me.progress.set_text(Some(&format!(
                    "{} / {}",
                    format_size(transferred),
                    format_size(total)
                )));
                me.progress.set_show_text(true);
            } else {
                me.progress.set_visible(false);
            }
            if last_poll.get().elapsed().as_secs() >= 2 {
                last_poll.set(Instant::now());
                if let Ok(st) = me.client.get_status() {
                    me.files_row.set_subtitle(&st.files_synced);
                    me.errors_row.set_subtitle(&st.errors);
                }
            }
        });

        let speed_row = self.speed_row.clone();
        self.client.on_speed_changed(move |speed| {
            speed_row.set_subtitle(&speed);
        });

        let me = self.clone();
        self.client.on_sync_finished(move |_ok, _msg| {
            me.speed_row.set_subtitle("—");
            me.refresh();
        });
    }

    fn presentation(&self) -> StatusPresentation {
        StatusPresentation {
            badge: self.badge.clone(),
            title: self.title.clone(),
            detail: self.detail.clone(),
            progress: self.progress.clone(),
            sync_btn: self.sync_btn.clone(),
            pause_btn: self.pause_btn.clone(),
        }
    }
}

#[derive(Clone)]
struct StatusPresentation {
    badge: StatusBadge,
    title: gtk::Label,
    detail: gtk::Label,
    progress: gtk::ProgressBar,
    sync_btn: gtk::Button,
    pause_btn: gtk::Button,
}

impl StatusPresentation {
    fn apply(&self, lang: Lang, status: &str, paused: bool) {
        self.badge.set_status(status);
        let (tk, dk) = status_keys(status);
        self.title.set_markup(&format!(
            "<span size=\"x-large\" weight=\"bold\">{}</span>",
            t(lang, tk)
        ));
        self.detail.set_text(t(lang, dk));
        self.pause_btn.set_label(if paused {
            t(lang, "status.resume")
        } else {
            t(lang, "status.pause")
        });
        self.sync_btn.set_sensitive(status != "syncing");
        self.pause_btn.set_sensitive(status != "syncing");
        self.progress.set_visible(status == "syncing");
    }
}

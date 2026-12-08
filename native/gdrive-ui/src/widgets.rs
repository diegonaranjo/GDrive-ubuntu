//! Reusable widgets (GTK4/libadwaita).

use adw::prelude::*;
use gtk4 as gtk;

use crate::i18n::{t, Lang};

/// Status badge colors (official Google Drive palette).
const STATUS_BADGE_COLORS: [(&str, &str); 5] = [
    ("idle", "#1E8E3E"),
    ("syncing", "#1A73E8"),
    ("paused", "#F9AB00"),
    ("error", "#D93025"),
    ("unknown", "#888888"),
];

/// Icon per status state (symbolic names installed by the project).
const STATUS_ICONS: [(&str, &str); 5] = [
    ("idle", "gdrive-status-symbolic"),
    ("syncing", "gdrive-syncing-symbolic"),
    ("paused", "gdrive-paused-symbolic"),
    ("error", "gdrive-error-symbolic"),
    ("unknown", "dialog-information-symbolic"),
];

/// Sidebar navigation button with an icon, label, and optional status dot.
#[derive(Clone)]
pub struct SidebarButton {
    /// Underlying clickable button.
    pub button: gtk::Button,
    dot: gtk::Box,
}

impl SidebarButton {
    /// Creates a sidebar navigation button.
    pub fn new(label: &str, icon_name: &str) -> Self {
        let button = gtk::Button::builder()
            .css_classes(["sidebar-item", "flat"])
            .halign(gtk::Align::Fill)
            .build();

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_start(8)
            .margin_end(8)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        button.set_child(Some(&content));

        let icon = gtk::Image::from_icon_name(icon_name);
        icon.set_pixel_size(20);
        content.append(&icon);

        let lbl = gtk::Label::builder()
            .label(label)
            .hexpand(true)
            .xalign(0.0)
            .build();
        content.append(&lbl);

        let dot = gtk::Box::builder()
            .css_classes(["status-dot"])
            .width_request(8)
            .height_request(8)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::End)
            .visible(false)
            .build();
        content.append(&dot);

        SidebarButton { button, dot }
    }

    /// Marks this button as the active navigation item.
    pub fn set_active(&self, active: bool) {
        if active {
            self.button.add_css_class("active");
        } else {
            self.button.remove_css_class("active");
        }
    }

    /// Updates the colored status dot on this sidebar item.
    pub fn set_badge_status(&self, status: &str) {
        for (s, _) in STATUS_BADGE_COLORS {
            if s != "unknown" {
                self.dot.remove_css_class(s);
            }
        }
        if status != "unknown" {
            self.dot.add_css_class(status);
        }
        self.dot.set_visible(true);
    }
}

/// Circular status badge shown at the top of the Status page.
#[derive(Clone)]
pub struct StatusBadge {
    container: gtk::Box,
    icon: gtk::Image,
}

impl StatusBadge {
    /// Creates a badge in the `idle` state.
    pub fn new() -> Self {
        let container = gtk::Box::builder()
            .halign(gtk::Align::Center)
            .margin_top(10)
            .build();
        let icon = gtk::Image::builder().pixel_size(48).build();
        icon.add_css_class("status-badge-icon");
        container.append(&icon);

        let badge = StatusBadge { container, icon };
        badge.set_status("idle");
        badge
    }

    /// Returns the underlying widget (owned by the caller's layout).
    pub fn widget(&self) -> &gtk::Box {
        &self.container
    }

    /// Applies the state: tint color + icon + CSS class.
    pub fn set_status(&self, status: &str) {
        let icon = STATUS_ICONS
            .iter()
            .find(|(s, _)| *s == status)
            .map_or("dialog-information-symbolic", |(_, i)| i);

        self.container.add_css_class("status-badge");
        for (s, _) in STATUS_BADGE_COLORS {
            if s != "unknown" {
                self.container.remove_css_class(s);
            }
        }
        if status != "unknown" {
            self.container.add_css_class(status);
        }

        self.icon.set_icon_name(Some(icon));
    }
}

impl Default for StatusBadge {
    fn default() -> Self {
        Self::new()
    }
}

/// Shows a modal `adw::MessageDialog` and runs `on_confirm` when accepted.
pub fn show_confirm_dialog<F>(
    parent: Option<&gtk::Window>,
    lang: Lang,
    title: &str,
    body: &str,
    confirm_label: Option<&str>,
    destructive: bool,
    on_confirm: F,
) where
    F: Fn() + 'static,
{
    let confirm = confirm_label.unwrap_or_else(|| t(lang, "widget.confirm"));
    let dlg = adw::MessageDialog::builder()
        .modal(true)
        .heading(title)
        .body(body)
        .build();
    if let Some(p) = parent {
        dlg.set_transient_for(Some(p));
    }
    dlg.add_response("cancel", t(lang, "widget.cancel"));
    dlg.add_response("confirm", confirm);
    dlg.set_response_appearance(
        "confirm",
        if destructive {
            adw::ResponseAppearance::Destructive
        } else {
            adw::ResponseAppearance::Suggested
        },
    );
    dlg.set_default_response(Some("cancel"));
    dlg.set_close_response("cancel");
    dlg.connect_response(None, move |_dialog, response| {
        if response == "confirm" {
            on_confirm();
        }
    });
    dlg.present();
}

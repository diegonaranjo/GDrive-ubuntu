//! Activity page — shows the recent activity log with search and clear.
//!
//! Reads only the last 128 KB of `activity.log` (max 100 lines, newest first)
//! so large historical logs render in sub-millisecond time.

use std::cell::RefCell;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;

use crate::config::config_dir;
use crate::i18n::{t, Lang};

/// Maximum tail window read from `activity.log` (128 KB).
const TAIL_WINDOW_BYTES: u64 = 128 * 1024;
/// Maximum number of lines shown on the Activity page.
const TAIL_MAX_LINES: usize = 100;

/// Returns up to `limit` complete trailing lines from `path`, reading at most
/// `window_bytes` from the end of the file.
pub fn read_tail_lines(path: &Path, limit: usize, window_bytes: u64) -> Vec<String> {
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(size) = file.seek(SeekFrom::End(0)) else {
        return Vec::new();
    };
    let start = size.saturating_sub(window_bytes);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if start > 0 && !lines.is_empty() {
        // Seek may land mid-line; discard the partial leading line.
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(limit);
    lines.into_iter().skip(skip).map(str::to_string).collect()
}

/// The Activity page widget.
#[derive(Clone)]
pub struct ActivityPage {
    root: gtk::Box,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    filter: Rc<RefCell<String>>,
    lang: Lang,
}

impl ActivityPage {
    /// Builds the page and loads the activity log.
    pub fn new(lang: Lang) -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .vexpand(true)
            .build();

        let header = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .margin_top(20)
            .margin_bottom(10)
            .margin_start(24)
            .margin_end(24)
            .spacing(8)
            .build();
        root.append(&header);

        let title = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        title.set_markup(&format!(
            "<span size=\"xx-large\" weight=\"bold\">{}</span>",
            t(lang, "activity.title")
        ));
        header.append(&title);

        let clear_btn = gtk::Button::builder()
            .label(t(lang, "activity.clear"))
            .css_classes(["flat"])
            .build();
        header.append(&clear_btn);

        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(t(lang, "activity.search_placeholder")));
        root.append(&search);

        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .build();
        root.append(&scroll);

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        scroll.set_child(Some(&list));

        let filter = Rc::new(RefCell::new(String::new()));

        let page = ActivityPage {
            root,
            search,
            list,
            filter,
            lang,
        };

        {
            let list = page.list.clone();
            let filter = page.filter.clone();
            list.set_filter_func(move |row| {
                let text = filter.borrow().clone();
                if text.is_empty() {
                    return true;
                }
                search_text(row).contains(&text)
            });
        }

        {
            let page_search = page.search.clone();
            let page_filter = page.filter.clone();
            let page_list = page.list.clone();
            page_search.connect_search_changed(move |entry| {
                *page_filter.borrow_mut() = entry.text().to_lowercase();
                page_list.invalidate_filter();
            });
        }

        {
            let me = page.clone();
            clear_btn.connect_clicked(move |_| {
                let log = config_dir().join("activity.log");
                let _ = fs::remove_file(&log);
                me.reload();
            });
        }

        page.reload();

        page
    }

    /// Returns the root widget (owned by the caller's layout).
    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Reloads the activity log rows from disk.
    pub fn reload(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let log = config_dir().join("activity.log");
        let lines = read_tail_lines(&log, TAIL_MAX_LINES, TAIL_WINDOW_BYTES);
        if lines.is_empty() {
            self.list.append(&no_activity_row(self.lang));
            return;
        }
        for line in lines.into_iter().rev() {
            if let Some(row) = parse_activity_line(&line) {
                self.list.append(&row);
            }
        }
    }
}

fn parse_activity_line(line: &str) -> Option<adw::ActionRow> {
    let mut parts = line.splitn(3, " | ");
    let timestamp = parts.next()?;
    let component = parts.next()?;
    let detail = parts.next().unwrap_or("");
    let subtitle = if detail.is_empty() {
        timestamp.to_string()
    } else {
        format!("{timestamp} — {detail}")
    };
    Some(
        adw::ActionRow::builder()
            .title(component)
            .subtitle(&subtitle)
            .build(),
    )
}

fn search_text(row: &gtk::ListBoxRow) -> String {
    let mut hay = String::new();
    if let Some(child) = row.child() {
        if let Ok(action) = child.downcast::<adw::ActionRow>() {
            hay.push_str(&action.title().to_lowercase());
            hay.push(' ');
            hay.push_str(&action.subtitle().unwrap_or_default().to_lowercase());
        }
    }
    hay
}

fn no_activity_row(lang: Lang) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(t(lang, "activity.no_activity"))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn read_tail_lines_caps_window_and_drops_partial_line() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("activity.log");
        let mut f = fs::File::create(&path).unwrap();
        for i in 0..500 {
            writeln!(f, "08/12/2026 12:00:00 | Sync | line number {i:04}").unwrap();
        }
        let lines = read_tail_lines(&path, 10, 512);
        assert_eq!(lines.len(), 10);
        assert!(lines.last().unwrap().ends_with("line number 0499"));
        assert!(lines.first().unwrap().ends_with("line number 0490"));
    }
}

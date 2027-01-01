//! Utility helpers: size formatting, `rclone` queries, daemon startup, and log
//! export.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// D-Bus well-known name owned by `gdrive-daemon`.
pub const DAEMON_ID: &str = "com.gdrive.Client";
/// User systemd service name for the daemon.
const DAEMON_UNIT: &str = "gdrive-daemon.service";

/// Returns the configured rclone remote (`GDRIVE_REMOTE` or `gdrive:`).
pub fn rclone_remote() -> String {
    match std::env::var("GDRIVE_REMOTE") {
        Ok(v) if !v.is_empty() => v,
        _ => "gdrive:".to_string(),
    }
}

/// Formats a byte count into a compact human-readable string (`0 B`, `1.5 GB`).
pub fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} PB")
}

/// Runs `rclone about <remote> --json` and returns the parsed JSON object, or
/// `None` on failure.
pub fn rclone_about() -> Option<serde_json::Value> {
    let remote = rclone_remote();
    let out = Command::new("rclone")
        .args(["about", &remote, "--json"])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

/// Returns `true` when the remote exists in `rclone listremotes`.
pub fn rclone_remote_exists() -> bool {
    let remote = rclone_remote();
    let name = remote.trim_end_matches(':');
    let Ok(out) = Command::new("rclone").arg("listremotes").output() else {
        return false;
    };
    out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.trim().trim_end_matches(':') == name)
}

/// Returns `true` when the remote exists and responds to `rclone about`.
pub fn rclone_is_authorized() -> bool {
    if !rclone_remote_exists() {
        return false;
    }
    rclone_about().is_some()
}

/// Creates the remote if absent and completes OAuth in the browser via
/// `rclone config reconnect`.
pub fn rclone_sign_in() -> bool {
    let remote = rclone_remote();
    let name = remote.trim_end_matches(':');

    if !rclone_remote_exists() {
        let _ = Command::new("rclone")
            .args([
                "config",
                "create",
                name,
                "drive",
                "scope=drive",
                "--non-interactive",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    let Ok(mut child) = Command::new("rclone")
        .args(["config", "reconnect", &remote])
        .envs(graphical_env())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return false;
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"y\nn\n");
    }

    let opened = Arc::new(AtomicBool::new(false));
    let spawn_watcher = |pipe: Option<Box<dyn Read + Send>>, flag: Arc<AtomicBool>| {
        std::thread::spawn(move || {
            let Some(stream) = pipe else { return };
            let reader = BufReader::new(stream);
            for line in reader.lines().map_while(Result::ok) {
                if flag.load(Ordering::SeqCst) {
                    continue;
                }
                if let Some(idx) = line.find("http://127.0.0.1:53682/auth?state=") {
                    let url: String = line[idx..]
                        .chars()
                        .take_while(|c| !c.is_whitespace())
                        .collect();
                    if !url.is_empty() && !flag.swap(true, Ordering::SeqCst) {
                        open_url(&url);
                    }
                }
            }
        })
    };

    let t_out = spawn_watcher(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
        opened.clone(),
    );
    let t_err = spawn_watcher(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
        opened,
    );

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > Duration::from_secs(180) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = t_out.join();
                    let _ = t_err.join();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => {
                let _ = t_out.join();
                let _ = t_err.join();
                return false;
            }
        }
    }
    let _ = t_out.join();
    let _ = t_err.join();
    rclone_is_authorized()
}

/// Clears rclone's VFS/API cache for the active remote.
pub fn rclone_cleancache() -> bool {
    let remote = rclone_remote();
    Command::new("rclone")
        .args(["cleancache", &remote])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Resolves the email of the account linked to the remote, or `None`.
pub fn rclone_user_email() -> Option<String> {
    let remote = rclone_remote();
    if let Ok(out) = Command::new("rclone")
        .args(["config", "show", &remote])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let line = line.trim();
                for key in ["user", "account", "email"] {
                    if let Some(rest) = line.strip_prefix(key).and_then(|r| r.strip_prefix(" =")) {
                        let val = rest.trim();
                        if !val.is_empty() {
                            return Some(val.to_string());
                        }
                    }
                }
            }
        }
    }
    let out = Command::new("rclone")
        .args(["backend", "user", &remote])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    data.get("email")
        .or_else(|| data.get("userEmailAddress"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Lists top-level directories of the remote via `rclone lsd`, preserving
/// spaces in folder names.
pub fn rclone_lsd(remote: &str) -> Vec<String> {
    let target = if remote.is_empty() {
        rclone_remote()
    } else {
        remote.to_string()
    };
    let Ok(out) = Command::new("rclone").args(["lsd", &target]).output() else {
        return Vec::new();
    };
    if !out.status.success() || out.stdout.is_empty() {
        return Vec::new();
    }
    parse_lsd_output(&String::from_utf8_lossy(&out.stdout))
}

/// Parses `rclone lsd` output, skipping the 4 fixed metadata columns
/// (`size`, `date`, `time`, `count`) so folder names containing spaces stay intact.
pub fn parse_lsd_output(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let mut rest = trimmed;
            for _ in 0..4 {
                let idx = rest.find(char::is_whitespace)?;
                rest = rest[idx..].trim_start();
            }
            if rest.is_empty() {
                None
            } else {
                Some(rest.to_string())
            }
        })
        .collect()
}

/// Opens a URL or local path via `xdg-open`.
pub fn open_url(url: &str) {
    let _ = Command::new("xdg-open")
        .arg(url)
        .envs(graphical_env())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Ensures `gdrive-daemon` is running on the session bus, preferring the
/// supervised `systemd --user` unit when installed.
pub fn ensure_daemon() -> bool {
    if daemon_name_owned() {
        return true;
    }

    let has_unit = Command::new("systemctl")
        .args(["--user", "cat", DAEMON_UNIT])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());

    if has_unit {
        let started = Command::new("systemctl")
            .args(["--user", "start", DAEMON_UNIT])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !started {
            return false;
        }
        return wait_for_daemon(Duration::from_secs(5));
    }

    let Some(bin) = find_daemon_binary(
        std::env::var_os("GDRIVE_DAEMON_BIN")
            .map(PathBuf::from)
            .as_deref(),
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
    ) else {
        return false;
    };

    if Command::new(bin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_err()
    {
        return false;
    }
    wait_for_daemon(Duration::from_secs(5))
}

fn daemon_name_owned() -> bool {
    Command::new("busctl")
        .args(["--user", "status", DAEMON_ID])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn wait_for_daemon(timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if daemon_name_owned() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    daemon_name_owned()
}

/// Locates `gdrive-daemon` across overrides, sibling/repo builds, user install,
/// and system package paths.
pub fn find_daemon_binary(
    override_bin: Option<&Path>,
    exe: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(ov) = override_bin {
        if !ov.as_os_str().is_empty() {
            candidates.push(ov.to_path_buf());
        }
    }
    if let Some(exe_path) = exe {
        if let Some(dir) = exe_path.parent() {
            candidates.push(dir.join("gdrive-daemon"));
            candidates.push(dir.join("../../../gdrive-core/target/release/gdrive-daemon"));
            candidates.push(dir.join("../../../gdrive-core/target/debug/gdrive-daemon"));
        }
    }
    if let Some(h) = home {
        candidates.push(h.join(".local/bin/gdrive-daemon"));
    }
    candidates.push(PathBuf::from("/usr/local/bin/gdrive-daemon"));
    candidates.push(PathBuf::from("/usr/bin/gdrive-daemon"));

    candidates.into_iter().find(|p| p.is_file())
}

/// Creates or removes `~/.config/autostart/gdrive.desktop`.
pub fn toggle_autostart(enable: bool) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let dir = PathBuf::from(home).join(".config").join("autostart");
    let file = dir.join("gdrive.desktop");
    if enable {
        let _ = std::fs::create_dir_all(&dir);
        let launcher = find_autostart_exec(
            std::env::current_exe().ok().as_deref(),
            std::env::var_os("HOME").map(PathBuf::from).as_deref(),
            std::env::var_os("APPIMAGE").map(PathBuf::from).as_deref(),
        );
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Google Drive\n\
             Exec=\"{launcher}\" --background\nIcon=google-drive\nTerminal=false\n\
             Hidden=false\nX-GNOME-Autostart-enabled=true\n"
        );
        let _ = std::fs::write(file, entry);
    } else {
        let _ = std::fs::remove_file(file);
    }
}

fn find_autostart_exec(exe: Option<&Path>, home: Option<&Path>, appimage: Option<&Path>) -> String {
    if let Some(appimage) = appimage {
        if appimage.is_file() {
            return appimage.to_string_lossy().to_string();
        }
    }
    if let Some(h) = home {
        let user_bin = h.join(".local/bin/gdrive-ui");
        if user_bin.is_file() {
            return user_bin.to_string_lossy().to_string();
        }
    }
    if Path::new("/usr/bin/gdrive").is_file() {
        return "/usr/bin/gdrive".to_string();
    }
    if let Some(e) = exe {
        return e.to_string_lossy().to_string();
    }
    "gdrive-ui".to_string()
}

/// Exports `activity.log`, `rclone.log`, and `debug.log` into a compressed ZIP
/// archive at `dest`.
pub fn export_logs_zip(dest: &Path, log_dir: &Path) -> std::io::Result<()> {
    let file = std::fs::File::create(dest)?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for name in ["activity.log", "rclone.log", "debug.log"] {
        let path = log_dir.join(name);
        if !path.is_file() {
            continue;
        }
        let data = std::fs::read(&path)?;
        zip.start_file(name, options)
            .map_err(std::io::Error::other)?;
        zip.write_all(&data)?;
    }

    zip.finish().map_err(std::io::Error::other)?;
    Ok(())
}

fn graphical_env() -> HashMap<String, String> {
    let mut env: HashMap<String, String> = std::env::vars().collect();
    env.entry("DISPLAY".into()).or_insert_with(|| ":0".into());
    env.entry("WAYLAND_DISPLAY".into())
        .or_insert_with(|| "wayland-0".into());
    env.entry("XDG_DATA_DIRS".into()).or_insert_with(|| {
        "/usr/share/ubuntu:/usr/share/gnome:/usr/local/share/:/usr/share/".into()
    });
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_size_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(500), "500.0 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(15 * 1024 * 1024 * 1024), "15.0 GB");
    }

    #[test]
    fn format_size_fractional() {
        assert_eq!(format_size(1536), "1.5 KB");
    }

    #[test]
    fn parse_lsd_output_preserves_spaces() {
        let raw = "           0 2026-12-08 11:16:36        -1 Digitar\n\
                   0 2026-08-03 16:04:11        -1 Google AI Studio\n\
                   0 2026-12-08 11:44:56        -1 Imagenes\n";
        assert_eq!(
            parse_lsd_output(raw),
            vec!["Digitar", "Google AI Studio", "Imagenes"]
        );
    }

    #[test]
    fn find_daemon_binary_finds_appdir_sibling() {
        let tmp = tempfile::TempDir::new().unwrap();
        let ui = tmp.path().join("usr/bin/gdrive-ui");
        let daemon = tmp.path().join("usr/bin/gdrive-daemon");
        std::fs::create_dir_all(ui.parent().unwrap()).unwrap();
        std::fs::write(&daemon, "bin").unwrap();
        assert_eq!(find_daemon_binary(None, Some(&ui), None), Some(daemon));
    }

    #[test]
    fn find_autostart_exec_prefers_appimage_over_mount_path() {
        let tmp = tempfile::TempDir::new().unwrap();
        let appimage = tmp.path().join("GDrive.AppImage");
        std::fs::write(&appimage, "elf").unwrap();
        let mounted_ui = tmp.path().join("mount/usr/bin/gdrive-ui");

        assert_eq!(
            find_autostart_exec(Some(&mounted_ui), None, Some(&appimage)),
            appimage.to_string_lossy().to_string()
        );
        assert_eq!(
            find_autostart_exec(Some(&mounted_ui), None, None),
            mounted_ui.to_string_lossy().to_string()
        );
    }

    #[test]
    fn export_logs_zip_writes_present_log_files() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("activity.log"), "line1\n").unwrap();
        std::fs::write(tmp.path().join("debug.log"), "dbg\n").unwrap();
        let out = tmp.path().join("logs.zip");
        export_logs_zip(&out, tmp.path()).unwrap();
        let file = std::fs::File::open(&out).unwrap();
        let archive = zip::ZipArchive::new(file).unwrap();
        assert_eq!(archive.len(), 2);
    }
}

//! Native system-tray icon (`StatusNotifierItem`) driven inside `gdrive-daemon`.
//!
//! Replaces the legacy Python GTK3/AppIndicator3 `gdrive-tray.py` process.
//! Runs on top of the daemon's Tokio runtime and D-Bus session using [`ksni`],
//! eliminating GTK3 dependencies and ~55 MB of resident Python overhead.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, Status, ToolTip, TrayMethods};
use tokio::sync::mpsc::{self, UnboundedSender};

use crate::daemon::{toggle_paused, trigger_sync, SharedState};
use crate::i18n::t;
use crate::logging::{log_write, Level};
use crate::rclone::{
    graphical_env, notify_desktop, open_with_xdg, rclone_is_authorized, rclone_sign_in,
    rclone_sign_out, rclone_user_email,
};
use crate::sync::SyncStatus;

/// D-Bus application ID of the GTK4 window (`gdrive-ui`).
const UI_APP_ID: &str = "com.gdrive.ClientUI";
/// Number of frames in `gdrive-syncing-frame-<n>.svg`.
const ANIM_FRAMES: u8 = 8;

/// Commands dispatched from non-blocking SNI tray callbacks to the async loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    /// Open or focus the main `gdrive-ui` window on the Settings/main view.
    OpenSettings,
    /// Trigger an immediate sync across all active pairs.
    SyncNow,
    /// Toggle the paused state.
    TogglePause,
    /// Open the primary local sync directory.
    OpenFolder,
    /// Open Google Drive in the web browser.
    OpenBrowser,
    /// Open Google account settings in the web browser.
    ManageAccount,
    /// Launch interactive Google OAuth sign-in via rclone.
    SignIn,
    /// Remove the rclone Google Drive remote configuration.
    SignOut,
    /// Request daemon and tray shutdown.
    Quit,
}

/// Snapshot of tray state rendered by [`ksni::Tray`].
#[derive(Debug, Clone)]
pub struct GdriveTray {
    /// Current synchronization engine status.
    pub sync_status: SyncStatus,
    /// Whether sync is paused.
    pub paused: bool,
    /// Current animation frame (`1..=8`) when syncing.
    pub frame: u8,
    /// Cached rclone authorization state.
    pub signed_in: bool,
    /// Cached Google account email (when available).
    pub email: Option<String>,
    /// True while a sign-in or sign-out operation is running.
    pub auth_busy: bool,
    /// Cached language code so language switches trigger a menu refresh.
    pub language: String,
    /// Path added to the tray icon theme search path, if a local icon tree exists.
    pub icon_theme: String,
    /// Channel to forward user clicks to the async handler loop.
    cmd_tx: UnboundedSender<TrayCommand>,
}

impl GdriveTray {
    /// Creates a tray model reflecting `state` at startup.
    pub fn from_state(state: &SharedState, cmd_tx: UnboundedSender<TrayCommand>) -> Self {
        let (paused, language) = {
            let cfg = state.config.lock().unwrap();
            (cfg.paused, cfg.language.clone())
        };
        GdriveTray {
            sync_status: state.current_status(),
            paused,
            frame: 1,
            signed_in: false,
            email: None,
            auth_busy: false,
            language,
            icon_theme: resolve_icon_theme_path(
                std::env::current_exe().ok().as_deref(),
                Path::new("."),
            ),
            cmd_tx,
        }
    }

    /// Icon name matching the active sync state (`google-drive` when idle,
    /// animated frames while syncing).
    pub fn active_icon_name(&self) -> String {
        match self.sync_status {
            SyncStatus::Syncing => {
                format!("gdrive-syncing-frame-{}", self.frame.clamp(1, ANIM_FRAMES))
            }
            SyncStatus::Paused => "gdrive-paused-symbolic".to_string(),
            SyncStatus::Error => "gdrive-error-symbolic".to_string(),
            SyncStatus::Idle => {
                if self.paused {
                    "gdrive-paused-symbolic".to_string()
                } else {
                    "google-drive".to_string()
                }
            }
        }
    }

    /// Localized human-readable state label.
    pub fn status_label(&self) -> String {
        match self.sync_status {
            SyncStatus::Syncing => t("tray.syncing"),
            SyncStatus::Paused => t("tray.paused"),
            SyncStatus::Error => t("tray.error"),
            SyncStatus::Idle => {
                if self.paused {
                    t("tray.paused")
                } else {
                    t("tray.idle")
                }
            }
        }
    }

    fn send(&self, cmd: TrayCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

impl ksni::Tray for GdriveTray {
    fn id(&self) -> String {
        "google-drive".to_string()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn title(&self) -> String {
        format!("Google Drive — {}", self.status_label())
    }

    fn status(&self) -> Status {
        match self.sync_status {
            SyncStatus::Error => Status::NeedsAttention,
            _ => Status::Active,
        }
    }

    fn icon_theme_path(&self) -> String {
        self.icon_theme.clone()
    }

    fn icon_name(&self) -> String {
        self.active_icon_name()
    }

    fn attention_icon_name(&self) -> String {
        self.active_icon_name()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: self.active_icon_name(),
            icon_pixmap: Vec::new(),
            title: "Google Drive".to_string(),
            description: self.status_label(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::OpenSettings);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let syncing = self.sync_status == SyncStatus::Syncing;
        let session_label = match &self.email {
            Some(email) if !email.is_empty() => format!("👤 {email}"),
            _ => format!("👤 {}", t("tray.session_started")),
        };
        let pause_label = if self.paused {
            t("tray.resume")
        } else {
            t("tray.pause")
        };
        let pause_icon = if self.paused {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        };

        vec![
            StandardItem {
                label: format!("● {}", self.status_label()),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: session_label,
                enabled: false,
                visible: self.signed_in,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t("tray.sign_in"),
                icon_name: "changes-prevent-symbolic".to_string(),
                visible: !self.signed_in,
                enabled: !self.auth_busy,
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::SignIn)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t("tray.sign_out"),
                icon_name: "system-log-out-symbolic".to_string(),
                visible: self.signed_in,
                enabled: !self.auth_busy,
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::SignOut)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t("tray.settings"),
                icon_name: "preferences-system-symbolic".to_string(),
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::OpenSettings)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t("tray.sync_now"),
                icon_name: "view-refresh-symbolic".to_string(),
                enabled: !syncing,
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::SyncNow)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: pause_label,
                icon_name: pause_icon.to_string(),
                enabled: !syncing,
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::TogglePause)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t("tray.open_folder"),
                icon_name: "folder-open-symbolic".to_string(),
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::OpenFolder)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t("tray.open_browser"),
                icon_name: "applications-internet-symbolic".to_string(),
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::OpenBrowser)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t("tray.manage_account"),
                icon_name: "user-info-symbolic".to_string(),
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::ManageAccount)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t("tray.quit"),
                icon_name: "application-exit-symbolic".to_string(),
                activate: Box::new(|this: &mut Self| this.send(TrayCommand::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Spawns the `StatusNotifierItem` tray inside the daemon's Tokio runtime.
///
/// Uses `assume_sni_available(true)` so startup succeeds even before the desktop
/// shell's watcher finishes initializing, and degrades gracefully if the tray
/// service cannot register without stopping the sync engine.
pub async fn spawn_tray(state: Arc<SharedState>) -> Option<ksni::Handle<GdriveTray>> {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    let initial = GdriveTray::from_state(&state, cmd_tx);

    let handle = match initial.assume_sni_available(true).spawn().await {
        Ok(h) => h,
        Err(e) => {
            log_write(
                &state.config.lock().unwrap(),
                Level::Error,
                "Tray",
                &format!("failed to register system tray: {e}"),
                false,
            );
            return None;
        }
    };

    let (auth_tx, mut auth_rx) = mpsc::unbounded_channel::<(bool, Option<String>)>();
    spawn_auth_refresh(auth_tx.clone());

    let handle_loop = handle.clone();
    tokio::spawn(async move {
        let mut last_status = state.current_status();
        let mut last_paused = state.is_paused();
        let mut last_lang = { state.config.lock().unwrap().language.clone() };
        let mut last_auth_check = Instant::now();
        let mut frame: u8 = 1;

        loop {
            if state.quit_requested.load(Ordering::SeqCst) {
                break;
            }

            let tick_ms = if last_status == SyncStatus::Syncing {
                250
            } else {
                500
            };

            tokio::select! {
                Some(cmd) = cmd_rx.recv() => {
                    handle_command(&state, &handle_loop, &auth_tx, cmd).await;
                }
                Some((signed_in, email)) = auth_rx.recv() => {
                    handle_loop.update(move |tray| {
                        tray.signed_in = signed_in;
                        tray.email = email;
                        tray.auth_busy = false;
                    }).await;
                }
                _ = tokio::time::sleep(Duration::from_millis(tick_ms)) => {}
            }

            let status = state.current_status();
            let paused = state.is_paused();
            let lang = { state.config.lock().unwrap().language.clone() };

            let animating = status == SyncStatus::Syncing;
            if animating {
                frame = (frame % ANIM_FRAMES) + 1;
            } else {
                frame = 1;
            }

            if animating || status != last_status || paused != last_paused || lang != last_lang {
                let next_frame = frame;
                let next_lang = lang.clone();
                handle_loop
                    .update(move |tray| {
                        tray.sync_status = status;
                        tray.paused = paused;
                        tray.frame = next_frame;
                        tray.language = next_lang;
                    })
                    .await;
                last_status = status;
                last_paused = paused;
                last_lang = lang;
            }

            if last_auth_check.elapsed() >= Duration::from_secs(300) {
                last_auth_check = Instant::now();
                spawn_auth_refresh(auth_tx.clone());
            }
        }
    });

    Some(handle)
}

async fn handle_command(
    state: &Arc<SharedState>,
    handle: &ksni::Handle<GdriveTray>,
    auth_tx: &UnboundedSender<(bool, Option<String>)>,
    cmd: TrayCommand,
) {
    match cmd {
        TrayCommand::OpenSettings => {
            log_write(
                &state.config.lock().unwrap(),
                Level::Info,
                "Tray",
                "Opening settings",
                false,
            );
            tokio::task::spawn_blocking(launch_settings_ui);
        }
        TrayCommand::SyncNow => {
            let notify = { state.config.lock().unwrap().notifications_enabled };
            log_write(
                &state.config.lock().unwrap(),
                Level::Info,
                "Tray",
                "Sync now requested from tray",
                false,
            );
            let res = trigger_sync(state).await;
            if notify && res == "started" {
                notify_desktop("Google Drive", &t("tray.notify_sync_started"));
            }
        }
        TrayCommand::TogglePause => {
            let next_paused = !state.is_paused();
            toggle_paused(state, next_paused).await;
            let msg = if next_paused {
                t("tray.sync_paused")
            } else {
                t("tray.sync_resumed")
            };
            log_write(
                &state.config.lock().unwrap(),
                Level::Info,
                "Tray",
                &msg,
                false,
            );
        }
        TrayCommand::OpenFolder => {
            let path = { state.config.lock().unwrap().sync_dir.clone() };
            let target = if path.is_empty() {
                crate::constants::sync_dir_default()
                    .to_string_lossy()
                    .to_string()
            } else {
                path
            };
            open_with_xdg(&target);
        }
        TrayCommand::OpenBrowser => open_with_xdg("https://drive.google.com"),
        TrayCommand::ManageAccount => open_with_xdg("https://myaccount.google.com"),
        TrayCommand::SignIn => {
            handle.update(|tray| tray.auth_busy = true).await;
            notify_desktop("Google Drive", &t("tray.notify_opening_browser"));
            let tx = auth_tx.clone();
            let cfg = state.config.lock().unwrap().clone();
            tokio::task::spawn_blocking(move || {
                let ok = rclone_sign_in();
                let msg = if ok {
                    t("tray.notify_signin_ok")
                } else {
                    t("tray.notify_signin_fail")
                };
                log_write(&cfg, Level::Info, "Tray", &msg, false);
                notify_desktop("Google Drive", &msg);
                let email = if ok { rclone_user_email() } else { None };
                let _ = tx.send((ok, email));
            });
        }
        TrayCommand::SignOut => {
            handle.update(|tray| tray.auth_busy = true).await;
            let tx = auth_tx.clone();
            let cfg = state.config.lock().unwrap().clone();
            tokio::task::spawn_blocking(move || {
                let ok = rclone_sign_out();
                let msg = if ok {
                    t("tray.notify_signout_ok")
                } else {
                    t("tray.notify_signout_fail")
                };
                log_write(&cfg, Level::Info, "Tray", &msg, false);
                notify_desktop("Google Drive", &msg);
                let signed_in = !ok && rclone_is_authorized();
                let email = if signed_in { rclone_user_email() } else { None };
                let _ = tx.send((signed_in, email));
            });
        }
        TrayCommand::Quit => {
            log_write(
                &state.config.lock().unwrap(),
                Level::Info,
                "Tray",
                "quit requested from tray",
                false,
            );
            state.request_quit();
        }
    }
}

fn spawn_auth_refresh(tx: UnboundedSender<(bool, Option<String>)>) {
    tokio::task::spawn_blocking(move || {
        let signed_in = rclone_is_authorized();
        let email = if signed_in { rclone_user_email() } else { None };
        let _ = tx.send((signed_in, email));
    });
}

fn launch_settings_ui() {
    let env = graphical_env();
    for args in [
        vec!["action", UI_APP_ID, "go-settings"],
        vec!["activate", UI_APP_ID],
    ] {
        if let Ok(status) = Command::new("gapplication")
            .args(&args)
            .envs(&env)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            if status.success() {
                return;
            }
        }
    }

    if let Some(bin) = find_ui_binary(
        std::env::var_os("GDRIVE_UI_BIN")
            .map(PathBuf::from)
            .as_deref(),
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
    ) {
        let _ = Command::new(bin)
            .arg("--settings")
            .envs(env)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Resolves the flat `icons/` directory from the source tree, packaged
/// `/usr/share/gdrive/icons`, or per-user XDG data directory, returning an empty
/// string only when no local bundle is found.
pub fn resolve_icon_theme_path(exe: Option<&Path>, cwd: &Path) -> String {
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve_icon_theme_path_with_env(
        exe,
        cwd,
        xdg_data_home.as_deref(),
        home.as_deref(),
        &[Path::new("/usr/share/gdrive/icons")],
    )
}

/// Resolves the flat `icons/` directory using explicit environment paths for
/// deterministic testing.
pub fn resolve_icon_theme_path_with_env(
    exe: Option<&Path>,
    cwd: &Path,
    xdg_data_home: Option<&Path>,
    home: Option<&Path>,
    system_dirs: &[&Path],
) -> String {
    let mut candidates = Vec::new();
    if let Some(exe_path) = exe {
        if let Some(dir) = exe_path.parent() {
            candidates.push(dir.join("icons"));
            candidates.push(dir.join("../share/gdrive/icons"));
            candidates.push(dir.join("../../icons"));
            candidates.push(dir.join("../../../icons"));
        }
    }
    candidates.push(cwd.join("icons"));
    if let Some(data_home) = xdg_data_home.filter(|p| !p.as_os_str().is_empty()) {
        candidates.push(data_home.join("gdrive/icons"));
    }
    if let Some(home_dir) = home.filter(|p| !p.as_os_str().is_empty()) {
        candidates.push(home_dir.join(".local/share/gdrive/icons"));
    }
    for dir in system_dirs {
        candidates.push(dir.to_path_buf());
    }

    for cand in candidates {
        if cand.join("gdrive-status-symbolic.svg").exists() {
            if let Ok(canon) = std::fs::canonicalize(&cand) {
                return canon.to_string_lossy().to_string();
            }
            return cand.to_string_lossy().to_string();
        }
    }
    String::new()
}

/// Locates the `gdrive-ui` executable across overrides, sibling build outputs,
/// per-user installs, and system packages.
pub fn find_ui_binary(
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
            candidates.push(dir.join("gdrive-ui"));
            candidates.push(dir.join("../../../gdrive-ui/target/release/gdrive-ui"));
            candidates.push(dir.join("../../../gdrive-ui/target/debug/gdrive-ui"));
        }
    }
    if let Some(h) = home {
        candidates.push(h.join(".local/bin/gdrive-ui"));
        candidates.push(h.join(".local/bin/gdrive"));
    }
    candidates.push(PathBuf::from("/usr/bin/gdrive-ui"));
    candidates.push(PathBuf::from("/usr/bin/gdrive"));

    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn tray_icon_name_tracks_sync_status_and_frames() {
        let state = SharedState::new(Config::default());
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut tray = GdriveTray::from_state(&state, tx);

        assert_eq!(tray.active_icon_name(), "google-drive");
        assert_eq!(ksni::Tray::icon_name(&tray), "google-drive");

        tray.sync_status = SyncStatus::Paused;
        assert_eq!(tray.active_icon_name(), "gdrive-paused-symbolic");

        tray.sync_status = SyncStatus::Error;
        assert_eq!(tray.active_icon_name(), "gdrive-error-symbolic");
        assert_eq!(ksni::Tray::status(&tray), Status::NeedsAttention);
        assert_eq!(
            ksni::Tray::attention_icon_name(&tray),
            "gdrive-error-symbolic"
        );

        tray.sync_status = SyncStatus::Syncing;
        tray.frame = 5;
        assert_eq!(tray.active_icon_name(), "gdrive-syncing-frame-5");

        tray.frame = 99;
        assert_eq!(tray.active_icon_name(), "gdrive-syncing-frame-8");
    }

    #[test]
    fn tray_menu_toggles_sign_in_and_pause_labels() {
        crate::i18n::set_language("es");
        let state = SharedState::new(Config {
            paused: true,
            ..Config::default()
        });
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut tray = GdriveTray::from_state(&state, tx);
        assert_eq!(tray.active_icon_name(), "gdrive-paused-symbolic");

        let menu_unauth = ksni::Tray::menu(&tray);
        assert!(matches!(
            &menu_unauth[2],
            MenuItem::Standard(item) if item.visible && item.label == "Iniciar sesión con Google"
        ));
        assert!(matches!(
            &menu_unauth[3],
            MenuItem::Standard(item) if !item.visible
        ));

        tray.signed_in = true;
        tray.email = Some("user@example.com".into());
        let menu_auth = ksni::Tray::menu(&tray);
        assert!(matches!(
            &menu_auth[1],
            MenuItem::Standard(item) if item.visible && item.label == "👤 user@example.com"
        ));
        assert!(matches!(
            &menu_auth[7],
            MenuItem::Standard(item) if item.label == "Reanudar"
        ));
    }

    #[test]
    fn resolve_icon_theme_path_finds_repo_xdg_and_home_icons() {
        let tmp = tempfile::TempDir::new().unwrap();
        assert_eq!(
            resolve_icon_theme_path_with_env(None, tmp.path(), None, None, &[]),
            ""
        );

        let home_dir = tmp.path().join("home");
        let user_icons = home_dir.join(".local/share/gdrive/icons");
        std::fs::create_dir_all(&user_icons).unwrap();
        std::fs::write(user_icons.join("gdrive-status-symbolic.svg"), "<svg/>").unwrap();
        let from_home =
            resolve_icon_theme_path_with_env(None, tmp.path(), None, Some(&home_dir), &[]);
        assert_eq!(
            PathBuf::from(&from_home),
            std::fs::canonicalize(&user_icons).unwrap()
        );

        let xdg_dir = tmp.path().join("xdg");
        let xdg_icons = xdg_dir.join("gdrive/icons");
        std::fs::create_dir_all(&xdg_icons).unwrap();
        std::fs::write(xdg_icons.join("gdrive-status-symbolic.svg"), "<svg/>").unwrap();
        let from_xdg = resolve_icon_theme_path_with_env(
            None,
            tmp.path(),
            Some(&xdg_dir),
            Some(&home_dir),
            &[],
        );
        assert_eq!(
            PathBuf::from(&from_xdg),
            std::fs::canonicalize(&xdg_icons).unwrap()
        );

        let repo_icons = tmp.path().join("icons");
        std::fs::create_dir_all(&repo_icons).unwrap();
        std::fs::write(repo_icons.join("gdrive-status-symbolic.svg"), "<svg/>").unwrap();
        let from_repo = resolve_icon_theme_path_with_env(
            None,
            tmp.path(),
            Some(&xdg_dir),
            Some(&home_dir),
            &[],
        );
        assert_eq!(
            PathBuf::from(&from_repo),
            std::fs::canonicalize(&repo_icons).unwrap()
        );
    }

    #[test]
    fn resolve_icon_theme_path_finds_appdir_share_layout() {
        let tmp = tempfile::TempDir::new().unwrap();
        let fake_exe = tmp.path().join("usr/bin/gdrive-daemon");
        std::fs::create_dir_all(fake_exe.parent().unwrap()).unwrap();
        let appdir_icons = tmp.path().join("usr/share/gdrive/icons");
        std::fs::create_dir_all(&appdir_icons).unwrap();
        std::fs::write(appdir_icons.join("gdrive-status-symbolic.svg"), "<svg/>").unwrap();

        let resolved =
            resolve_icon_theme_path_with_env(Some(&fake_exe), tmp.path(), None, None, &[]);
        assert_eq!(
            PathBuf::from(resolved),
            std::fs::canonicalize(&appdir_icons).unwrap()
        );
    }

    #[test]
    fn find_ui_binary_prefers_override_and_sibling() {
        let tmp = tempfile::TempDir::new().unwrap();
        let sibling = tmp.path().join("gdrive-ui");
        std::fs::write(&sibling, "bin").unwrap();
        let fake_exe = tmp.path().join("gdrive-daemon");
        assert_eq!(find_ui_binary(None, Some(&fake_exe), None), Some(sibling));

        let override_bin = tmp.path().join("custom-ui");
        std::fs::write(&override_bin, "bin").unwrap();
        assert_eq!(
            find_ui_binary(Some(&override_bin), Some(&fake_exe), None),
            Some(override_bin)
        );
    }
}

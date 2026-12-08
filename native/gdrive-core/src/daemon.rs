//! GDrive's D-Bus daemon (Phase 2).
//!
//! Exposes the engine (`SyncEngine`) to the Python GTK4 UI over D-Bus. Serves the
//! bus name `com.gdrive.Client` (compatible with the current tray icon, which
//! runs `gapplication action com.gdrive.Client <name>` via `org.gtk.Actions`).
//!
//! Main interface (for the UI): `com.gdrive.Daemon1`
//!   - `SyncNow() -> s`
//!   - `Pause()`, `Resume()`
//!   - `GetStatus() -> a{ss}`   (map: status, paused, version, ...)
//!   - `Quit()`
//!   - `StatusChanged(s status, b paused)` signal
//!
//! The sync runs in `tokio::task::spawn_blocking` (rclone is a blocking
//! subprocess), so the reactor never blocks.

//! The `zbus` `#[interface]` macro generates the D-Bus interfaces' "glue" as
//! public items without documentation, triggering false positives from
//! `missing_docs` on code that is not ours. The real documentation of
//! each method lives in its `///` comments (which zbus uses for the interface
//! XML). The lint is disabled here, not crate-wide.
#![allow(missing_docs)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Local;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::interface;
use zbus::zvariant::OwnedValue;

use crate::config::{load_config_or_default, save_config, Config, SyncPair};
use crate::constants::{APP_ID, APP_VERSION};
use crate::logging::{format_size, log_write, Level};
use crate::rclone::{is_error_line, is_file_action_line};
use crate::sync::{interval_seconds, SyncEngine, SyncStatus};
use crate::watcher::DirWatcher;

/// Shared state: reactor ↔ sync thread.
#[derive(Debug)]
pub struct SharedState {
    /// Current configuration (mutex-protected for multi-threaded access).
    pub config: Mutex<Config>,
    /// Current synchronization status.
    pub status: Mutex<SyncStatus>,
    /// `true` while a sync is in progress. `Arc` to share it, cloned, with
    /// the change watcher (which discards events during a sync).
    pub syncing: Arc<AtomicBool>,
    /// `true` when daemon shutdown has been requested.
    pub quit_requested: AtomicBool,
    /// Current progress `(transferred, total)` of the in-flight sync.
    pub progress: Mutex<(u64, u64)>,
    /// Current (formatted) speed of the in-flight sync.
    pub speed: Mutex<String>,
    /// Count of files transferred/mutated in the current or last sync.
    pub files_synced: AtomicU64,
    /// Count of errors observed in the current or last sync.
    pub errors: AtomicU64,
    /// Active D-Bus server connection owning `com.gdrive.Client` so background
    /// tasks emit signals from the actual bus name owner.
    pub conn: Mutex<Option<zbus::Connection>>,
}

impl SharedState {
    /// Creates a shared state with the given config and initial status
    /// (`Paused` if `config.paused` is `true`, otherwise `Idle`).
    pub fn new(config: Config) -> Arc<Self> {
        let initial_status = if config.paused {
            SyncStatus::Paused
        } else {
            SyncStatus::Idle
        };
        Arc::new(SharedState {
            config: Mutex::new(config),
            status: Mutex::new(initial_status),
            syncing: Arc::new(AtomicBool::new(false)),
            quit_requested: AtomicBool::new(false),
            progress: Mutex::new((0, 0)),
            speed: Mutex::new(String::new()),
            files_synced: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            conn: Mutex::new(None),
        })
    }

    /// Returns the current synchronization status.
    pub fn current_status(&self) -> SyncStatus {
        *self.status.lock().unwrap()
    }

    /// `true` if synchronization is paused according to the config.
    pub fn is_paused(&self) -> bool {
        self.config.lock().unwrap().paused
    }

    /// Requests daemon termination (sets `quit_requested` to `true`).
    pub fn request_quit(&self) {
        self.quit_requested.store(true, Ordering::SeqCst);
    }
}

/// Main rich interface of the daemon.
pub struct Daemon {
    state: Arc<SharedState>,
}

// zbus generates the interface methods' documentation from each method's `///`
// comments, so `missing_docs` would raise false positives over the code
// expanded by the `#[interface]` macro.
#[interface(name = "com.gdrive.Daemon1")]
impl Daemon {
    /// Starts a manual synchronization. Returns a result message.
    async fn sync_now(
        &mut self,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> String {
        run_sync(&self.state, &emitter).await
    }

    /// Pauses synchronization (persists `paused=true`).
    async fn pause(
        &mut self,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        set_paused(&self.state, true, &emitter).await;
    }

    /// Resumes synchronization (persists `paused=false`).
    async fn resume(
        &mut self,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        set_paused(&self.state, false, &emitter).await;
    }

    /// Returns the current status as `a{ss}`.
    async fn get_status(&mut self) -> HashMap<String, String> {
        let cfg = self.state.config.lock().unwrap();
        let status = self.state.current_status();
        let (tr, to) = *self.state.progress.lock().unwrap();
        let speed = self.state.speed.lock().unwrap().clone();
        let mut m = HashMap::new();
        m.insert("status".into(), status.as_str().to_string());
        m.insert("paused".into(), cfg.paused.to_string());
        m.insert("version".into(), APP_VERSION.to_string());
        m.insert("last_sync".into(), cfg.last_sync.clone());
        m.insert("last_sync_ok".into(), cfg.last_sync_ok.to_string());
        m.insert(
            "files_synced".into(),
            self.state.files_synced.load(Ordering::SeqCst).to_string(),
        );
        m.insert(
            "errors".into(),
            self.state.errors.load(Ordering::SeqCst).to_string(),
        );
        m.insert("transferred".into(), tr.to_string());
        m.insert("total".into(), to.to_string());
        m.insert("speed".into(), speed);
        m
    }

    /// Updates the configuration from an `a{ss}` (e.g. `sync_dir`, language).
    /// Returns `true` if there were persisted changes.
    async fn update_config(&mut self, changes: HashMap<String, String>) -> bool {
        let mut cfg = self.state.config.lock().unwrap();
        let mut changed = false;
        for (k, v) in changes {
            if apply_config_field(&mut cfg, &k, &v) {
                changed = true;
            }
        }
        if changed {
            let _ = save_config(&cfg);
        }
        changed
    }

    /// Requests the daemon to quit (the binary observes `quit_requested`).
    async fn quit(&mut self) {
        self.state.request_quit();
        log_write(
            &self.state.config.lock().unwrap(),
            Level::Info,
            "Daemon",
            "quit requested",
            false,
        );
    }

    /// Signal emitted when the synchronization status changes.
    #[zbus(signal)]
    async fn status_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        status: &str,
        paused: bool,
    ) -> zbus::Result<()>;

    /// Signal emitted for each rclone progress line: `(text, transferred, total)`.
    #[zbus(signal)]
    async fn progress(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        text: &str,
        transferred: u64,
        total: u64,
    ) -> zbus::Result<()>;

    /// Signal emitted when the transfer speed changes.
    #[zbus(signal)]
    async fn speed_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        speed: &str,
    ) -> zbus::Result<()>;

    /// Signal emitted when a sync finishes: `(ok, message)`.
    #[zbus(signal)]
    async fn sync_finished(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        ok: bool,
        message: &str,
    ) -> zbus::Result<()>;

    /// Returns the current progress `(transferred, total, speed)` as `(ttt)`.
    async fn get_progress(&mut self) -> (u64, u64, String) {
        let p = *self.state.progress.lock().unwrap();
        let s = self.state.speed.lock().unwrap().clone();
        (p.0, p.1, s)
    }
}

/// Implements `org.gtk.Actions` for compatibility with `gapplication action`.
/// Exposed at the same path `/com/gdrive/Client`.
pub struct GtkActions {
    state: Arc<SharedState>,
}

#[interface(name = "org.gtk.Actions")]
impl GtkActions {
    /// `List`: action names.
    async fn list(&self) -> Vec<String> {
        action_names()
    }

    /// `Activate`: invoked by GTK's ActionMap.
    async fn activate(
        &mut self,
        action_name: &str,
        _parameter: Vec<OwnedValue>,
        _platform_data: HashMap<String, OwnedValue>,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        dispatch_action(&self.state, action_name, &emitter).await;
    }
}

/// Implements `org.freedesktop.Application`, which is what
/// `gapplication action <app-id> <name>` actually invokes (via `ActivateAction`).
pub struct FdoApplication {
    state: Arc<SharedState>,
}

#[interface(name = "org.freedesktop.Application")]
impl FdoApplication {
    /// `Activate`: opens/activates the app (no-op: the daemon is already active).
    async fn activate(&mut self) {}

    /// `Open`: no-op (we don't handle URIs/file-schemes for now).
    async fn open(&mut self, _uris: Vec<String>, _platform_data: HashMap<String, OwnedValue>) {}

    /// `ActivateAction`: what triggers `gapplication action com.gdrive.Client <name>`.
    async fn activate_action(
        &mut self,
        action_name: &str,
        _parameter: Vec<OwnedValue>,
        _platform_data: HashMap<String, OwnedValue>,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        dispatch_action(&self.state, action_name, &emitter).await;
    }
}

/// Exposed action names (shared between `org.gtk.Actions.List` and docs).
fn action_names() -> Vec<String> {
    vec!["sync-now".into(), "pause".into(), "quit".into()]
}

/// Dispatches an action by name, shared between `org.gtk.Actions` and
/// `org.freedesktop.Application`.
async fn dispatch_action(
    state: &Arc<SharedState>,
    action_name: &str,
    emitter: &zbus::object_server::SignalEmitter<'_>,
) {
    match action_name {
        "sync-now" => {
            run_sync(state, emitter).await;
        }
        "pause" => set_paused(state, true, emitter).await,
        "quit" => {
            state.request_quit();
        }
        _ => {}
    }
}

/// Applies a configuration field from a stringified `(key, value)`.
fn apply_config_field(cfg: &mut Config, key: &str, value: &str) -> bool {
    match key {
        "sync_dir" => {
            cfg.sync_dir = value.to_string();
            true
        }
        "sync_interval" => {
            cfg.sync_interval = value.to_string();
            true
        }
        "watch_changes" => {
            if let Ok(b) = value.parse::<bool>() {
                let c = cfg.watch_changes != b;
                cfg.watch_changes = b;
                c
            } else {
                false
            }
        }
        "bandwidth_limit" => {
            cfg.bandwidth_limit = value.to_string();
            true
        }
        "download_limit" => {
            cfg.download_limit = value.to_string();
            true
        }
        "upload_limit" => {
            cfg.upload_limit = value.to_string();
            true
        }
        "sync_mode" => {
            cfg.sync_mode = value.to_string();
            true
        }
        "proxy_url" => {
            cfg.proxy_url = value.to_string();
            true
        }
        "log_level" => {
            cfg.log_level = value.to_string();
            true
        }
        "conflict_action" => {
            cfg.conflict_action = value.to_string();
            true
        }
        "language" => {
            let c = cfg.language != value;
            cfg.language = value.to_string();
            crate::i18n::set_language(value);
            c
        }
        "notifications_enabled" => parse_bool_field(&mut cfg.notifications_enabled, value),
        "proxy_enabled" => parse_bool_field(&mut cfg.proxy_enabled, value),
        "remove_empty_dirs" => parse_bool_field(&mut cfg.remove_empty_dirs, value),
        "logging_enabled" => parse_bool_field(&mut cfg.logging_enabled, value),
        "log_rotate" => parse_bool_field(&mut cfg.log_rotate, value),
        "log_max_size_mb" => {
            if let Ok(n) = value.parse::<u64>() {
                let c = cfg.log_max_size_mb != n;
                cfg.log_max_size_mb = n;
                c
            } else {
                false
            }
        }
        "log_max_files" => {
            if let Ok(n) = value.parse::<u32>() {
                let c = cfg.log_max_files != n;
                cfg.log_max_files = n;
                c
            } else {
                false
            }
        }
        "paused" => parse_bool_field(&mut cfg.paused, value),
        "skip_hidden" => parse_bool_field(&mut cfg.skip_hidden, value),
        "store_metadata" => parse_bool_field(&mut cfg.store_metadata, value),
        "num_threads" => {
            if let Ok(n) = value.parse::<u32>() {
                let c = cfg.num_threads != n;
                cfg.num_threads = n;
                c
            } else {
                false
            }
        }
        "sync_pairs" => {
            if let Ok(pairs) = serde_json::from_str::<Vec<SyncPair>>(value) {
                let c = cfg.sync_pairs != pairs;
                cfg.sync_pairs = pairs;
                c
            } else {
                false
            }
        }
        "selected_folders" => {
            if let Ok(folders) = serde_json::from_str::<Vec<String>>(value) {
                let c = cfg.selected_folders != folders;
                cfg.selected_folders = folders;
                c
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Runs the sync on a blocking thread in a **decoupled** way: returns
/// immediately (so as not to block the D-Bus call) and emits `StatusChanged`
/// when it ends. Returns an acceptance message ("started"/"already_syncing").
async fn run_sync(
    state: &Arc<SharedState>,
    emitter: &zbus::object_server::SignalEmitter<'_>,
) -> String {
    if state.syncing.swap(true, Ordering::SeqCst) {
        return "already_syncing".to_string();
    }

    set_status(state, SyncStatus::Syncing, emitter).await;

    let engine = { SyncEngine::new(state.config.lock().unwrap().clone()) };
    let state_clone = state.clone();

    // Reuse the server's own D-Bus connection (the owner of `com.gdrive.Client`).
    // Opening a fresh `Connection::session()` gave a different unique bus name,
    // so D-Bus dropped every Progress/SpeedChanged/SyncFinished signal for
    // clients subscribed to `com.gdrive.Client`.
    let conn_for_signals = Some(emitter.connection().clone());

    // Decouple: launch the sync in background and respond now.
    tokio::task::spawn(async move {
        // Reset progress/speed/counters at startup.
        {
            *state_clone.progress.lock().unwrap() = (0, 0);
            state_clone.speed.lock().unwrap().clear();
            state_clone.files_synced.store(0, Ordering::SeqCst);
            state_clone.errors.store(0, Ordering::SeqCst);
        }

        // Forwarding task: watches the shared state and emits D-Bus signals
        // while the sync is in progress (blocking thread + separate reactor).
        let state_poll = state_clone.clone();
        let conn_progress = conn_for_signals.clone();
        tokio::task::spawn(async move {
            let mut last_txt = String::new();
            let mut last_speed = String::new();
            loop {
                if !state_poll.syncing.load(Ordering::SeqCst) {
                    break;
                }
                let (tr, to) = *state_poll.progress.lock().unwrap();
                let speed = state_poll.speed.lock().unwrap().clone();
                if let Some(conn) = &conn_progress {
                    let path = daemon_object_path();
                    if let Ok(emitter) = zbus::object_server::SignalEmitter::new(conn, path) {
                        if tr > 0 || to > 0 {
                            let txt = format!(
                                "{} / {}",
                                format_size(tr.min(i64::MAX as u64) as i64),
                                format_size(to.min(i64::MAX as u64) as i64)
                            );
                            if txt != last_txt {
                                let _ = emitter.progress(&txt, tr, to).await;
                                last_txt = txt;
                            }
                        }
                        let spd: &str = if speed.is_empty() {
                            "—"
                        } else {
                            speed.as_str()
                        };
                        if spd != last_speed {
                            let _ = emitter.speed_changed(spd).await;
                            last_speed = spd.to_string();
                        }
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            }
        });

        let state_hook = state_clone.clone();
        let result = tokio::task::spawn_blocking(move || {
            engine.run_with_callback(|line, transferred, total, speed| {
                let mut p = state_hook.progress.lock().unwrap();
                *p = (transferred, total);
                let mut s = state_hook.speed.lock().unwrap();
                if let Some(sp) = speed {
                    *s = sp.to_string();
                }
                if is_file_action_line(line) {
                    state_hook.files_synced.fetch_add(1, Ordering::SeqCst);
                }
                if is_error_line(line) {
                    state_hook.errors.fetch_add(1, Ordering::SeqCst);
                }
            })
        })
        .await;

        let mut ok = false;
        let now_str = Local::now().format("%d/%m/%Y %H:%M").to_string();
        let message = match result {
            Ok(Ok(o)) => {
                ok = o.ok;
                {
                    let mut cfg = state_clone.config.lock().unwrap();
                    cfg.last_sync = now_str;
                    cfg.last_sync_ok = o.ok;
                    let _ = save_config(&cfg);
                }
                o.message
            }
            Ok(Err(e)) => {
                state_clone.errors.fetch_add(1, Ordering::SeqCst);
                {
                    let mut cfg = state_clone.config.lock().unwrap();
                    cfg.last_sync = now_str;
                    cfg.last_sync_ok = false;
                    let _ = save_config(&cfg);
                }
                set_status_nosignal(&state_clone, SyncStatus::Error);
                log_write(
                    &state_clone.config.lock().unwrap(),
                    Level::Error,
                    "Daemon",
                    &e.message(),
                    true,
                );
                e.message()
            }
            Err(e) => {
                state_clone.errors.fetch_add(1, Ordering::SeqCst);
                set_status_nosignal(&state_clone, SyncStatus::Error);
                format!("join error: {e}")
            }
        };

        state_clone.syncing.store(false, Ordering::SeqCst);

        let paused = state_clone.is_paused();
        let final_status = if paused {
            SyncStatus::Paused
        } else if !ok {
            SyncStatus::Error
        } else {
            SyncStatus::Idle
        };

        // Emit the end-of-sync signals.
        if let Some(conn) = &conn_for_signals {
            let path = daemon_object_path();
            if let Ok(emitter) = zbus::object_server::SignalEmitter::new(conn, path) {
                let _ = emitter.status_changed(final_status.as_str(), paused).await;
                let _ = emitter.sync_finished(ok, &message).await;
                let _ = emitter.speed_changed("—").await;
            }
        }

        set_status_nosignal(&state_clone, final_status);
        log_write(
            &state_clone.config.lock().unwrap(),
            Level::Info,
            "Daemon",
            &format!("sync finished: {message}"),
            true,
        );
    });

    "started".to_string()
}

/// Updates the status **without** emitting a signal (for use inside detached tasks).
fn set_status_nosignal(state: &Arc<SharedState>, status: SyncStatus) {
    let mut s = state.status.lock().unwrap();
    *s = status;
}

/// Updates the status + emits `StatusChanged`.
async fn set_status(
    state: &Arc<SharedState>,
    status: SyncStatus,
    emitter: &zbus::object_server::SignalEmitter<'_>,
) {
    set_status_nosignal(state, status);
    let paused = state.is_paused();
    let _ = emitter.status_changed(status.as_str(), paused).await;
}

async fn set_paused(
    state: &Arc<SharedState>,
    paused: bool,
    emitter: &zbus::object_server::SignalEmitter<'_>,
) {
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.paused = paused;
        let _ = save_config(&cfg);
    }
    log_write(
        &state.config.lock().unwrap(),
        Level::Info,
        "Daemon",
        if paused { "paused" } else { "resumed" },
        true,
    );
    let new_status = if paused {
        SyncStatus::Paused
    } else {
        SyncStatus::Idle
    };
    set_status(state, new_status, emitter).await;
}

/// Builds the connection and serves the interfaces. Returns the connection (keeping
/// it alive keeps the service active).
pub async fn build_server(state: Arc<SharedState>) -> zbus::Result<zbus::Connection> {
    let daemon = Daemon {
        state: state.clone(),
    };
    let actions = GtkActions {
        state: state.clone(),
    };
    let fdo_app = FdoApplication {
        state: state.clone(),
    };

    let conn = zbus::connection::Builder::session()?
        .serve_at("/com/gdrive/Client", daemon)?
        .serve_at("/com/gdrive/Client", actions)?
        .serve_at("/com/gdrive/Client", fdo_app)?
        .build()
        .await?;

    // The name is requested **without queueing** (`DoNotQueue`), instead of via
    // `Builder::name()`: that variant queues the request, so a second
    // `gdrive-daemon` stayed alive without serving the bus but with its sync
    // scheduler and its watcher still active. Two engines running bisync over the
    // same pair is exactly what corrupted the listings.
    let reply = conn
        .request_name_with_flags(APP_ID, RequestNameFlags::DoNotQueue.into())
        .await?;
    if !matches!(reply, RequestNameReply::PrimaryOwner) {
        return Err(zbus::Error::NameTaken);
    }

    *state.conn.lock().unwrap() = Some(conn.clone());

    log_write(
        &load_config_or_default(),
        Level::Info,
        "Daemon",
        &format!("serving {APP_ID} at /com/gdrive/Client (v{APP_VERSION})"),
        false,
    );

    Ok(conn)
}

/// Service name and path (for tests/documentation).
pub fn service_details() -> (&'static str, &'static str) {
    (APP_ID, "/com/gdrive/Client")
}

/// The service's [`ObjectPath`], validated once. The literal is static and
/// known, so `expect` never fails in practice (avoids repeating
/// `try_from(...).unwrap()` at each signal-emission point).
fn daemon_object_path() -> zbus::zvariant::ObjectPath<'static> {
    use zbus::zvariant::ObjectPath;
    ObjectPath::try_from("/com/gdrive/Client").expect("static D-Bus path must be valid")
}

/// Starts the periodic sync scheduler in the background.
///
/// Respects the explicit-control rule: **only** auto-sync if
/// `sync_interval` is set to a value other than `manual` and the sync is
/// not paused. If a sync is in progress, the tick is skipped
/// (never overlaps two syncs).
pub fn spawn_periodic_scheduler(state: Arc<SharedState>) {
    tokio::spawn(async move {
        loop {
            if state.quit_requested.load(Ordering::SeqCst) {
                break;
            }

            let (interval, paused) = {
                let cfg = state.config.lock().unwrap();
                (interval_seconds(&cfg.sync_interval), cfg.paused)
            };

            if let Some(secs) = interval {
                if !paused && !state.syncing.load(Ordering::SeqCst) {
                    // Reuse the server's bus connection so emitted signals come
                    // from the owner of `com.gdrive.Client`.
                    let conn = state.conn.lock().unwrap().clone();
                    if let Some(conn) = conn {
                        let path = daemon_object_path();
                        if let Ok(emitter) = zbus::object_server::SignalEmitter::new(&conn, path) {
                            let _ = run_sync(&state, &emitter).await;
                        }
                    }
                }
                // Sleep the full interval between ticks.
                tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
            } else {
                // `manual`: re-evaluate every 30s in case the config changes.
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            }
        }
    });
}

/// Starts real-time change detection across `sync_dir` and all enabled `sync_pairs`.
///
/// Only acts if `config.watch_changes` is enabled (disabled by default,
/// respecting the user's explicit control). Creates a [`DirWatcher`] for each
/// active local folder and, after debouncing, triggers a sync reusing
/// [`run_sync`].
///
/// The task is **reactive**: it re-evaluates `watch_changes`, `sync_dir` and
/// `sync_pairs` every few seconds, so changes from the UI take effect without
/// restarting the daemon. Watchers discard events while a sync is in progress
/// (avoids the feedback loop), using `state.syncing`.
pub fn spawn_change_watcher(state: Arc<SharedState>) {
    tokio::spawn(async move {
        let mut watchers: Vec<(std::path::PathBuf, std::sync::mpsc::Receiver<()>)> = Vec::new();
        let mut watched_dirs: Vec<std::path::PathBuf> = Vec::new();

        loop {
            if state.quit_requested.load(Ordering::SeqCst) {
                break;
            }

            let (watch, desired_dirs) = {
                let cfg = state.config.lock().unwrap();
                let mut dirs = Vec::new();
                if !cfg.sync_dir.is_empty() {
                    dirs.push(std::path::PathBuf::from(&cfg.sync_dir));
                }
                for pair in &cfg.sync_pairs {
                    let local = pair.local_path.trim();
                    if pair.enabled && !local.is_empty() {
                        let p = std::path::PathBuf::from(local);
                        if !dirs.contains(&p) {
                            dirs.push(p);
                        }
                    }
                }
                (cfg.watch_changes, dirs)
            };

            if !watch {
                if !watchers.is_empty() {
                    watchers.clear();
                    watched_dirs.clear();
                }
            } else if watched_dirs != desired_dirs {
                watchers.clear();
                watched_dirs.clear();
                for path in desired_dirs {
                    if let Ok(rx) = start_watcher(&state, &path) {
                        watched_dirs.push(path.clone());
                        watchers.push((path, rx));
                    }
                }
            }

            if watchers.is_empty() {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                continue;
            }

            let mut triggered = false;
            let mut disconnected = false;
            for (_, rx) in &watchers {
                match rx.try_recv() {
                    Ok(()) => triggered = true,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => disconnected = true,
                }
            }
            if disconnected {
                watchers.clear();
                watched_dirs.clear();
            }
            if triggered && !state.is_paused() && !state.syncing.load(Ordering::SeqCst) {
                trigger_sync_from_watcher(&state).await;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
}

/// Creates and starts a [`DirWatcher`] on `path`, recording the result.
fn start_watcher(
    state: &Arc<SharedState>,
    path: &std::path::Path,
) -> Result<std::sync::mpsc::Receiver<()>, ()> {
    if !path.exists() {
        log_write(
            &state.config.lock().unwrap(),
            Level::Error,
            "Watcher",
            &crate::i18n::t_args(
                "log.daemon.sync_dir_missing",
                &[&path.display().to_string()],
            ),
            false,
        );
        return Err(());
    }
    let rx = DirWatcher::new(path.to_path_buf(), state.syncing.clone())
        .spawn()
        .map_err(|e| {
            log_write(
                &state.config.lock().unwrap(),
                Level::Error,
                "Watcher",
                &crate::i18n::t_args("log.daemon.watcher_start_failed", &[&e.to_string()]),
                false,
            );
        })?;
    log_write(
        &state.config.lock().unwrap(),
        Level::Info,
        "Watcher",
        &crate::i18n::t_args("log.daemon.watching", &[&path.display().to_string()]),
        false,
    );
    Ok(rx)
}

/// Triggers a synchronization using the daemon's own bus connection so D-Bus
/// signals (`StatusChanged`, `Progress`, `SpeedChanged`, `SyncFinished`) are
/// emitted from the `com.gdrive.Client` owner.
pub async fn trigger_sync(state: &Arc<SharedState>) -> String {
    let conn = state.conn.lock().unwrap().clone();
    if let Some(conn) = conn {
        let path = daemon_object_path();
        if let Ok(emitter) = zbus::object_server::SignalEmitter::new(&conn, path) {
            return run_sync(state, &emitter).await;
        }
    }
    "no_bus".to_string()
}

/// Sets the paused state and emits `StatusChanged` on the daemon's bus
/// connection.
pub async fn toggle_paused(state: &Arc<SharedState>, paused: bool) {
    let conn = state.conn.lock().unwrap().clone();
    if let Some(conn) = conn {
        let path = daemon_object_path();
        if let Ok(emitter) = zbus::object_server::SignalEmitter::new(&conn, path) {
            set_paused(state, paused, &emitter).await;
            return;
        }
    }
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.paused = paused;
        let _ = save_config(&cfg);
    }
    set_status_nosignal(
        state,
        if paused {
            SyncStatus::Paused
        } else {
            SyncStatus::Idle
        },
    );
}

fn parse_bool_field(target: &mut bool, value: &str) -> bool {
    if let Ok(b) = value.parse::<bool>() {
        let changed = *target != b;
        *target = b;
        changed
    } else {
        false
    }
}

/// Triggers a sync from the watcher, rebuilding the D-Bus emitter on the
/// server's own connection.
async fn trigger_sync_from_watcher(state: &Arc<SharedState>) {
    let _ = trigger_sync(state).await;
}

use std::path::Path;

use gdrive_core::config::{Config, SyncPair};
use gdrive_core::rclone::{
    extract_oauth_url, is_error_line, is_file_action_line, parse_lsd_output,
};
use gdrive_core::sync::{normalize_remote_path, sibling_excludes, SyncEngine};

#[test]
fn normalize_remote_path_handles_bare_and_prefixed_subpaths() {
    assert_eq!(normalize_remote_path("gdrive:", "Photos"), "gdrive:Photos");
    assert_eq!(
        normalize_remote_path("gdrive:", "/Photos/"),
        "gdrive:Photos"
    );
    assert_eq!(
        normalize_remote_path("gdrive:", "gdrive:Music"),
        "gdrive:Music"
    );
    assert_eq!(
        normalize_remote_path("gdrive:", "gdrive:/Music/"),
        "gdrive:Music"
    );
    assert_eq!(normalize_remote_path("gdrive:", "gdrive:"), "gdrive:");
    assert_eq!(
        normalize_remote_path("gdrive:Root", "Sub"),
        "gdrive:Root/Sub"
    );
}

#[test]
fn sibling_excludes_excludes_child_subpaths_from_parent_remote() {
    let remotes = vec![
        "gdrive:".to_string(),
        "gdrive:Music".to_string(),
        "gdrive:Photos".to_string(),
        "other:Archive".to_string(),
    ];

    assert_eq!(
        sibling_excludes("gdrive:", &remotes),
        vec!["/Music/**".to_string(), "/Photos/**".to_string()]
    );
    assert!(sibling_excludes("gdrive:Music", &remotes).is_empty());
    assert!(sibling_excludes("other:Archive", &remotes).is_empty());
}

#[test]
fn sibling_excludes_handles_nested_parent_and_child() {
    let remotes = vec![
        "gdrive:Media".to_string(),
        "gdrive:Media/Photos".to_string(),
        "gdrive:Media2".to_string(),
    ];
    assert_eq!(
        sibling_excludes("gdrive:Media", &remotes),
        vec!["/Photos/**".to_string()]
    );
}

#[test]
fn effective_pairs_skips_disabled_and_incomplete_entries() {
    let cfg = Config {
        sync_dir: "/tmp/primary".into(),
        sync_pairs: vec![
            SyncPair {
                local_path: "/tmp/music".into(),
                remote_path: "Music".into(),
                enabled: true,
            },
            SyncPair {
                local_path: "/tmp/disabled".into(),
                remote_path: "Disabled".into(),
                enabled: false,
            },
            SyncPair {
                local_path: "".into(),
                remote_path: "EmptyLocal".into(),
                enabled: true,
            },
        ],
        ..Config::default()
    };

    let engine = SyncEngine::new(cfg);
    let pairs = engine.effective_pairs();
    assert_eq!(pairs.len(), 2);
    assert!(pairs[0].is_primary);
    assert_eq!(pairs[0].local_dir, Path::new("/tmp/primary"));
    assert!(!pairs[1].is_primary);
    assert_eq!(pairs[1].local_dir, Path::new("/tmp/music"));
    assert_eq!(pairs[1].remote, "gdrive:Music");
}

#[test]
fn build_cmd_adds_upload_limit_and_sibling_excludes_to_primary_only() {
    let cfg = Config {
        sync_dir: "/tmp/primary".into(),
        sync_mode: "selective".into(),
        selected_folders: vec!["Docs".into()],
        sync_pairs: vec![SyncPair {
            local_path: "/tmp/photos".into(),
            remote_path: "Photos".into(),
            enabled: true,
        }],
        ..Config::default()
    };

    let engine = SyncEngine::new(cfg);
    let pairs = engine.effective_pairs();
    let all_remotes: Vec<String> = pairs.iter().map(|p| p.remote.clone()).collect();

    let (primary_cmd, _) = engine.build_cmd_for_pair(&pairs[0], &all_remotes);
    assert!(primary_cmd.contains(&"--drive-stop-on-upload-limit".to_string()));
    assert!(primary_cmd
        .windows(2)
        .any(|w| w == ["--exclude", "/Photos/**"]));
    assert!(primary_cmd
        .windows(2)
        .any(|w| w == ["--include", "Docs/**"]));

    let (extra_cmd, _) = engine.build_cmd_for_pair(&pairs[1], &all_remotes);
    assert!(extra_cmd.contains(&"--drive-stop-on-upload-limit".to_string()));
    assert!(!extra_cmd
        .windows(2)
        .any(|w| w == ["--exclude", "/Photos/**"]));
    assert!(!extra_cmd.windows(2).any(|w| w == ["--include", "Docs/**"]));
}

#[test]
fn config_deserializes_legacy_json_without_sync_pairs() {
    let raw = r#"{"sync_dir": "/tmp/legacy", "sync_mode": "mirror"}"#;
    let cfg: Config = serde_json::from_str(raw).expect("legacy JSON should deserialize");
    assert_eq!(cfg.sync_dir, "/tmp/legacy");
    assert!(cfg.sync_pairs.is_empty());
}

#[test]
fn bisync_prefix_for_sanitizes_remote_subpath_and_local_path() {
    let prefix = SyncEngine::bisync_prefix_for("gdrive:Photos", Path::new("/data/Photos"));
    assert_eq!(prefix, "gdrive_Photos..data_Photos");
}

#[test]
fn parse_lsd_output_preserves_spaces_in_folder_names() {
    let out = "           0 2026-12-08 11:16:36        -1 Digitar\n\
               0 2026-08-03 16:04:11        -1 Google AI Studio\n\
               0 2026-12-08 11:44:56        -1 Imagenes\n";
    assert_eq!(
        parse_lsd_output(out),
        vec!["Digitar", "Google AI Studio", "Imagenes"]
    );
}

#[test]
fn rclone_line_classifiers_detect_file_actions_and_errors() {
    assert!(is_file_action_line(
        "2026/12/08 11:45:20 INFO  : photo.jpg: Copied (new)"
    ));
    assert!(is_file_action_line(
        "2026/12/08 11:45:21 INFO  : old.txt: Deleted"
    ));
    assert!(!is_file_action_line(
        "2026/12/08 11:45:22 INFO  : 10 MiB / 20 MiB, 50%, 1 MiB/s, ETA 10s"
    ));
    assert!(is_error_line(
        "2026/12/08 11:45:23 ERROR : photo.jpg: Failed to copy"
    ));
}

#[test]
fn extract_oauth_url_finds_local_rclone_callback() {
    let line =
        "2026/12/08 12:00:00 NOTICE: Please go to http://127.0.0.1:53682/auth?state=abc123xyz";
    assert_eq!(
        extract_oauth_url(line).as_deref(),
        Some("http://127.0.0.1:53682/auth?state=abc123xyz")
    );
    assert_eq!(extract_oauth_url("unrelated log line"), None);
}

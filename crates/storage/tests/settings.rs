use scanner_storage::{
    DataDir, PostgresSettings, Settings, StorageError, load_settings, save_settings,
};

#[test]
fn a_missing_file_gives_mymediascanners_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let s = load_settings(&tmp.path().join("settings.json")).unwrap();
    assert_eq!(
        (s.window_x, s.window_width, s.window_height),
        (None, 1200.0, 800.0)
    );
    assert_eq!(
        (
            s.theme_family.as_str(),
            s.theme_brightness.as_str(),
            s.text_scale_factor
        ),
        ("classic", "system", 1.0)
    );
    assert_eq!(
        (
            s.collection_view_mode.as_deref(),
            s.rip_view_mode.as_str(),
            s.master_detail_split_ratio
        ),
        (None, "grid", 0.45),
        "no view is chosen yet, so the app decides (MyMediaScanner starts with the grid)"
    );
    assert_eq!(
        (
            s.playback_speed,
            s.replay_gain_mode.as_str(),
            s.replay_gain_preamp_db,
            s.replay_gain_prevent_clipping
        ),
        (1.0, "off", 0.0, true)
    );
    assert_eq!(
        (
            s.click_detection_sensitivity.as_str(),
            s.gnudb_username.as_str()
        ),
        ("medium", "mymediascanner")
    );
    assert_eq!(s.postgres, None);
    assert_eq!(s.sync_pull_cursor_txid, None);
    assert_eq!(
        (
            s.tmdb_account_sync_enabled,
            s.tmdb_enrich_scans,
            s.tmdb_two_way_sync,
            s.tmdb_mirror_ownership,
            s.tmdb_remote_first_save_enabled
        ),
        (false, true, true, false, false)
    );
    assert_eq!(s.tmdb_conflict_policy, "preferLatestTimestamp");
    assert_eq!(s.detail_panel_width, None);
    assert!(
        !s.show_covers,
        "nothing is asked of another company's server until the user says so"
    );
    assert_eq!(PostgresSettings::default().port, 5432);
    assert!(
        PostgresSettings::default().require_tls && PostgresSettings::default().verify_certificate
    );
}

#[test]
fn settings_round_trip_and_carry_their_version() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    std::fs::create_dir_all(tmp.path()).unwrap();
    let s = Settings {
        window_x: Some(40.0),
        window_display: Some("37D8832A-2D66-02CA-B9F7-8F30A301B230".into()),
        collection_view_mode: Some("table".into()),
        text_scale_factor: 1.3,
        show_covers: true,
        detail_panel_width: Some(380.0),
        postgres: Some(PostgresSettings {
            host: "db.example.com".into(),
            database: "media".into(),
            username: "fixture".into(),
            ..Default::default()
        }),
        sync_pull_cursor_txid: Some(42),
        ..Default::default()
    };
    save_settings(&dir.settings(), &s).unwrap();
    assert_eq!(load_settings(&dir.settings()).unwrap(), s);
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.settings()).unwrap()).unwrap();
    assert_eq!(json["version"], 1);
    assert!(
        !std::fs::read_to_string(dir.settings())
            .unwrap()
            .contains("password"),
        "no secret fields"
    );
    assert!(!tmp.path().join("settings.json.tmp").exists());
}

#[test]
fn values_are_normalised_on_read_as_flutter_clamps_them() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.json");
    std::fs::write(&path, r#"{"version":1,"settings":{"text_scale_factor":3.0,"playback_speed":0.1,"replay_gain_preamp_db":-9,
        "replay_gain_mode":"loud","collection_view_mode":"carousel","click_detection_sensitivity":"extreme","gnudb_username":"","tmdb_conflict_policy":"coinToss",
        "saved_searches":[{"name":"Jazz","filter":{}}],"unknown_future_key":1}}"#).unwrap();
    let s = load_settings(&path).unwrap();
    assert_eq!(
        (
            s.text_scale_factor,
            s.playback_speed,
            s.replay_gain_preamp_db
        ),
        (1.6, 0.5, -6.0)
    );
    assert_eq!(
        (
            s.replay_gain_mode.as_str(),
            s.collection_view_mode.as_deref(),
            s.click_detection_sensitivity.as_str()
        ),
        ("off", None, "medium")
    );
    assert_eq!(
        s.gnudb_username, "mymediascanner",
        "an empty name means the default, as in Flutter"
    );
    assert_eq!(
        s.tmdb_conflict_policy, "preferLatestTimestamp",
        "TmdbConflictPolicy.fromName falls back to it"
    );
    assert_eq!(s.saved_searches.len(), 1);
}

#[test]
fn a_newer_or_damaged_file_is_refused_and_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.json");
    std::fs::write(&path, r#"{"version":2,"settings":{}}"#).unwrap();
    assert!(matches!(
        load_settings(&path),
        Err(StorageError::NewerSettings(2))
    ));
    std::fs::write(&path, "{ not json").unwrap();
    assert!(matches!(
        load_settings(&path),
        Err(StorageError::InvalidSettings(_))
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
}

#[test]
fn a_restore_leaves_settings_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path().join("data"));
    let db = dir.open().unwrap();
    let backup = tmp.path().join("b.sqlite");
    let b = backup.clone();
    db.call(move |c| scanner_storage::backup_to(c, &b)).unwrap();
    db.close().unwrap();
    let s = Settings {
        theme_brightness: "dark".into(),
        ..Default::default()
    };
    save_settings(&dir.settings(), &s).unwrap();
    let staged = dir.stage_restore(&backup, "r").unwrap();
    dir.activate(&staged, None).unwrap();
    assert_eq!(
        load_settings(&dir.settings()).unwrap().theme_brightness,
        "dark"
    );
}

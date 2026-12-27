use super::*;

fn choices() -> TasteChoices {
    TasteChoices {
        count: Some(5),
        pinned: vec!["Hip-Hop@DACH".into()],
        ..Default::default()
    }
}

fn found() -> Vec<DetectedBucket> {
    vec![DetectedBucket {
        key: "taste:hip-hop@dach".into(),
        name: "Deutschrap".into(),
        share: 41.5,
        plays: 120,
    }]
}

#[test]
fn a_save_survives_a_reload_with_keys_in_their_one_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taste-listeners.json");
    let store = TasteListenerStore::new(Some(path.clone()));
    let saved = store.update_if("Anna", 0, choices()).unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.choices.pinned, vec!["taste:hip-hop@dach"]);

    let again = TasteListenerStore::new(Some(path));

    assert_eq!(again.get("anna"), Some(saved));
}

#[test]
fn a_stale_save_is_refused_with_the_row_as_it_is() {
    let store = TasteListenerStore::new(None);
    store.update_if("anna", 0, choices()).unwrap();

    let refused = store.update_if("anna", 0, TasteChoices::default()).unwrap_err();

    let NotSaved::Conflict(current) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(current.revision, 1);
    assert_eq!(current.choices.count, Some(5));
    assert_eq!(store.get("anna").unwrap().choices.count, Some(5));
}

#[test]
fn what_the_refresh_writes_never_moves_the_revision() {
    let store = TasteListenerStore::new(None);
    let saved = store.update_if("anna", 0, choices()).unwrap();

    store.record_detected("Anna", Some("u1"), found(), Some(6.5), true);

    let row = store.get("anna").unwrap();
    assert_eq!(row.revision, saved.revision);
    assert_eq!(row.detected, found());
    assert_eq!(row.hours_per_week, Some(6.5));
    assert!(row.profile_ready);
    assert_eq!(row.navidrome_id, "u1");
    assert!(
        store
            .update_if("anna", saved.revision, TasteChoices::default())
            .is_ok()
    );
    assert_eq!(
        store.get("anna").unwrap().detected,
        found(),
        "the refresh's half stays"
    );
}

#[test]
fn a_save_marks_the_listener_due_once() {
    let store = TasteListenerStore::new(None);
    assert!(!store.take_due("anna"));
    store.update_if("anna", 0, choices()).unwrap();

    assert!(store.take_due("ANNA"));
    assert!(!store.take_due("anna"));
    // Saving the same choices again changes nothing, so nothing is drawn again.
    store.update_if("anna", 1, choices()).unwrap();
    assert!(!store.take_due("anna"));
}

#[test]
fn a_renamed_person_keeps_their_row_by_navidrome_id() {
    let store = TasteListenerStore::new(None);
    store.update_if("anna", 0, choices()).unwrap();
    store.record_detected("bob", None, found(), None, false);
    store.reconcile(
        &[
            ("u1".to_string(), "anna".to_string()),
            ("u2".to_string(), "bob".to_string()),
        ],
        &store.revisions(),
    );

    let done = store.reconcile(&[("u1".to_string(), "Anne".to_string())], &store.revisions());

    assert_eq!(done.renamed, vec![("anna".to_string(), "anne".to_string())]);
    assert_eq!(done.dropped, vec!["bob".to_string()]);
    assert_eq!(store.get("anne").unwrap().choices.count, Some(5));
    assert!(store.get("anna").is_none());
    assert!(store.is_known("Anne"));
    assert!(!store.is_known("bob"));
}

#[test]
fn clearing_every_choice_of_a_row_with_nothing_found_removes_it() {
    let store = TasteListenerStore::new(None);
    store.update_if("anna", 0, choices()).unwrap();

    let cleared = store.update_if("anna", 1, TasteChoices::default()).unwrap();

    assert_eq!(cleared.revision, 0);
    assert!(store.get("anna").is_none());
}

#[test]
fn no_row_follows_the_server_in_everything() {
    let settings = GeneratedPlaylistSettings::default();

    let mine = effective(None, &settings);

    assert!(mine.on);
    assert_eq!((mine.count, mine.size, mine.refresh_days), (3, 50, 14));
    assert_eq!(mine.new_share, 20);
    assert_eq!(mine.auto_downloads, None);
    assert!(mine.discover_weekly);
    assert!(mine.active(Some(5.0)));
    assert!(!mine.active(Some(4.9)), "below TasteActiveHoursPerWeek");
    assert!(!mine.active(None), "hours not known");
}

#[test]
fn a_listeners_choices_win_and_the_servers_clamps_still_apply() {
    let settings = GeneratedPlaylistSettings::default();
    let row = ListenerTaste {
        choices: TasteChoices {
            taste_mixes: Some(false),
            count: Some(99),
            size: Some(20),
            new_share: Some(0),
            auto_downloads: Some(true),
            discover_weekly: Some(false),
            names: BTreeMap::from([("taste:hip-hop@dach".to_string(), "Rap auf Deutsch".to_string())]),
            comment: Some("Für {0}".into()),
            ..Default::default()
        },
        ..Default::default()
    };

    let mine = effective(Some(&row), &settings);

    assert!(!mine.on);
    assert_eq!(mine.count, 10, "TasteMixCount's clamp");
    assert_eq!(mine.size, 20);
    assert_eq!(mine.refresh_days, 14, "left open: the server's");
    assert!(!mine.discover_weekly);
    assert_eq!(mine.new_share, 0);
    let bucket = Bucket {
        key: "taste:hip-hop@dach".into(),
        genre: "Hip-Hop".into(),
        region: Some(taste::Region::Dach),
        share: 40.0,
        plays: 100,
        artists: 5,
    };
    assert_eq!(mine.name(&bucket, &settings), "Rap auf Deutsch");
    assert_eq!(mine.comment("Rap auf Deutsch", &settings), "Für Rap auf Deutsch");
    let other = Bucket {
        key: "taste:pop".into(),
        genre: "Pop".into(),
        region: None,
        ..bucket
    };
    assert_eq!(effective(None, &settings).name(&other, &settings), "Best of Pop");
    assert_eq!(
        effective(None, &settings).comment("Best of Pop", &settings),
        "Weil du viel Best of Pop hörst"
    );
}

#[test]
fn the_servers_values_reach_every_listener_and_their_own_are_clamped_the_same() {
    let settings = GeneratedPlaylistSettings {
        taste_mix_count: 4,
        taste_refresh_days: 7,
        taste_new_share: 10,
        taste_active_hours_per_week: 2,
        ..Default::default()
    };
    let server = effective(None, &settings);
    assert_eq!(
        (server.count, server.size, server.refresh_days, server.new_share),
        (4, 50, 7, 10)
    );
    assert!(
        server.active(Some(2.0)),
        "TasteActiveHoursPerWeek is the server's"
    );
    assert!(!server.active(Some(1.9)));

    let row = |choices: TasteChoices| ListenerTaste {
        choices,
        ..Default::default()
    };
    let wild = effective(
        Some(&row(TasteChoices {
            size: Some(1),
            refresh_days: Some(0),
            new_share: Some(9999),
            ..Default::default()
        })),
        &settings,
    );
    assert_eq!(
        (wild.count, wild.size, wild.refresh_days, wild.new_share),
        (4, 10, 1, 100)
    );
    let long = effective(
        Some(&row(TasteChoices {
            refresh_days: Some(365),
            new_share: Some(-5),
            ..Default::default()
        })),
        &settings,
    );
    assert_eq!((long.refresh_days, long.new_share), (90, 0));

    // The dashboard's own answer wins over activity, either way.
    let yes = effective(
        Some(&row(TasteChoices {
            auto_downloads: Some(true),
            ..Default::default()
        })),
        &settings,
    );
    assert!(yes.active(None) && yes.active(Some(0.0)));
    let no = effective(
        Some(&row(TasteChoices {
            auto_downloads: Some(false),
            ..Default::default()
        })),
        &settings,
    );
    assert!(!no.active(Some(100.0)));
}

#[test]
fn bucket_keys_take_one_spelling_and_refuse_the_rest() {
    assert_eq!(
        bucket_key(" Hip-Hop@DACH ").as_deref(),
        Some("taste:hip-hop@dach")
    );
    assert_eq!(bucket_key("taste:pop").as_deref(), Some("taste:pop"));
    assert_eq!(bucket_key("r&b@us").as_deref(), Some("taste:r&b@us"));
    let long = "x".repeat(41);
    for bad in ["", "taste:", "pop@fr", "<b>", "pop@", long.as_str()] {
        assert_eq!(bucket_key(bad), None, "{bad}");
    }
}

#[test]
fn a_key_both_pinned_and_blocked_is_blocked_and_names_need_a_key() {
    let store = TasteListenerStore::new(None);
    let saved = store
        .update_if(
            "anna",
            0,
            TasteChoices {
                pinned: vec!["pop".into(), "rock".into(), "pop".into()],
                blocked: vec!["taste:pop".into(), "bad@zz".into()],
                names: BTreeMap::from([
                    ("pop".to_string(), " Pop! ".to_string()),
                    ("??".to_string(), "x".to_string()),
                    ("rock".to_string(), "  ".to_string()),
                ]),
                comment: Some("  ".into()),
                ..Default::default()
            },
        )
        .unwrap();

    assert_eq!(saved.choices.pinned, vec!["taste:rock"]);
    assert_eq!(saved.choices.blocked, vec!["taste:pop"]);
    assert_eq!(
        saved.choices.names,
        BTreeMap::from([("taste:pop".to_string(), "Pop!".to_string())])
    );
    assert_eq!(saved.choices.comment, None);
}

#[test]
fn an_unreadable_file_is_moved_aside() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taste-listeners.json");
    std::fs::write(&path, b"{ not json").unwrap();

    let store = TasteListenerStore::new(Some(path.clone()));

    assert!(store.all().is_empty());
    assert!(!path.exists());
}

#[test]
fn a_file_that_fails_to_read_for_any_reason_is_kept_and_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taste-listeners.json");
    // Reading a folder fails with an error other than not-found, as a refused permission does.
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("rows"), b"the owner's data").unwrap();

    let store = TasteListenerStore::new(Some(path.clone()));
    assert!(store.all().is_empty());
    store.update_if("Anna", 0, choices()).unwrap();

    let kept: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().contains("taste-listeners.json.broken-"))
        .collect();
    assert_eq!(kept.len(), 1, "what could not be read is kept aside");
    assert_eq!(std::fs::read(kept[0].join("rows")).unwrap(), b"the owner's data");
    assert!(TasteListenerStore::new(Some(path)).get("Anna").is_some());
}

#[test]
fn a_listener_switched_on_gets_taste_lists_with_the_servers_off() {
    let off = GeneratedPlaylistSettings {
        taste_mixes: false,
        ..Default::default()
    };
    let on = ListenerTaste {
        choices: TasteChoices {
            taste_mixes: Some(true),
            ..Default::default()
        },
        ..Default::default()
    };

    assert!(effective(Some(&on), &off).on);
    assert!(!effective(None, &off).on);
}

#[test]
fn a_save_that_cannot_be_written_says_so_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("config");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("taste-listeners.json");
    let store = TasteListenerStore::new(Some(path.clone()));
    let saved = store.update_if("anna", 0, choices()).unwrap();
    assert!(store.take_due("anna"));
    // The config folder is gone, as on a disk that was unplugged.
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, b"not a folder").unwrap();

    let refused = store.update_if("anna", saved.revision, TasteChoices::default());
    let new = store.update_if("bob", 0, choices());

    assert!(matches!(refused, Err(NotSaved::Disk(_))), "{refused:?}");
    assert!(matches!(new, Err(NotSaved::Disk(_))), "{new:?}");
    assert_eq!(store.get("anna"), Some(saved.clone()));
    assert_eq!(store.get("bob"), None);
    assert!(!store.take_due("anna") && !store.take_due("bob"));

    // Once the disk is back the same save goes through, and is there after a restart.
    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    let changed = TasteChoices {
        count: Some(2),
        ..Default::default()
    };
    store.update_if("anna", saved.revision, changed).unwrap();
    let again = TasteListenerStore::new(Some(path));
    assert_eq!(again.get("anna").unwrap().choices.count, Some(2));
}

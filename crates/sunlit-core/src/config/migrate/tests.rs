use super::*;

fn earth(source: &str) -> Table {
    toml::from_str(source).unwrap()
}

fn apply(step: impl FnOnce(&mut Table, &mut ChangeLog), table: &mut Table) -> Vec<Change> {
    let mut changes = Vec::new();
    step(
        table,
        &mut ChangeLog {
            from_version: 0,
            changes: &mut changes,
        },
    );
    changes
}

fn default_4096_to_8192(table: &mut Table, log: &mut ChangeLog) {
    change_default(
        table,
        "texture_resolution",
        Value::Integer(4096),
        Value::Integer(8192),
        log,
    );
}

fn override_to_2(table: &mut Table, log: &mut ChangeLog) {
    override_value(table, "sample_count", Value::Integer(2), log);
}

// --- change_default ---

#[test]
fn change_default_moves_the_old_default_and_records_it() {
    let mut table = earth("texture_resolution = 4096");
    let changes = apply(default_4096_to_8192, &mut table);
    assert_eq!(table, earth("texture_resolution = 8192"));
    assert_eq!(
        changes,
        [Change {
            from_version: 0,
            key: "texture_resolution".to_owned(),
            from: Some(Value::Integer(4096)),
            to: Some(Value::Integer(8192)),
        }]
    );
}

#[test]
fn change_default_leaves_a_missing_key_missing() {
    let mut table = earth("sample_count = 4");
    let changes = apply(default_4096_to_8192, &mut table);
    assert_eq!(table, earth("sample_count = 4"));
    assert_eq!(changes, [] as [Change; 0]);
}

#[test]
fn change_default_leaves_another_value_alone() {
    for source in ["texture_resolution = 2048", "texture_resolution = 4096.0"] {
        let mut table = earth(source);
        let changes = apply(default_4096_to_8192, &mut table);
        assert_eq!(table, earth(source));
        assert!(changes.is_empty(), "{source}");
    }
}

// --- override_value ---

#[test]
fn override_value_replaces_any_value_and_inserts_a_missing_one() {
    for (source, from) in [
        ("sample_count = 8", Some(Value::Integer(8))),
        (
            "sample_count = \"eight\"",
            Some(Value::String("eight".to_owned())),
        ),
        ("", None),
    ] {
        let mut table = earth(source);
        let changes = apply(override_to_2, &mut table);
        assert_eq!(table, earth("sample_count = 2"), "{source}");
        assert_eq!(
            changes,
            [Change {
                from_version: 0,
                key: "sample_count".to_owned(),
                from,
                to: Some(Value::Integer(2)),
            }],
            "{source}"
        );
    }
}

#[test]
fn override_value_records_nothing_when_the_file_already_holds_the_value() {
    let mut table = earth("sample_count = 2");
    assert_eq!(apply(override_to_2, &mut table), [] as [Change; 0]);
    assert_eq!(table, earth("sample_count = 2"));
}

// --- v1_to_v2 ---

fn with_cloud_settings_v2(source: &str) -> Table {
    let mut table = earth(source);
    for (key, value) in CLOUD_SETTINGS_V2 {
        table.insert(key.to_owned(), Value::Float(value));
    }
    table
}

#[test]
fn every_file_takes_the_new_cloud_settings() {
    for (old, removed) in [
        ("cloud_floor = 0.25\ncloud_gamma = 0.65\n", 2),
        ("cloud_floor = 0.4\ncloud_gamma = 1.2\n", 2),
        ("cloud_gamma = 1.2\n", 1),
        ("", 0),
        ("cloud_floor_land = 0.4\ncloud_haze_pole = 0.3\n", 0),
    ] {
        let source = format!("{old}cloud_opacity = 0.5\n");
        let mut table = earth(&source);
        let changes = apply(v1_to_v2, &mut table);
        assert_eq!(
            table,
            with_cloud_settings_v2("cloud_opacity = 0.5"),
            "{source}"
        );
        assert_eq!(
            changes.iter().filter(|c| c.to.is_none()).count(),
            removed,
            "{source}"
        );
        for (key, value) in CLOUD_SETTINGS_V2 {
            assert!(
                changes
                    .iter()
                    .any(|c| c.key == key && c.to == Some(Value::Float(value))),
                "{source}: {key} is not in the log"
            );
        }
    }
}

#[test]
fn the_night_opacity_moves_only_from_its_old_default() {
    for (source, expected) in [
        ("cloud_opacity_night = 0.55", "cloud_opacity_night = 0.45"),
        ("cloud_opacity_night = 0.7", "cloud_opacity_night = 0.7"),
        ("", ""),
    ] {
        let mut table = earth(source);
        apply(v1_to_v2, &mut table);
        assert_eq!(table, with_cloud_settings_v2(expected), "{source}");
    }
}

#[test]
fn a_file_at_version_2_keeps_its_cloud_keys() {
    let source = "version = 2\n[sunlit.earth]\ncloud_floor = 0.4\ncloud_haze_equator = 0.3\n";
    let mut doc = earth(source);
    let migrated = migrate(&mut doc);
    assert!(migrated.changes.iter().all(|c| c.from_version >= 2));
    let earth = doc["sunlit"]["earth"].as_table().unwrap();
    assert_eq!(earth["cloud_floor"].as_float(), Some(0.4));
    assert_eq!(earth["cloud_haze_equator"].as_float(), Some(0.3));
}

#[test]
fn a_file_at_version_1_runs_the_cloud_step() {
    let mut doc = earth("version = 1\n[sunlit.earth]\ncloud_floor = 0.4\n");
    let migrated = migrate(&mut doc);
    assert_eq!(migrated.from_version, 1);
    assert!(
        migrated
            .changes
            .iter()
            .filter(|c| c.from_version == 1)
            .all(|c| c.key.starts_with("cloud_"))
    );
    assert!(migrated.changes.iter().all(|c| c.from_version >= 1));
    let mut earth = doc["sunlit"]["earth"].as_table().unwrap().clone();
    earth.remove("scene_time");
    assert_eq!(earth, with_cloud_settings_v2(""));
}

// --- the time setting ---

/// Run the time step alone on the override keys given.
fn time_step(source: &str) -> (Table, Vec<Change>) {
    let mut table = earth(source);
    let changes = apply(v2_to_v3, &mut table);
    (table, changes)
}

fn scene_time_of(table: &Table) -> SceneTime {
    SceneTime::from_config_string(table["scene_time"].as_str().expect("a string")).expect("a time")
}

/// The override becomes the exact instant of its year, day and hour,
/// across a leap year's last day and with the fraction of an hour the
/// slider left.
#[test]
fn an_override_becomes_the_instant_it_drew() {
    use time::macros::datetime;

    for (source, expected) in [
        (
            "use_custom_datetime = true\ncustom_hour = 17.0\ncustom_day_of_year = 172\ncustom_year = 2026\n",
            datetime!(2026-06-21 17:00 UTC),
        ),
        (
            "use_custom_datetime = true\ncustom_hour = 23.5\ncustom_day_of_year = 366.0\ncustom_year = 2024\n",
            datetime!(2024-12-31 23:30 UTC),
        ),
        (
            "use_custom_datetime = true\ncustom_hour = 0.25\ncustom_day_of_year = 60.9\ncustom_year = 2028\n",
            datetime!(2028-02-29 00:15 UTC),
        ),
    ] {
        let (table, _) = time_step(source);
        assert_eq!(
            scene_time_of(&table),
            SceneTime::fixed(expected),
            "{source}"
        );
    }
}

#[test]
fn a_time_the_file_already_names_is_kept() {
    let (table, changes) = time_step(
        "scene_time = \"2026-06-21T17:00:00Z\"
",
    );
    assert_eq!(
        scene_time_of(&table),
        SceneTime::fixed(time::macros::datetime!(2026-06-21 17:00 UTC))
    );
    assert_eq!(changes, [] as [Change; 0]);
}

#[test]
fn no_override_becomes_live_time_and_the_four_keys_go() {
    for source in [
        "use_custom_datetime = false\ncustom_hour = 3.0\ncustom_day_of_year = 9.0\ncustom_year = 2020\n",
        "",
    ] {
        let (table, changes) = time_step(source);
        assert_eq!(scene_time_of(&table), SceneTime::Live, "{source}");
        for key in OVERRIDE_KEYS {
            assert!(!table.contains_key(key), "{key} is gone: {source}");
        }
        let removed: Vec<&str> = changes
            .iter()
            .filter(|change| change.to.is_none())
            .map(|change| change.key.as_str())
            .collect();
        let expected: Vec<&str> = if source.is_empty() {
            Vec::new()
        } else {
            OVERRIDE_KEYS.to_vec()
        };
        assert_eq!(removed, expected, "every removal is logged");
        assert!(
            changes
                .iter()
                .any(|change| change.key == "scene_time" && change.from.is_none()),
            "the new key is logged"
        );
    }
}

// --- v3_to_v4 ---

fn short_edge_step(source: &str) -> (Table, Vec<Change>) {
    let mut table = earth(source);
    let changes = apply(v3_to_v4, &mut table);
    (table, changes)
}

fn float(table: &Table, key: &str) -> f64 {
    table.get(key).and_then(Value::as_float).expect("a float")
}

#[test]
fn the_old_default_sky_becomes_the_new_default_exactly() {
    for source in ["sky_fov = 140.0\n", "sky_fov = 140\n"] {
        let (table, changes) = short_edge_step(source);
        assert_eq!(table.get("sky_fov"), Some(&Value::Float(86.0)), "{source}");
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0].key, "sky_fov");
    }
}

/// Success criterion 2: on the 16:9 screen the files were tuned on, the
/// migrated settings frame into the lenses and the pan the old ones drew.
#[test]
fn a_migrated_file_draws_the_same_wallpaper_on_a_16_9_screen() {
    use crate::display::layout::{Framing, screen_framing};

    for (sky_fov, offset_x, offset_y) in [
        (60.0, 0.0, 0.0),
        (100.0, -1.5, 0.4),
        (140.0, 0.3, -0.2),
        (155.0, 3.0, -3.0),
        (180.0, -3.0, 1.0),
    ] {
        let (table, _) = short_edge_step(&format!(
            "sky_fov = {sky_fov:?}\noffset_x = {offset_x:?}\noffset_y = {offset_y:?}\n"
        ));
        #[expect(clippy::cast_possible_truncation, reason = "the f32 the config holds")]
        let settings = Framing {
            camera_fov: 25.0,
            sky_fov: float(&table, "sky_fov") as f32,
            offset_x: float(&table, "offset_x") as f32,
            offset_y: float(&table, "offset_y") as f32,
        };
        let drawn = screen_framing(settings, 1920, 1080);
        // The old default lands on the round new one rather than on its
        // exact conversion, 85.993, and draws 140.012: a tenth of a pixel at
        // the edge of a 1920 pixel frame.
        let tolerance = if (sky_fov - 140.0_f64).abs() < 1e-9 {
            0.02
        } else {
            1e-3
        };
        assert!(
            (f64::from(drawn.sky_fov) - sky_fov).abs() < tolerance,
            "{sky_fov}: {drawn:?}"
        );
        assert!(
            (f64::from(drawn.offset_x) - offset_x).abs() < 1e-5,
            "{drawn:?}"
        );
        assert!(
            (f64::from(drawn.offset_y) - offset_y).abs() < 1e-6,
            "{drawn:?}"
        );
        assert!((drawn.camera_fov - 25.0).abs() < 1e-4, "{drawn:?}");
    }
}

#[test]
fn a_sky_other_than_the_old_default_converts_and_the_pan_scales() {
    let (table, changes) = short_edge_step("sky_fov = 100.0\noffset_x = 0.9\noffset_y = 0.5\n");
    let sky = float(&table, "sky_fov");
    assert!(sky < 100.0, "a 16:9 width narrows to its height: {sky}");
    assert!((float(&table, "offset_x") - 1.6).abs() < 1e-9);
    assert_eq!(table.get("offset_y"), Some(&Value::Float(0.5)));
    let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["sky_fov", "offset_x"]);
    assert_eq!(changes[1].from, Some(Value::Float(0.9)));
}

#[test]
fn the_short_edge_step_leaves_missing_keys_missing() {
    let (table, changes) = short_edge_step("camera_fov = 30.0\n");
    assert!(!table.contains_key("sky_fov"));
    assert!(!table.contains_key("offset_x"));
    assert!(changes.is_empty(), "{changes:?}");
    // A value that is not a number is left for serde to judge.
    let (table, changes) = short_edge_step("sky_fov = \"wide\"\n");
    assert_eq!(table.get("sky_fov"), Some(&Value::String("wide".into())));
    assert_eq!(changes, [] as [Change; 0]);
}

// --- versions ---

#[test]
fn a_file_without_a_version_is_version_0() {
    assert_eq!(
        read_version(&earth("[sunlit.earth]")),
        FileVersion::Unstamped
    );
    let migrated = migrate(&mut earth("[sunlit.earth]"));
    assert_eq!(migrated.from_version, 0);
    assert!(migrated.upgraded());
}

#[test]
fn a_version_that_is_not_a_non_negative_integer_migrates_from_0() {
    for version in ["-1", "\"one\"", "1.5"] {
        let source = format!("version = {version}\n[sunlit.earth]\nsample_count = 8\n");
        assert!(
            matches!(read_version(&earth(&source)), FileVersion::Damaged(_)),
            "{version}"
        );
        let mut doc = earth(&source);
        let migrated = migrate(&mut doc);
        assert_eq!(migrated.from_version, 0, "{version}");
        assert!(
            migrated.changes.iter().any(|c| c.from_version == 0),
            "step 0 ran: {version}"
        );
        assert_eq!(doc["version"], Value::Integer(i64::from(CONFIG_VERSION)));
    }
}

#[test]
fn migrating_stamps_the_build_version() {
    let mut doc = earth("[sunlit.earth]\n");
    migrate(&mut doc);
    assert_eq!(doc["version"], Value::Integer(i64::from(CONFIG_VERSION)));
}

#[test]
fn a_file_without_the_earth_table_is_stamped_and_otherwise_untouched() {
    for source in ["", "[sunlit]\nearth = 5\n", "sunlit = \"x\"\n"] {
        let mut doc = earth(source);
        let migrated = migrate(&mut doc);
        assert!(migrated.changes.is_empty(), "{source}");
        doc.remove("version");
        assert_eq!(doc, earth(source), "{source}");
    }
}

#[test]
fn a_file_at_the_build_version_runs_no_step() {
    let source = format!(
        "version = {CONFIG_VERSION}\n[sunlit.earth]\ntexture_resolution = 4096\nsample_count = 8\n"
    );
    let mut doc = earth(&source);
    let migrated = migrate(&mut doc);
    assert!(!migrated.upgraded());
    assert_eq!(migrated.changes, [] as [Change; 0]);
    assert_eq!(doc, earth(&source));
}

#[test]
fn a_file_from_a_newer_build_runs_no_step_and_keeps_its_version() {
    for newer in [i64::from(CONFIG_VERSION) + 1, i64::MAX] {
        let source = format!(
            "version = {newer}\n[sunlit.earth]\ntexture_resolution = 4096\nsample_count = 8\n"
        );
        let mut doc = earth(&source);
        let migrated = migrate(&mut doc);
        assert!(migrated.from_version > CONFIG_VERSION);
        assert!(!migrated.upgraded());
        assert_eq!(migrated.changes, [] as [Change; 0]);
        assert_eq!(doc, earth(&source));
    }
}

#[test]
fn every_change_names_the_step_that_made_it() {
    let mut doc = earth("[sunlit.earth]\ntexture_resolution = 4096\nsample_count = 8\n");
    let migrated = migrate(&mut doc);
    assert!(
        migrated
            .changes
            .iter()
            .any(|c| c.from_version == 0 && c.key == "sample_count")
    );
    assert!(
        migrated
            .changes
            .iter()
            .all(|c| c.from_version < CONFIG_VERSION)
    );
}

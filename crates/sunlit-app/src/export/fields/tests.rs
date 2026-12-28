use super::*;
use crate::test_support::ScratchDir;

fn monitor(id: &str, label: &str, width: u32, height: u32, primary: bool) -> Monitor {
    Monitor {
        id: id.to_owned(),
        label: label.to_owned(),
        x: 0,
        y: 0,
        width,
        height,
        primary,
    }
}

fn sizes(list: &[Preset]) -> Vec<Option<(u32, u32)>> {
    list.iter().map(|preset| preset.size).collect()
}

#[test]
fn the_main_display_comes_first_and_custom_last() {
    let list = presets(&[monitor("a", "Left", 2560, 1080, true)], None);
    assert_eq!(list[0].size, Some((2560, 1080)));
    assert_eq!(list.last().unwrap().size, None);
    assert!(list.len() > 3);
}

#[test]
fn other_monitors_are_not_listed() {
    let monitors = [
        monitor("a", "Left", 1680, 1050, true),
        monitor("b", "Right", 2570, 1080, false),
    ];
    let list = presets(&monitors, None);
    assert_eq!(list[0].size, Some((1680, 1050)));
    assert!(!sizes(&list).contains(&Some((2570, 1080))));
}

#[test]
fn the_anchor_comes_first() {
    let monitors = [
        monitor("a", "Left", 1680, 1050, true),
        monitor("b", "Right", 2570, 1080, false),
    ];
    let list = presets(&monitors, Some("b"));
    assert_eq!(list[0].size, Some((2570, 1080)));
    assert!(!sizes(&list).contains(&Some((1680, 1050))));
}

#[test]
fn without_monitors_the_common_sizes_and_custom_remain() {
    let list = presets(&[], None);
    assert!(list.len() > 1);
    assert!(
        list[..list.len() - 1]
            .iter()
            .all(|preset| preset.size.is_some())
    );
    assert_eq!(list.last().unwrap().size, None);
}

#[test]
fn a_main_display_of_a_common_size_is_listed_once() {
    let list = presets(&[monitor("a", "Office", 3840, 2160, true)], None);
    let found = sizes(&list)
        .into_iter()
        .filter(|size| *size == Some((3840, 2160)))
        .count();
    assert_eq!(found, 1);
    assert_eq!(list[0].size, Some((3840, 2160)));
}

#[test]
fn every_size_is_its_numbers_alone() {
    let list = presets(&[monitor("a", "Office", 2570, 1080, true)], None);
    for preset in &list[..list.len() - 1] {
        assert!(
            preset
                .label
                .chars()
                .all(|c| c.is_ascii_digit() || c == ' ' || c == '×'),
            "{}",
            preset.label
        );
    }
}

#[test]
fn a_size_selects_its_entry_or_custom() {
    let list = presets(&[monitor("a", "Left", 2560, 1080, true)], None);
    assert_eq!(preset_index(&list, (2560, 1080)), 0);
    assert_eq!(preset_index(&list, (1234, 567)), list.len() - 1);
}

#[test]
fn the_target_gets_the_formats_extension() {
    let png = ExportFormat::Png;
    let jpeg = ExportFormat::Jpeg;
    assert_eq!(
        export_target("/a/earth", png),
        PathBuf::from("/a/earth.png")
    );
    assert_eq!(
        export_target("/a/earth.PNG", png),
        PathBuf::from("/a/earth.PNG")
    );
    assert_eq!(
        export_target("/a/earth.jpeg", jpeg),
        PathBuf::from("/a/earth.jpeg")
    );
    assert_eq!(
        export_target("/a/earth.jpg", jpeg),
        PathBuf::from("/a/earth.jpg")
    );
    assert_eq!(
        export_target("/a/earth.jpg", png),
        PathBuf::from("/a/earth.png")
    );
    assert_eq!(
        export_target("/a/earth.txt", png),
        PathBuf::from("/a/earth.txt.png")
    );
    assert_eq!(
        export_target("/my.folder/earth", jpeg),
        PathBuf::from("/my.folder/earth.jpg")
    );
    assert_eq!(
        export_target("/a/earth.", png),
        PathBuf::from("/a/earth.png")
    );
}

#[test]
fn a_typed_extension_names_the_format_and_a_format_rewrites_it() {
    assert_eq!(format_of_path("/a/b.JPEG"), Some(ExportFormat::Jpeg));
    assert_eq!(format_of_path("/a/b.png"), Some(ExportFormat::Png));
    assert_eq!(format_of_path("/a/b.txt"), None);
    assert_eq!(format_of_path("/a.b/c"), None);
    assert_eq!(with_format("/a/b.png", ExportFormat::Jpeg), "/a/b.jpg");
    assert_eq!(with_format("/a/b.JPG", ExportFormat::Png), "/a/b.png");
    assert_eq!(with_format("/a/b.jpeg", ExportFormat::Jpeg), "/a/b.jpeg");
    assert_eq!(with_format("/a/b", ExportFormat::Jpeg), "/a/b");
}

#[test]
fn the_starting_path_keeps_a_stored_folder_that_exists() {
    let dir = ScratchDir::new("export_start");
    let fallback = dir.path().join("fallback");
    let stored = dir.path().join("renders").join("globe");
    std::fs::create_dir_all(stored.parent().unwrap()).unwrap();
    let path = starting_path(&stored.to_string_lossy(), &fallback, ExportFormat::Png);
    assert_eq!(PathBuf::from(path), stored.with_extension("png"));
}

#[test]
fn a_stored_folder_that_is_gone_keeps_the_name() {
    let dir = ScratchDir::new("export_start_gone");
    let stored = dir.path().join("gone").join("globe");
    let path = starting_path(&stored.to_string_lossy(), dir.path(), ExportFormat::Jpeg);
    assert_eq!(PathBuf::from(path), dir.path().join("globe.jpg"));
}

#[test]
fn before_the_first_export_the_name_is_the_apps() {
    let dir = ScratchDir::new("export_start_unset");
    let path = starting_path("", dir.path(), ExportFormat::Png);
    assert_eq!(PathBuf::from(path), dir.path().join("sunlit-earth.png"));
}

#[test]
fn a_relative_path_or_a_missing_folder_is_refused() {
    let dir = ScratchDir::new("export_target");
    assert!(check_target(Path::new("earth.png")).is_err());
    assert!(check_target(&dir.path().join("missing").join("earth.png")).is_err());
    assert!(check_target(&dir.path().join("earth.png")).is_ok());
}

#[test]
fn the_stored_path_has_no_extension() {
    assert_eq!(
        PathBuf::from(stored_path(Path::new("/a/b/earth.png"))),
        PathBuf::from("/a/b/earth")
    );
    assert_eq!(
        PathBuf::from(stored_path(Path::new("/a/b/earth.txt"))),
        PathBuf::from("/a/b/earth.txt")
    );
}

#[test]
fn a_thumbnail_is_two_hundred_on_its_long_edge() {
    assert_eq!(thumbnail_size((3840, 2160)), (200, 113));
    assert_eq!(thumbnail_size((1290, 2796)), (92, 200));
    assert_eq!(thumbnail_size((100_000, 1)), (200, 1));
}

#[test]
fn the_offered_levels_rise() {
    assert!(PNG_LEVELS.windows(2).all(|pair| pair[0] < pair[1]));
}

use sunlit_core::update::{Asset, Offer, Release, UpdateStatus};
use sunlit_earth::install::InstallKind;
use sunlit_earth::update::*;

fn release(version: &str, assets: &[(&str, Option<&str>, Option<u64>)]) -> Release {
    Release {
        version: sunlit_core::update::Version::parse(version).unwrap(),
        date: None,
        notes: None,
        highlights: Vec::new(),
        assets: assets
            .iter()
            .map(|(key, url, size)| {
                (
                    (*key).to_owned(),
                    Asset {
                        url: url.map(ToOwned::to_owned),
                        size: *size,
                    },
                )
            })
            .collect(),
    }
}

const URL: &str = "https://github.com/sunlit-earth/sunlit-earth/releases/download/v0.7.0/a.zip";

#[test]
fn the_download_names_the_version_and_the_size() {
    let offer = Offer {
        releases: vec![release(
            "0.7.0",
            &[("windows-x86_64", Some(URL), Some(35_800_000))],
        )],
    };
    assert_eq!(
        download(&offer, Some("windows-x86_64"), "fallback"),
        ("Download 0.7.0 (35.8 MB)".to_owned(), URL.to_owned())
    );
}

#[test]
fn without_a_usable_asset_the_button_opens_the_download_page() {
    let offer = Offer {
        releases: vec![release(
            "0.7.0",
            &[
                ("linux-x86_64", None, Some(1)),
                ("windows-x86_64", Some(URL), None),
            ],
        )],
    };
    for key in [Some("linux-x86_64"), Some("linux-aarch64"), None] {
        assert_eq!(
            download(&offer, key, "https://sunlit.earth/#download"),
            (
                "Open Download Page".to_owned(),
                "https://sunlit.earth/#download".to_owned()
            )
        );
    }
    assert_eq!(
        download(&offer, Some("windows-x86_64"), "x").0,
        "Download 0.7.0"
    );
}

#[test]
fn an_installed_copy_is_offered_the_installer_and_never_the_archive() {
    let key = |kind| Install::of(kind, "windows", "x86_64", false).asset_key;
    assert_eq!(
        key(InstallKind::Installer).as_deref(),
        Some("windows-x86_64-installer")
    );
    for kind in [InstallKind::Archive, InstallKind::Scoop] {
        assert_eq!(key(kind).as_deref(), Some("windows-x86_64"));
    }
    let wanted = key(InstallKind::Installer);
    let setup = URL.replace("a.zip", "a-setup.exe");
    let archive = ("windows-x86_64", Some(URL), Some(35_800_000));
    let installer = (
        "windows-x86_64-installer",
        Some(setup.as_str()),
        Some(28_000_000),
    );
    let offer = |assets: &[_]| Offer {
        releases: vec![release("0.7.0", assets)],
    };
    assert_eq!(
        download(&offer(&[archive, installer]), wanted.as_deref(), "page"),
        ("Download 0.7.0 (28.0 MB)".to_owned(), setup.clone())
    );
    assert_eq!(
        download(&offer(&[archive]), wanted.as_deref(), "page"),
        ("Open Download Page".to_owned(), "page".to_owned())
    );
}

#[test]
fn a_date_is_put_in_words() {
    let mut dated = release("0.7.0", &[]);
    dated.date = Some(time::macros::date!(2026 - 12 - 01));
    assert_eq!(date_text(&dated), "December 1, 2026");
    assert_eq!(date_text(&release("0.6.1", &[])), "");
}

#[test]
fn a_dismissed_version_leaves_the_banner_and_not_the_tray() {
    let offer = UpdateStatus::Available(Offer {
        releases: vec![release("0.7.0", &[])],
    });
    assert_eq!(tray_version(Some(&offer)), "0.7.0");
    assert_eq!(banner_version(Some(&offer), None), "0.7.0");
    assert_eq!(banner_version(Some(&offer), Some("0.7.0")), "");
    assert_eq!(banner_version(Some(&offer), Some("0.6.0")), "0.7.0");
    assert_eq!(tray_version(Some(&UpdateStatus::UpToDate)), "");
    assert_eq!(banner_version(Some(&UpdateStatus::UpToDate), None), "");
    assert_eq!(tray_version(None), "");
}

#[test]
fn the_signal_names_the_state_and_the_version() {
    let offer = UpdateStatus::Available(Offer {
        releases: vec![release("0.7.0", &[])],
    });
    assert_eq!(signal_line(&offer), "update state=available version=0.7.0");
    assert_eq!(
        signal_line(&UpdateStatus::UpToDate),
        "update state=up_to_date version=-"
    );
    assert_eq!(
        signal_line(&UpdateStatus::Failed("x".to_owned())),
        "update state=failed version=-"
    );
}

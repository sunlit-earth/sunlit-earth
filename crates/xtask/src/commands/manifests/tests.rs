use super::*;
use crate::test_support::Scratch;

const VERSION: &str = "0.2.0";
const PRERELEASE: &str = "0.2.0-beta.1";

struct Fixture {
    dir: Scratch,
}

impl Fixture {
    /// The five archives with contents that differ from each other, so a
    /// hash written against the wrong asset cannot pass.
    fn new(tag: &str, version: &str) -> Self {
        let dir = Scratch::new(&format!("manifests_{tag}"));
        for asset in Asset::ALL {
            let name = asset.file_name(version);
            std::fs::write(dir.join(&name), name.as_bytes()).expect("a fixture archive");
        }
        Self { dir }
    }

    fn release(&self, version: &str) -> Release {
        collect(version, &self.dir).expect("every archive is there")
    }
}

/// Every download URL in a manifest, which is every `https://` string
/// literal but the homepage and the livecheck page.
fn urls(text: &str) -> Vec<String> {
    text.split('"')
        .filter(|part| part.starts_with("https://") && ![HOMEPAGE, REPOSITORY].contains(part))
        .map(str::to_owned)
        .collect()
}

fn release_url(version: &str, name: &str) -> String {
    format!("https://github.com/sunlit-earth/sunlit-earth/releases/download/v{version}/{name}")
}

fn string_after<'a>(text: &'a str, stanza: &str) -> &'a str {
    let start = text
        .find(&format!("{stanza} \""))
        .unwrap_or_else(|| panic!("no {stanza} in\n{text}"))
        + stanza.len()
        + 2;
    let end = text[start..].find('"').expect("a closing quote") + start;
    &text[start..end]
}

fn expand(template: &str, version: &str, arch: Arch) -> String {
    template
        .replace("#{version}", version)
        .replace("#{arch}", arch.slug())
}

#[test]
fn sha256_matches_the_published_test_vector() {
    let fixture = Fixture::new("vector", VERSION);
    let path = fixture.dir.join("abc");
    std::fs::write(&path, b"abc").expect("the vector");
    assert_eq!(
        sha256_file(&path).expect("a hash"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn each_hash_is_the_sha256_of_the_file_it_names() {
    let fixture = Fixture::new("hashes", VERSION);
    let release = fixture.release(VERSION);
    for asset in Asset::ALL {
        let name = asset.file_name(VERSION);
        let expected = hex(&Sha256::digest(name.as_bytes()));
        assert_eq!(release.sha256(asset), expected, "{name}");
    }

    let scoop: serde_json::Value =
        serde_json::from_str(&scoop(&release).expect("the manifest")).expect("JSON");
    assert_eq!(
        scoop["architecture"]["64bit"]["hash"],
        release.sha256(Asset::Windows)
    );
    let cask = cask(&release).expect("the cask");
    assert!(cask.contains(&format!(
        "arm:   \"{}\"",
        release.sha256(Asset::MacOsApp(Arch::Aarch64))
    )));
    assert!(cask.contains(&format!(
        "intel: \"{}\"",
        release.sha256(Asset::MacOsApp(Arch::X86_64))
    )));
    let formula = formula(&release);
    for arch in [Arch::X86_64, Arch::Aarch64] {
        let asset = Asset::Linux(arch);
        let url = release_url(VERSION, &asset.file_name(VERSION));
        let pair = format!("url \"{url}\"\n    sha256 \"{}\"", release.sha256(asset));
        assert!(formula.contains(&pair), "{formula}");
    }
}

#[test]
fn every_url_is_a_release_download_of_an_asset_the_bundle_names() {
    for version in [VERSION, PRERELEASE] {
        let fixture = Fixture::new("urls", version);
        let release = fixture.release(version);

        let scoop = scoop(&release).expect("the manifest");
        let windows = Asset::Windows.file_name(version);
        let autoupdate = Asset::Windows.file_name("$version");
        assert_eq!(
            urls(&scoop),
            [
                release_url(version, &windows),
                release_url("$version", &autoupdate)
            ]
        );

        let cask = cask(&release).expect("the cask");
        let cask_urls = urls(&cask);
        assert_eq!(cask_urls.len(), 1, "{cask}");
        let version_in_cask = string_after(&cask, "version");
        assert_eq!(version_in_cask, version);
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert_eq!(
                expand(&cask_urls[0], version, arch),
                release_url(version, &bundle::app_archive_name(version, arch))
            );
        }

        let formula = formula(&release);
        let linux: Vec<String> = [Arch::Aarch64, Arch::X86_64]
            .into_iter()
            .map(|arch| release_url(version, &Asset::Linux(arch).file_name(version)))
            .collect();
        assert_eq!(urls(&formula), linux);
        assert_eq!(string_after(&formula, "version"), version);
    }
}

#[test]
fn the_casks_app_is_the_bundle_directory_joined_with_the_app() {
    let fixture = Fixture::new("app", VERSION);
    let cask = cask(&fixture.release(VERSION)).expect("the cask");
    let app = string_after(&cask, "app");
    for arch in [Arch::X86_64, Arch::Aarch64] {
        assert_eq!(
            expand(app, VERSION, arch),
            format!(
                "{}/Sunlit Earth.app",
                bundle::app_bundle_name(VERSION, arch)
            )
        );
    }
    assert!(
        cask.contains("\"{{appdir}}/Sunlit Earth.app\"]"),
        "the quarantine removal names the installed app: {cask}"
    );
}

#[test]
fn the_scoop_manifest_keeps_the_field_order_and_extracts_the_bundle_directory() {
    let fixture = Fixture::new("scoop", PRERELEASE);
    let text = scoop(&fixture.release(PRERELEASE)).expect("the manifest");
    assert!(text.ends_with("}\n"), "{text}");
    assert!(text.contains("\n    \"version\""), "four spaces: {text}");

    let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(value["version"], PRERELEASE);
    assert_eq!(
        value["architecture"]["64bit"]["extract_dir"],
        bundle::bundle_name(PRERELEASE, Platform::Windows, Arch::X86_64)
    );
    assert_eq!(
        value["autoupdate"]["architecture"]["64bit"]["extract_dir"],
        bundle::bundle_name("$version", Platform::Windows, Arch::X86_64)
    );

    let order = [
        "\"version\"",
        "\"description\"",
        "\"homepage\"",
        "\"license\"",
        "\"notes\"",
        "\"architecture\"",
        "\"bin\"",
        "\"shortcuts\"",
        "\"checkver\"",
        "\"autoupdate\"",
    ];
    let positions: Vec<usize> = order
        .iter()
        .map(|key| {
            text.find(&format!("\n    {key}"))
                .unwrap_or_else(|| panic!("no top-level {key}"))
        })
        .collect();
    assert!(positions.is_sorted(), "{text}");
    let top_level = text.matches("\n    \"").count();
    assert_eq!(top_level, order.len(), "no other top-level key: {text}");
}

#[test]
fn a_missing_archive_is_refused_by_name() {
    let fixture = Fixture::new("missing", VERSION);
    let gone = Asset::MacOsApp(Arch::X86_64).file_name(VERSION);
    std::fs::remove_file(fixture.dir.join(&gone)).expect("remove one");
    let refusal = collect(VERSION, &fixture.dir).expect_err("one is missing");
    assert!(refusal.contains(&gone), "{refusal}");
    for other in Asset::ALL
        .iter()
        .map(|asset| asset.file_name(VERSION))
        .filter(|name| *name != gone)
    {
        assert!(!refusal.contains(&other), "{refusal}");
    }
}

#[test]
fn a_tag_or_a_malformed_version_is_refused() {
    assert!(check_version("0.2.0").is_ok());
    assert!(check_version("0.2.0-beta.1").is_ok());
    let tag = check_version("v0.2.0").expect_err("a tag");
    assert!(tag.contains("0.2.0"), "{tag}");
    for bad in ["", "beta", "0.2.0\"", "0.2.0 ", "0.2.0#{x}", "0.2/0"] {
        assert!(check_version(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn every_manifest_names_the_website_as_its_homepage() {
    let fixture = Fixture::new("homepage", VERSION);
    let release = fixture.release(VERSION);
    let scoop: serde_json::Value =
        serde_json::from_str(&scoop(&release).expect("the manifest")).expect("JSON");
    assert_eq!(scoop["homepage"], HOMEPAGE);
    assert_eq!(
        string_after(&cask(&release).expect("the cask"), "homepage"),
        HOMEPAGE
    );
    assert_eq!(string_after(&formula(&release), "homepage"), HOMEPAGE);
}

#[test]
fn the_formula_class_is_homebrews_name_for_the_package() {
    assert_eq!(class_name("sunlit-earth"), "SunlitEarth");
    let fixture = Fixture::new("class", VERSION);
    assert!(formula(&fixture.release(VERSION)).starts_with("class SunlitEarth < Formula\n"));
}

#[test]
fn the_license_is_the_workspaces() {
    let manifest = std::fs::read_to_string(crate::store::repo_root().join("Cargo.toml"))
        .expect("the workspace manifest");
    let file: toml::Value = toml::from_str(&manifest).expect("TOML");
    assert_eq!(
        file["workspace"]["package"]["license"].as_str(),
        Some(LICENSE)
    );
}

#[test]
fn the_bundle_identifier_is_the_info_plists() {
    let plist = std::fs::read_to_string(crate::store::repo_root().join(bundle::INFO_PLIST))
        .expect("the plist template");
    assert!(
        plist.contains(&format!("<string>{BUNDLE_ID}</string>")),
        "{plist}"
    );
}

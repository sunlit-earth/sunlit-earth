//! What a bundle is called and what goes where in it.

use std::path::{Path, PathBuf};

use crate::commands::{bake_icon, bake_licenses};
use crate::guest::textures;
use crate::release::platform::{Arch, Package, Platform};

/// The package the bundle is named after, which is also the binary's stem.
pub const PACKAGE: &str = "sunlit-earth";

/// The licence the workspace declares, as a file at the repository root.
pub const LICENSE: &str = "LICENSE";

/// The record, written beside the archives and not inside them.
pub const RECORD: &str = "build-info.json";

/// The macOS bundle's own directory name, which is what a user sees in Finder
/// and double-clicks.
pub const APP_DIR: &str = "Sunlit Earth.app";

/// The readme at the top of every bundle, beside the executable or the `.app`.
pub const README: &str = "README.txt";

/// Where a platform's readme is in the repository. macOS has one for both of
/// its packages, since it is what explains the choice between them.
pub fn readme_source(platform: Platform) -> String {
    format!("assets/readme/{}.txt", platform.slug())
}

/// The `Info.plist` the bundle is assembled from, relative to the repository
/// root. Every value in it is fixed but the version.
pub const INFO_PLIST: &str = "assets/macos/Info.plist";

/// What the template carries where the workspace version goes.
pub const VERSION_PLACEHOLDER: &str = "@VERSION@";

/// The two archive formats, one per target.
///
/// Each target gets what its own users expect rather than one format for both:
/// a zip is what Windows opens with no tool at all, and a tarball is what a
/// Linux user reaches for and what carries a file mode in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    TarGz,
}

impl Format {
    pub fn of(platform: Platform) -> Self {
        match platform {
            Platform::Windows => Self::Zip,
            // A tarball and deliberately not a zip: it is what a tester
            // unpacks in Terminal, past Gatekeeper. The `.app` is the zip.
            Platform::Linux | Platform::MacOs => Self::TarGz,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
        }
    }
}

/// Where one file's bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A file on the host: the binary this run built, or something the
    /// repository ships.
    File(PathBuf),
    /// Bytes this run made, which is the macOS `Info.plist` and nothing else,
    /// because its version is not known until the manifest is read.
    Made(Vec<u8>),
}

/// One file in the bundle: where it sits, and what it is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its path inside the bundle's top-level directory, with forward slashes.
    /// Both archive formats want them that way, and it is what the read-back
    /// comparison is made in.
    pub path: String,
    pub source: Source,
    /// Whether the tarball's header says 0755. Without it the first thing a
    /// Linux user does is `chmod +x`.
    pub executable: bool,
}

impl Item {
    /// A file copied from the host.
    fn file(path: impl Into<String>, source: impl Into<PathBuf>, executable: bool) -> Self {
        Self {
            path: path.into(),
            source: Source::File(source.into()),
            executable,
        }
    }

    /// A file this run wrote the bytes of.
    fn made(path: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            path: path.into(),
            source: Source::Made(bytes),
            executable: false,
        }
    }
}

/// A bundle assembled on disk, waiting to be staged and archived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundled {
    /// The one directory an unpack produces.
    pub name: String,
    /// Where that directory is on the host.
    pub root: PathBuf,
    pub items: Vec<Item>,
}

/// The host paths a bundle is assembled from.
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    pub repo: &'a Path,
    /// The release binary, as it came back from the builder.
    pub exe: &'a Path,
    /// The repository's `textures/`, which decision 33 makes the condition for
    /// there being a bundle at all: without the assets it would promise a
    /// release and render a grid.
    pub textures: &'a Path,
}

/// The bundle's own name, which is also the one directory an unpack produces.
///
/// From the workspace `Cargo.toml`'s version rather than from `git describe`:
/// this repository has no tags, so `describe` is a bare hash and
/// `sunlit-earth-4b4cb2e-windows.zip` tells a user nothing. The hash is inside,
/// in the record. The architecture is in the name because one release carries
/// more than one per platform.
pub fn bundle_name(version: &str, platform: Platform, arch: Arch) -> String {
    format!(
        "{PACKAGE}-{version}-{}-{}{}",
        platform.slug(),
        arch.slug(),
        Package::Plain.suffix(platform)
    )
}

/// Which writer and reader one package of one platform uses.
///
/// The `.app` is always a zip, because `ditto` writes one and because that is
/// what macOS itself hands round; the plain layout takes whatever its platform's
/// users open without a tool.
pub fn archive_format(platform: Platform, package: Package) -> Format {
    match package {
        Package::Plain => Format::of(platform),
        Package::App => Format::Zip,
    }
}

/// Named for the release rather than for the `.app` inside it: a download
/// called `Sunlit Earth.app.zip` says nothing about which version it is.
pub fn app_archive_name(version: &str, arch: Arch) -> String {
    format!("{}.zip", app_bundle_name(version, arch))
}

/// The directory the `.app` zip unpacks to, which holds the `.app` and the
/// readme.
pub fn app_bundle_name(version: &str, arch: Arch) -> String {
    format!(
        "{PACKAGE}-{version}-{}-{}{}",
        Platform::MacOs.slug(),
        arch.slug(),
        Package::App.suffix(Platform::MacOs)
    )
}

/// What the `.app` zip's directory holds: the `.app` from [`app_layout`] and
/// the readme beside it, where Finder shows it.
pub fn app_package_layout(sources: &Sources, version: &str) -> Result<Vec<Item>, String> {
    let mut items: Vec<Item> = app_layout(sources, version)?
        .into_iter()
        .map(|item| Item {
            path: format!("{APP_DIR}/{}", item.path),
            ..item
        })
        .collect();
    items.push(readme(Platform::MacOs, sources));
    Ok(items)
}

fn readme(platform: Platform, sources: &Sources) -> Item {
    Item::file(README, sources.repo.join(readme_source(platform)), false)
}

/// What the `.app` holds, in the order it is assembled.
///
/// The layout Apple's bundle format fixes: the executable at `Contents/MacOS/`,
/// everything it reads at `Contents/Resources/`, and the property list that
/// names them both at `Contents/`. `resolve_textures_dir` finds
/// `Contents/Resources/textures` by walking up from the executable, which is
/// the one candidate this layout needed adding.
///
/// `CFBundleShortVersionString` is what a user is shown, so the version is
/// substituted here rather than left to a build step. Apple allows digits and
/// periods only in both version keys, so a prerelease or build suffix is cut:
/// `0.6.0-beta.1` goes in as `0.6.0`. Nothing compares the keys; the update
/// check compares the version compiled into the binary.
pub fn app_layout(sources: &Sources, version: &str) -> Result<Vec<Item>, String> {
    let template_path = sources.repo.join(INFO_PLIST);
    let template = std::fs::read_to_string(&template_path)
        .map_err(|e| format!("cannot read {}: {e}", template_path.display()))?;
    if !template.contains(VERSION_PLACEHOLDER) {
        return Err(format!(
            "{} carries no {VERSION_PLACEHOLDER}, so the bundle would be named after \
             no version at all",
            template_path.display()
        ));
    }
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    let plist = template.replace(VERSION_PLACEHOLDER, numeric);

    let resources = "Contents/Resources";
    let mut items = vec![
        Item::made("Contents/Info.plist", plist.into_bytes()),
        Item::file(format!("Contents/MacOS/{PACKAGE}"), sources.exe, true),
        Item::file(
            format!("{resources}/{}", bake_icon::ICNS_FILE),
            sources
                .repo
                .join(bake_icon::BAKED_DIR)
                .join(bake_icon::ICNS_FILE),
            false,
        ),
    ];
    for name in textures::bundle_texture_files() {
        items.push(Item::file(
            format!("{resources}/textures/{name}"),
            sources.textures.join(&name),
            false,
        ));
    }
    items.push(Item::file(
        format!("{resources}/{LICENSE}"),
        sources.repo.join(LICENSE),
        false,
    ));
    items.push(Item::file(
        format!("{resources}/{}", bake_licenses::NOTICES_NAME),
        sources.repo.join(bake_licenses::NOTICES_PATH),
        false,
    ));
    Ok(items)
}

/// The archive's file name, which is the bundle's name plus its format.
pub fn archive_name(version: &str, platform: Platform, arch: Arch) -> String {
    format!(
        "{}.{}",
        bundle_name(version, platform, arch),
        Format::of(platform).extension()
    )
}

/// The version out of the workspace manifest's `[workspace.package]`.
///
/// Not `env!("CARGO_PKG_VERSION")`, which is the version of the tree the xtask
/// binary was compiled from and not necessarily the one being built.
pub fn parse_version(manifest: &str) -> Result<String, String> {
    let file: toml::Value = toml::from_str(manifest)
        .map_err(|e| format!("the workspace manifest does not parse: {e}"))?;
    file.get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            "the workspace manifest has no [workspace.package] version, which is \
             what a bundle is named after"
                .to_owned()
        })
}

/// Read it from a repository root.
pub fn version(repo: &Path) -> Result<String, String> {
    let path = repo.join("Cargo.toml");
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_version(&text)
}

/// What the bundle holds, in the order it is assembled.
///
/// A Windows bundle carries no install kit, and the asymmetry is deliberate:
/// there is nothing to install there, because the icon is a resource inside the
/// exe and there is no menu entry to place. On Linux `install-user.sh` exists
/// exactly for somebody holding a binary and no package, and it reads the entry
/// and the icons by a path relative to itself, so the three keep the layout the
/// repository gives them.
pub fn layout(platform: Platform, sources: &Sources) -> Vec<Item> {
    let mut items = vec![Item::file(
        exe_name(platform).to_owned(),
        sources.exe.to_path_buf(),
        true,
    )];
    items.push(readme(platform, sources));

    for name in textures::bundle_texture_files() {
        items.push(Item::file(
            format!("textures/{name}"),
            sources.textures.join(&name),
            false,
        ));
    }

    items.push(Item::file(
        LICENSE.to_owned(),
        sources.repo.join(LICENSE),
        false,
    ));
    items.push(Item::file(
        bake_licenses::NOTICES_NAME.to_owned(),
        sources.repo.join(bake_licenses::NOTICES_PATH),
        false,
    ));

    if platform == Platform::Linux {
        let linux = sources.repo.join("assets").join("linux");
        let icon = sources.repo.join("assets").join("icon");
        items.push(Item::file(
            "assets/linux/install-user.sh".to_owned(),
            linux.join("install-user.sh"),
            true,
        ));
        items.push(Item::file(
            "assets/linux/sunlit-earth.desktop".to_owned(),
            linux.join("sunlit-earth.desktop"),
            false,
        ));
        items.push(Item::file(
            format!("assets/icon/{}.svg", bake_icon::ICON_NAME),
            icon.join(format!("{}.svg", bake_icon::ICON_NAME)),
            false,
        ));
        // Named through the bake's own list rather than by walking the baked
        // directory, so a bundle carries exactly what the bake writes and a
        // size that appeared on one side and not the other fails a test here.
        let baked = sources.repo.join(bake_icon::BAKED_DIR);
        for size in bake_icon::HICOLOR_SIZES {
            let relative = bake_icon::hicolor_path(size);
            items.push(Item::file(
                format!(
                    "assets/icon/baked/{}",
                    relative.to_string_lossy().replace('\\', "/")
                ),
                baked.join(relative),
                false,
            ));
        }
    }

    items
}

/// The binary's name inside the bundle, inside a guest and in the dist
/// directory.
pub fn exe_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Windows => "sunlit-earth.exe",
        Platform::Linux | Platform::MacOs => "sunlit-earth",
    }
}

#[cfg(test)]
mod tests;

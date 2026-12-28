//! The release file, `releases/v1.json`, and what the app makes of it.
//!
//! Every release of the app follows the same six rules from the first one,
//! which is what lets the file grow without a `v2`: unknown fields are ignored,
//! an entry that cannot be read is skipped, a stable build ignores prereleases,
//! the version on offer is the greatest considered one above the app's own,
//! what changed runs from there down to the app's own, and a body over
//! [`BODY_LIMIT`] is a failed check. `docs/plans/2026-11-22-update-check-plan.md` has the format.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use semver::Version;
use serde_json::Value;
use time::Date;
use time::macros::format_description;

/// The largest body a check accepts.
pub const BODY_LIMIT: u64 = 256 * 1024;

/// One archive of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// As the file gives it, `None` when it had none.
    pub url: Option<String>,
    /// In bytes.
    pub size: Option<u64>,
}

/// One entry of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub date: Option<Date>,
    /// The release's page as the file gives it, `None` when it had none.
    pub notes: Option<String>,
    pub highlights: Vec<String>,
    /// By the keys [`asset_key`] makes.
    pub assets: BTreeMap<String, Asset>,
}

/// Every readable entry of the file, in the file's order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Feed {
    pub releases: Vec<Release>,
}

/// A newer version than the running one, and every release on the way to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// Newest first: the version on offer, then each considered release above
    /// the running one. Never empty.
    pub releases: Vec<Release>,
}

impl Offer {
    /// The version on offer.
    pub fn latest(&self) -> &Release {
        &self.releases[0]
    }
}

/// What the file says about the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    UpToDate,
    Available(Offer),
}

/// Read a body, skipping what cannot be read.
///
/// Fails only for a body over [`BODY_LIMIT`], one that is not JSON, or one
/// without a `releases` list: there is nothing to skip to in those.
pub fn parse(body: &[u8]) -> Result<Feed, String> {
    if body.len() as u64 > BODY_LIMIT {
        return Err(format!(
            "the release file is {} bytes, more than the {BODY_LIMIT} a check accepts",
            body.len()
        ));
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| format!("the release file is not valid JSON: {e}"))?;
    let entries = value
        .get("releases")
        .and_then(Value::as_array)
        .ok_or_else(|| "the release file has no list of releases".to_owned())?;
    Ok(Feed {
        releases: entries.iter().filter_map(read_release).collect(),
    })
}

fn read_release(entry: &Value) -> Option<Release> {
    let version = Version::parse(entry.get("version")?.as_str()?).ok()?;
    let date = entry
        .get("date")
        .and_then(Value::as_str)
        .and_then(|text| Date::parse(text, format_description!("[year]-[month]-[day]")).ok());
    let notes = entry
        .get("notes")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let highlights = entry
        .get("highlights")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        });
    let assets =
        entry
            .get("assets")
            .and_then(Value::as_object)
            .map_or_else(BTreeMap::new, |assets| {
                assets
                    .iter()
                    .filter(|(_, asset)| asset.is_object())
                    .map(|(key, asset)| (key.clone(), read_asset(asset)))
                    .collect()
            });
    Some(Release {
        version,
        date,
        notes,
        highlights,
        assets,
    })
}

fn read_asset(asset: &Value) -> Asset {
    Asset {
        url: asset
            .get("url")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        size: asset.get("size").and_then(Value::as_u64),
    }
}

impl Feed {
    /// What the file offers a build of `current`.
    ///
    /// A stable build considers stable releases only and a prerelease build
    /// every release. Versions compare by precedence, so build metadata never
    /// makes one release newer than another, and the first of two entries
    /// with the same precedence is the one kept.
    pub fn verdict(&self, current: &Version) -> Verdict {
        let considers_prereleases = !current.pre.is_empty();
        let mut newer: Vec<&Release> = self
            .releases
            .iter()
            .filter(|release| considers_prereleases || release.version.pre.is_empty())
            .filter(|release| release.version.cmp_precedence(current) == Ordering::Greater)
            .collect();
        newer.sort_by(|a, b| b.version.cmp_precedence(&a.version));
        newer.dedup_by(|a, b| a.version.cmp_precedence(&b.version) == Ordering::Equal);
        if newer.is_empty() {
            Verdict::UpToDate
        } else {
            Verdict::Available(Offer {
                releases: newer.into_iter().cloned().collect(),
            })
        }
    }
}

/// The key of the archive a build for `os` and `arch` is updated from.
///
/// `os` and `arch` as `std::env::consts` spell them; `bundled` is whether the
/// executable runs from inside a macOS `.app`. `None` for a platform no
/// archive is made for.
pub fn asset_key(os: &str, arch: &str, bundled: bool) -> Option<String> {
    match os {
        "windows" | "linux" => Some(format!("{os}-{arch}")),
        "macos" => Some(format!(
            "macos-{arch}-{}",
            if bundled { "app" } else { "terminal" }
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

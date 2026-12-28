//! The config file's schema version and the steps that bring an older file up
//! to it.
//!
//! The steps run on the parsed `[sunlit.earth]` table before serde sees it, so
//! a step can rename a key or change its type as well as move a value: serde
//! would have dropped the first and failed the whole file on the second.

use toml::{Table, Value};
use tracing::{info, warn};

use crate::scene::scene_time::{SceneTime, instant_of_override};

/// One step from the version at its index in [`MIGRATIONS`] to the next.
type Migration = fn(&mut Table, &mut ChangeLog);

const MIGRATIONS: [Migration; 4] = [v0_to_v1, v1_to_v2, v2_to_v3, v3_to_v4];

/// The version this build writes, and the one a file reaches after loading.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the number of steps, which a u32 holds"
)]
pub(crate) const CONFIG_VERSION: u32 = MIGRATIONS.len() as u32;

/// 0.3.0: the seasonal textures made 8192 cheap enough to be the default, and
/// every install starts again from MSAA 2x.
fn v0_to_v1(earth: &mut Table, log: &mut ChangeLog) {
    change_default(
        earth,
        "texture_resolution",
        Value::Integer(4096),
        Value::Integer(8192),
        log,
    );
    override_value(earth, "sample_count", Value::Integer(2), log);
}

/// The cloud settings version 2 shipped with.
const CLOUD_SETTINGS_V2: [(&str, f64); 8] = [
    ("cloud_haze_equator", 0.9),
    ("cloud_haze_pole", 1.3),
    ("cloud_haze_latitude", 55.0),
    ("cloud_haze_band", 25.0),
    ("cloud_floor_land", 0.25),
    ("cloud_gamma_land", 0.5),
    ("cloud_floor_ocean", 0.1),
    ("cloud_gamma_ocean", 0.75),
];

/// Haze removal, and the cloud floor and gamma split into land and ocean.
///
/// The old floor and gamma go, and every file takes the new settings whatever
/// it held: an old floor or gamma tuned without haze removal says nothing about
/// the picture with it. The night opacity, which the haze removal does not
/// touch, moves only from its old default.
fn v1_to_v2(earth: &mut Table, log: &mut ChangeLog) {
    remove_key(earth, "cloud_floor", log);
    remove_key(earth, "cloud_gamma", log);
    for (key, value) in CLOUD_SETTINGS_V2 {
        override_value(earth, key, Value::Float(value), log);
    }
    change_default(
        earth,
        "cloud_opacity_night",
        Value::Float(0.55),
        Value::Float(0.45),
        log,
    );
}

/// The keys of the date and time override that version 3 replaced.
const OVERRIDE_KEYS: [&str; 4] = [
    "use_custom_datetime",
    "custom_hour",
    "custom_day_of_year",
    "custom_year",
];

/// The date and time override becomes the time setting, live or one instant.
///
/// The instant is the one the override drew, from its year, day of the year
/// and hour in UTC exactly as they were read: the day truncated to a whole
/// one and taken through the year's calendar, and a missing value at the
/// default it had. Without the override the time is live, unless the file
/// already names one and holds no override, which only a file written for
/// this version by hand does. The four keys go.
fn v2_to_v3(earth: &mut Table, log: &mut ChangeLog) {
    if earth.contains_key("scene_time") && !earth.contains_key("use_custom_datetime") {
        for key in OVERRIDE_KEYS {
            remove_key(earth, key, log);
        }
        return;
    }
    let number = |key: &str| match earth.get(key) {
        Some(Value::Float(value)) => Some(*value),
        #[expect(
            clippy::cast_precision_loss,
            reason = "an hour, a day of the year or a year"
        )]
        Some(Value::Integer(value)) => Some(*value as f64),
        _ => None,
    };
    let scene_time = if earth.get("use_custom_datetime") == Some(&Value::Boolean(true)) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the casts the override's values went through when it was drawn"
        )]
        let (hour, day_of_year, year) = (
            number("custom_hour").unwrap_or(12.0) as f32,
            number("custom_day_of_year").unwrap_or(1.0) as u16,
            number("custom_year").map_or_else(
                || time::OffsetDateTime::now_utc().year(),
                |year| year as i32,
            ),
        );
        SceneTime::fixed(instant_of_override(hour, day_of_year, year))
    } else {
        SceneTime::Live
    };
    for key in OVERRIDE_KEYS {
        remove_key(earth, key, log);
    }
    override_value(
        earth,
        "scene_time",
        Value::String(scene_time.to_config_string()),
        log,
    );
}

/// The aspect ratio most files were tuned on, which [`v3_to_v4`] converts for.
const TUNED_ASPECT: f64 = 16.0 / 9.0;

/// The sky's default before version 4, across the frame's width, and the one
/// it has since, across the short edge: the same sky on a 16:9 screen to
/// within a hundredth of a degree.
const SKY_FOV_DEFAULT_V3: f64 = 140.0;
const SKY_FOV_DEFAULT_V4: f64 = 86.0;

/// The short edge rule: `sky_fov` and `offset_x` were measured across the
/// frame's width and are measured on its short edge now.
///
/// Both are converted for the 16:9 screen most files were tuned on, so every
/// 16:9 wallpaper is the one it was. The old default sky becomes the new
/// default exactly, in the manner of [`change_default`], rather than the 85.99
/// the conversion gives. `offset_y` keeps its meaning, since a landscape
/// frame's short edge is its height, and so does `camera_fov`, whose lens was
/// already vertical. A missing key stays missing, and a value that is not a
/// number is left for serde to judge.
fn v3_to_v4(earth: &mut Table, log: &mut ChangeLog) {
    convert(earth, "sky_fov", log, |width_fov| {
        if (width_fov - SKY_FOV_DEFAULT_V3).abs() < f64::EPSILON {
            SKY_FOV_DEFAULT_V4
        } else {
            ((width_fov.to_radians() * 0.25).tan() / TUNED_ASPECT)
                .atan()
                .to_degrees()
                * 4.0
        }
    });
    convert(earth, "offset_x", log, |offset| offset * TUNED_ASPECT);
}

/// Replace a number `key` holds with `convert` of it, as a float.
fn convert(earth: &mut Table, key: &str, log: &mut ChangeLog, to: impl Fn(f64) -> f64) {
    let old = match earth.get(key) {
        Some(Value::Float(value)) => *value,
        #[expect(clippy::cast_precision_loss, reason = "a field of view or a pan")]
        Some(Value::Integer(value)) => *value as f64,
        _ => return,
    };
    override_value(earth, key, Value::Float(to(old)), log);
}

/// Take `key` out of the file, when it is there.
fn remove_key(earth: &mut Table, key: &str, log: &mut ChangeLog) {
    if let Some(previous) = earth.remove(key) {
        log.record(key, Some(previous), None);
    }
}

/// One value a step replaced or inserted.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Change {
    /// The version of the step that made the change.
    pub from_version: u32,
    pub key: String,
    /// `None` when the file did not hold the key.
    pub from: Option<Value>,
    /// `None` when the step removed the key.
    pub to: Option<Value>,
}

/// Where the steps record what they change, stamped with the running step's
/// version.
pub(super) struct ChangeLog<'a> {
    from_version: u32,
    changes: &'a mut Vec<Change>,
}

impl ChangeLog<'_> {
    fn record(&mut self, key: &str, from: Option<Value>, to: Option<Value>) {
        self.changes.push(Change {
            from_version: self.from_version,
            key: key.to_owned(),
            from,
            to,
        });
    }
}

/// Move `key` from the default it had to the one it has now, for a file that
/// still holds the old one.
///
/// A file cannot tell an untouched default from the same value chosen on
/// purpose, so both move; any other value stays, one of another TOML type
/// included. A missing key stays missing, since serde fills it with the
/// current default.
fn change_default(earth: &mut Table, key: &str, old: Value, new: Value, log: &mut ChangeLog) {
    if earth.get(key) == Some(&old) {
        earth.insert(key.to_owned(), new.clone());
        log.record(key, Some(old), Some(new));
    }
}

/// Set `key` to `new` whatever the file holds, inserting it when it is missing.
fn override_value(earth: &mut Table, key: &str, new: Value, log: &mut ChangeLog) {
    let previous = earth.insert(key.to_owned(), new.clone());
    if previous.as_ref() != Some(&new) {
        log.record(key, previous, Some(new));
    }
}

/// What a file's top-level `version` says.
#[derive(Debug, PartialEq)]
enum FileVersion {
    /// No `version`: every file written before versions existed.
    Unstamped,
    Stamped(u32),
    /// Anything that is not a non-negative integer.
    Damaged(Value),
}

fn read_version(doc: &Table) -> FileVersion {
    match doc.get("version") {
        None => FileVersion::Unstamped,
        Some(Value::Integer(n)) if *n >= 0 => {
            FileVersion::Stamped(u32::try_from(*n).unwrap_or(u32::MAX))
        }
        Some(other) => FileVersion::Damaged(other.clone()),
    }
}

/// What [`migrate`] did to a file.
#[derive(Debug)]
pub(super) struct Migrated {
    /// The version the file was at before the steps ran.
    pub from_version: u32,
    pub changes: Vec<Change>,
}

impl Migrated {
    /// Whether the file was below this build's version and is now at it.
    pub fn upgraded(&self) -> bool {
        self.from_version < CONFIG_VERSION
    }

    /// Log every change at `info`, so a log from the first start of a new
    /// release says what moved.
    pub fn log(&self, path: &std::path::Path) {
        if !self.upgraded() {
            return;
        }
        info!(
            path = %path.display(),
            from = self.from_version,
            to = CONFIG_VERSION,
            "migrated the config file"
        );
        let shown =
            |value: Option<&Value>| value.map_or_else(|| "missing".to_owned(), ToString::to_string);
        for change in &self.changes {
            let from = shown(change.from.as_ref());
            let to = shown(change.to.as_ref());
            info!(
                step = change.from_version,
                key = change.key,
                from,
                to,
                "config value migrated"
            );
        }
    }
}

/// Bring a parsed file up to [`CONFIG_VERSION`]. Returns the version it was at
/// and what changed.
///
/// A file from a newer build is left alone and loads best effort. A damaged
/// `version` counts as 0, since every step is harmless on a file it does not
/// apply to.
pub(super) fn migrate(doc: &mut Table) -> Migrated {
    let from_version = match read_version(doc) {
        FileVersion::Unstamped => 0,
        FileVersion::Stamped(version) => version,
        FileVersion::Damaged(value) => {
            warn!(version = %value, "the config file's version is not a number, migrating from 0");
            0
        }
    };
    if from_version > CONFIG_VERSION {
        warn!(
            file_version = from_version,
            build_version = CONFIG_VERSION,
            "the config file was written by a newer build, loading what this build knows of it"
        );
        return Migrated {
            from_version,
            changes: Vec::new(),
        };
    }

    let mut changes = Vec::new();
    if let Some(Value::Table(sunlit)) = doc.get_mut("sunlit")
        && let Some(Value::Table(earth)) = sunlit.get_mut("earth")
    {
        for (version, step) in (0..).zip(MIGRATIONS).skip_while(|(v, _)| *v < from_version) {
            step(
                earth,
                &mut ChangeLog {
                    from_version: version,
                    changes: &mut changes,
                },
            );
        }
    }
    doc.insert(
        "version".to_owned(),
        Value::Integer(i64::from(CONFIG_VERSION)),
    );
    Migrated {
        from_version,
        changes,
    }
}

#[cfg(test)]
mod tests;

//! The time bar's side of the window.
//!
//! The bar shows the instant on screen, which is the last frame's while the
//! engine runs an excursion and the time setting's otherwise. Its transport
//! acts on the excursion alone, through `EngineCommand::Excursion`; its
//! tracks, exact entry and Now write the time setting, which a push carries
//! to the engine and which ends any excursion there. Every text the bar shows
//! is formatted here.

mod eclipse;
mod shading;
mod text;
mod transport;

use slint::{ComponentHandle, Model};
use time::OffsetDateTime;

use sunlit_core::engine::EngineCommand;
use sunlit_core::engine::excursion::{ExcursionCommand, ExcursionKind, ExcursionState, TimeStep};
use sunlit_core::scene::camera;
use sunlit_core::scene::datetime;
use sunlit_core::scene::scene_time::SceneTime;
use sunlit_core::scene::sky;

use crate::datetime_fields::{
    display_offset, instant_of_sliders, refresh_datetime_sliders, scene_time_of, set_fixed_time,
    sliders_of, update_datetime_labels, update_solar_time_label,
};
use crate::engine_client::EngineLink;
use crate::window_bridge::read_params_from_window;
use crate::{MainWindow, OverlayHints, RateChoice, SeasonMark, TimeBarView};

use eclipse::{refresh_eclipse, register_eclipse};
use shading::{SHADING_SAMPLES, shading, snap_to_season};
use text::{clock_text, day_and_month, offset_text, rate_label, rate_note, state_text};
use transport::{Action, Transport, default_rate};

pub(crate) use eclipse::{leave_eclipse, leave_eclipse_as, leave_eclipse_for_a_new_day};

const SEASON_NAMES: [&str; 4] = [
    "March equinox",
    "June solstice",
    "September equinox",
    "December solstice",
];

/// Read the window into `SceneParams`, push it to the engine, and show what
/// follows from it in the window.
///
/// This is the only path by which UI changes reach the renderer, so every
/// change callback ends here instead of poking a redraw. The sliders whose
/// number is not their own value read it back from here, which is what
/// keeps a label and the renderer on one curve. The time bar shows the camera
/// and the time setting, so it is refreshed here too.
pub fn push_params(window: &MainWindow, link: &EngineLink) {
    let params = read_params_from_window(window, link.aa_counts());
    window.set_zoom_display_distance(camera::zoom_to_distance(params.camera.zoom));
    window.set_day_gamma_value(params.day_gamma);
    window.set_night_gamma_value(params.night_gamma);
    update_solar_time_label(window);
    link.send(EngineCommand::UpdateParams(Box::new(params)));
    refresh(window);
}

/// The kind the window's radio labels choose.
fn kind_of(view: &TimeBarView) -> ExcursionKind {
    if view.date_kind {
        ExcursionKind::Date
    } else {
        ExcursionKind::Clock
    }
}

/// The transport as the window holds it. A rate never chosen is the kind's
/// default, which is where a session starts.
fn transport(window: &MainWindow) -> Transport {
    let view = window.get_time_bar();
    let kind = kind_of(&view);
    Transport {
        kind,
        rate: if view.rate == 0 {
            default_rate(kind)
        } else {
            view.rate
        },
        running: view.running,
    }
}

/// Whether the bar names the last frame's instant rather than the time
/// setting's: during an excursion, and while the export sheet holds the scene.
fn follows_the_frame(window: &MainWindow) -> bool {
    window.get_time_bar().excursion || window.get_export_sheet_open()
}

/// The instant on screen: the last frame's when the bar follows the frame,
/// the time setting's otherwise.
fn on_screen(window: &MainWindow, now: OffsetDateTime) -> OffsetDateTime {
    if follows_the_frame(window)
        && let Some(SceneTime::Fixed(at)) =
            SceneTime::from_config_string(&window.get_time_frame_instant())
    {
        return at;
    }
    scene_time_of(&window.get_datetime()).instant(now)
}

/// The instant on screen in the displayed zone.
fn local_on_screen(window: &MainWindow, now: OffsetDateTime) -> OffsetDateTime {
    let at = on_screen(window, now);
    at.to_offset(display_offset(window.get_time_zone_utc(), at))
}

/// The fraction of its day a wall time has passed.
fn day_fraction(local: OffsetDateTime) -> f32 {
    let seconds =
        u32::from(local.hour()) * 3600 + u32::from(local.minute()) * 60 + u32::from(local.second());
    #[expect(clippy::cast_precision_loss, reason = "seconds of one day")]
    let fraction = seconds as f32 / 86_400.0;
    fraction
}

/// The fraction of its year a wall time has passed.
fn year_fraction(local: OffsetDateTime) -> f32 {
    (f32::from(local.ordinal() - 1) + day_fraction(local))
        / f32::from(datetime::days_in_year(local.year()))
}

/// Act on the transport and tell the engine. Playback of the date swings the
/// camera of eclipse mode around the globe, so it leaves the mode first.
fn act(window: &MainWindow, link: &EngineLink, action: Action) {
    let (next, command) = transport(window).act(action);
    if matches!(
        command,
        Some(ExcursionCommand::Play {
            kind: ExcursionKind::Date,
            ..
        })
    ) && window.get_camera_position().eclipse_follow
    {
        leave_eclipse(window);
        push_params(window, link);
    }
    let mut view = window.get_time_bar();
    view.rate = next.rate;
    view.date_kind = next.kind == ExcursionKind::Date;
    window.set_time_bar(view);
    if let Some(command) = command {
        link.send(EngineCommand::Excursion(command));
    }
    refresh(window);
}

/// Make `at` the time setting, from a track or exact entry. A new day on
/// screen leaves eclipse mode, whose eclipse is on the day it was.
fn set_time(window: &MainWindow, link: &EngineLink, at: OffsetDateTime) {
    leave_eclipse_for_a_new_day(window, at);
    write_time(window, link, at);
}

/// Make `at` the time setting. The push ends the excursion in the engine when
/// the setting changed, and `End` when it did not; the bar goes back to the
/// setting at once rather than when the engine says so, so the next move of a
/// drag starts from what it set.
fn write_time(window: &MainWindow, link: &EngineLink, at: OffsetDateTime) {
    set_fixed_time(window, at);
    update_datetime_labels(window);
    push_params(window, link);
    let mut view = window.get_time_bar();
    if view.excursion {
        link.send(EngineCommand::Excursion(ExcursionCommand::End));
        view.excursion = false;
        view.running = false;
        window.set_time_bar(view);
    }
    refresh(window);
}

/// The instant at `fraction` along the track of the displayed day or year,
/// the rest of the instant on screen kept.
fn track_instant(window: &MainWindow, year_track: bool, fraction: f32) -> OffsetDateTime {
    let utc = window.get_time_zone_utc();
    let offset_at = |at| display_offset(utc, at);
    let local = local_on_screen(window, OffsetDateTime::now_utc());
    let fraction = fraction.clamp(0.0, 0.99999);
    if year_track {
        let days = datetime::days_in_year(local.year());
        #[expect(clippy::cast_possible_truncation, reason = "a day of one year")]
        let day = (fraction * f32::from(days)).floor() as i64;
        let day = snap_to_season(day, &season_days(local.year(), utc));
        let (hour, _, _) = sliders_of(local, offset_at);
        #[expect(clippy::cast_precision_loss, reason = "a day of one year")]
        instant_of_sliders(hour, (day + 1) as f32, local.year(), offset_at)
    } else {
        let minutes = (fraction * 1440.0).round().min(1439.0);
        instant_of_sliders(
            minutes / 60.0,
            f32::from(local.ordinal()),
            local.year(),
            offset_at,
        )
    }
}

/// The seasons of `year` in the displayed zone, `None` where the ephemeris
/// has no answer.
fn seasons_shown(year: i32, utc: bool) -> Vec<OffsetDateTime> {
    sky::seasons(year).map_or_default(|seasons| {
        seasons
            .iter()
            .map(|&at| at.to_offset(display_offset(utc, at)))
            .collect()
    })
}

/// The days of the year, from 0, the seasons of `year` fall on.
fn season_days(year: i32, utc: bool) -> Vec<i64> {
    seasons_shown(year, utc)
        .iter()
        .map(|at| i64::from(at.ordinal()) - 1)
        .collect()
}

/// What the time setting, which the wallpaper keeps, reads in the displayed
/// zone.
fn wallpaper_text(window: &MainWindow) -> String {
    match scene_time_of(&window.get_datetime()) {
        SceneTime::Live => "The wallpaper keeps live time.".to_owned(),
        SceneTime::Fixed(at) => {
            let local = at.to_offset(display_offset(window.get_time_zone_utc(), at));
            format!(
                "The wallpaper keeps {} {}, {} {}.",
                clock_text(local),
                datetime::zone_label(local.offset()),
                datetime::day_label(local.date()),
                local.year()
            )
        }
    }
}

/// Write what the bar shows from the time setting, the excursion, the last
/// frame and the camera.
pub fn refresh(window: &MainWindow) {
    let now = OffsetDateTime::now_utc();
    let transport = transport(window);
    let mut view = window.get_time_bar();
    let live = !view.excursion && scene_time_of(&window.get_datetime()).is_live();
    let shown = on_screen(window, now);
    let local = local_on_screen(window, now);
    let offset = if live {
        String::new()
    } else {
        offset_text(shown - now)
    };
    let excursion = view.excursion.then_some(ExcursionState {
        running: view.running,
        rate: transport.rate,
        kind: transport.kind,
    });
    let clock = clock_text(local);
    let seconds = if live {
        format!(":{:02}", local.second())
    } else {
        String::new()
    };
    let day = datetime::day_label(local.date());
    view.live = live;
    view.rate = transport.rate;
    view.state_text = state_text(live, excursion, &offset).into();
    view.pill_text = if live {
        format!("{day} \u{b7} {clock}{seconds}")
    } else {
        format!("{day} {} \u{b7} {clock}", local.year())
    }
    .into();
    view.pill_zone = if window.get_time_zone_utc() {
        "UTC"
    } else {
        ""
    }
    .into();
    view.zone_text = datetime::zone_label(local.offset()).into();
    view.time_text = clock.into();
    view.seconds_text = seconds.into();
    view.date_text = format!("{day} {}", local.year()).into();
    view.offset_text = offset.into();
    view.speed_text = rate_label(transport.rate.abs(), transport.kind).into();
    view.speed_note = rate_note(transport.rate, transport.kind).into();
    view.day_fraction = day_fraction(local);
    view.year_fraction = year_fraction(local);
    let position = window.get_camera_position();
    view.sun_fixed = position.sun_fixed;
    refresh_eclipse(window, &mut view, position.eclipse_follow, now);
    view.year = local.year();
    view.month = i32::from(u8::from(local.month()));
    view.day = i32::from(local.day());
    view.hour = i32::from(local.hour());
    view.minute = i32::from(local.minute());
    let hints = window.global::<OverlayHints>();
    hints.set_speed(format!("{} · {}", view.speed_text, view.speed_note).into());
    window.set_time_bar(view);
    hints.set_wallpaper_time(wallpaper_text(window).into());

    refresh_ladder(window, transport);
    refresh_year(window, local);
    if !position.sun_fixed && !position.eclipse_follow {
        refresh_shading(window, local, position.latitude, position.longitude);
    }
}

/// The rulers' dots and the speed list, when the kind changed.
fn refresh_ladder(window: &MainWindow, transport: Transport) {
    let ladder: Vec<i32> = transport
        .kind
        .ladder()
        .iter()
        .map(|&rate| i32::try_from(rate).unwrap_or(i32::MAX))
        .collect();
    if window.get_time_ladder().iter().eq(ladder.iter().copied()) {
        return;
    }
    let choices: Vec<RateChoice> = ladder
        .iter()
        .flat_map(|&rate| [-rate, rate])
        .map(|rate| RateChoice {
            rate,
            label: rate_label(rate, transport.kind).into(),
            note: match transport.kind {
                ExcursionKind::Clock => rate_note(rate, transport.kind).into(),
                ExcursionKind::Date => slint::SharedString::new(),
            },
        })
        .collect();
    window.set_time_ladder(slint::ModelRc::new(slint::VecModel::from(ladder)));
    window.set_time_rates(slint::ModelRc::new(slint::VecModel::from(choices)));
}

/// The date track's month ticks, season marks and eclipse marks, when the
/// displayed year or zone changed.
fn refresh_year(window: &MainWindow, local: OffsetDateTime) {
    let utc = window.get_time_zone_utc();
    let key = format!("{}|{}", local.year(), if utc { "utc" } else { "local" });
    if window.get_time_year_key() == key.as_str() {
        return;
    }
    let days = f32::from(datetime::days_in_year(local.year()));
    let ticks: Vec<f32> = (1..=12_u8)
        .filter_map(|month| time::Month::try_from(month).ok())
        .filter_map(|month| time::Date::from_calendar_date(local.year(), month, 1).ok())
        .map(|first| f32::from(first.ordinal() - 1) / days)
        .collect();
    let shown_seasons = seasons_shown(local.year(), utc);
    eclipse::show_year(window, local.year(), &shown_seasons, &key);
    let seasons: Vec<SeasonMark> = shown_seasons
        .iter()
        .zip(SEASON_NAMES)
        .map(|(&at, name)| SeasonMark {
            fraction: year_fraction(at),
            label: format!(
                "{name} \u{b7} {} {}",
                datetime::day_label(at.date()),
                clock_text(at)
            )
            .into(),
        })
        .collect();
    window.set_time_month_ticks(slint::ModelRc::new(slint::VecModel::from(ticks)));
    window.set_time_seasons(slint::ModelRc::new(slint::VecModel::from(seasons)));
    window.set_time_year_key(key.into());
}

/// The time track's shading, when the displayed day or the point under the
/// camera moved by a degree.
fn refresh_shading(window: &MainWindow, local: OffsetDateTime, latitude: f32, longitude: f32) {
    let utc = window.get_time_zone_utc();
    let day_start = instant_of_sliders(0.0, f32::from(local.ordinal()), local.year(), |at| {
        display_offset(utc, at)
    });
    let key = format!(
        "{}|{}|{}",
        day_start.unix_timestamp(),
        latitude.round(),
        longitude.round()
    );
    if window.get_time_shading_key() == key.as_str() {
        return;
    }
    let colors = shading(day_start, latitude, longitude);
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(
        u32::try_from(SHADING_SAMPLES).unwrap_or(1),
        1,
    );
    for (pixel, [r, g, b]) in buffer.make_mut_slice().iter_mut().zip(colors) {
        *pixel = slint::Rgb8Pixel { r, g, b };
    }
    window.set_time_shading(slint::Image::from_rgb8(buffer));
    window.set_time_shading_key(key.into());
}

/// The engine said what the excursion is now.
pub fn excursion_changed(window: &MainWindow, state: Option<ExcursionState>) {
    let mut view = window.get_time_bar();
    view.excursion = state.is_some();
    view.running = state.is_some_and(|state| state.running);
    if let Some(state) = state {
        view.rate = state.rate;
        view.date_kind = state.kind == ExcursionKind::Date;
    }
    window.set_time_bar(view);
    refresh(window);
}

/// A frame that shows `instant` reached the window.
pub fn frame_shown(window: &MainWindow, instant: OffsetDateTime) {
    window.set_time_frame_instant(SceneTime::fixed(instant).to_config_string().into());
    if follows_the_frame(window) {
        refresh(window);
    }
}

/// Wire the time bar's callbacks.
pub fn register(window: &MainWindow, link: &EngineLink) {
    let longest = ExcursionKind::Clock
        .ladder()
        .len()
        .max(ExcursionKind::Date.ladder().len());
    window.set_time_longest_ladder(i32::try_from(longest).unwrap_or(i32::MAX));
    register_transport(window, link);
    register_setting(window, link);
    register_eclipse(window, link);
    register_labels(window);
    refresh(window);
}

/// The transport's callbacks, which act on the excursion.
fn register_transport(window: &MainWindow, link: &EngineLink) {
    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_toggle_play(move || {
        if let Some(win) = weak.upgrade() {
            act(&win, &engine, Action::Toggle);
        }
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_pause(move || {
        if let Some(win) = weak.upgrade() {
            act(&win, &engine, Action::Pause);
        }
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_rate(move |rate| {
        if let Some(win) = weak.upgrade() {
            act(&win, &engine, Action::Pick(rate));
        }
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_shuttle(move |direction| {
        let Some(win) = weak.upgrade() else {
            return false;
        };
        let action = Action::Shuttle(direction);
        let changes = transport(&win).changes(action);
        act(&win, &engine, action);
        changes
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_reverse(move || {
        if let Some(win) = weak.upgrade() {
            act(&win, &engine, Action::Reverse);
        }
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_kind(move |date| {
        if let Some(win) = weak.upgrade() {
            let kind = if date {
                ExcursionKind::Date
            } else {
                ExcursionKind::Clock
            };
            act(&win, &engine, Action::Kind(kind));
        }
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_skip(move |forward, big| {
        if let Some(win) = weak.upgrade() {
            let step = TimeStep {
                kind: transport(&win).kind,
                forward,
                big,
            };
            if step.kind == ExcursionKind::Date && win.get_camera_position().eclipse_follow {
                leave_eclipse(&win);
                push_params(&win, &engine);
            }
            engine.send(EngineCommand::Excursion(ExcursionCommand::Skip(step)));
        }
    });
}

/// The callbacks that write the time setting: Now, the tracks and exact
/// entry.
fn register_setting(window: &MainWindow, link: &EngineLink) {
    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_now(move || {
        if let Some(win) = weak.upgrade() {
            leave_eclipse(&win);
            let mut settings = win.get_datetime();
            settings.use_custom = false;
            settings.instant = slint::SharedString::new();
            win.set_datetime(settings);
            update_datetime_labels(&win);
            push_params(&win, &engine);
            engine.send(EngineCommand::Excursion(ExcursionCommand::End));
            refresh(&win);
        }
    });

    let engine = link.clone();
    window.on_time_end(move || {
        engine.send(EngineCommand::Excursion(ExcursionCommand::End));
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_track(move |year_track, fraction| {
        if let Some(win) = weak.upgrade() {
            let at = track_instant(&win, year_track, fraction);
            set_time(&win, &engine, at);
        }
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_exact_date(move |year, month, day| {
        let Some(win) = weak.upgrade() else {
            return;
        };
        let date = u8::try_from(month)
            .ok()
            .and_then(|month| time::Month::try_from(month).ok())
            .zip(u8::try_from(day).ok())
            .and_then(|(month, day)| time::Date::from_calendar_date(year, month, day).ok());
        let Some(date) = date else {
            return;
        };
        let utc = win.get_time_zone_utc();
        let offset_at = |at| display_offset(utc, at);
        let (hour, _, _) = sliders_of(local_on_screen(&win, OffsetDateTime::now_utc()), offset_at);
        let at = instant_of_sliders(hour, f32::from(date.ordinal()), date.year(), offset_at);
        set_time(&win, &engine, at);
    });

    let weak = window.as_weak();
    let engine = link.clone();
    window.on_time_exact_time(move |hour, minute| {
        let Some(win) = weak.upgrade() else {
            return;
        };
        let utc = win.get_time_zone_utc();
        let local = local_on_screen(&win, OffsetDateTime::now_utc());
        #[expect(clippy::cast_precision_loss, reason = "a time of day")]
        let hour = (hour.clamp(0, 23) * 60 + minute.clamp(0, 59)) as f32 / 60.0;
        let at = instant_of_sliders(hour, f32::from(local.ordinal()), local.year(), |at| {
            display_offset(utc, at)
        });
        set_time(&win, &engine, at);
    });
}

/// The zone chip, the label tick and the date track's hover label.
fn register_labels(window: &MainWindow) {
    let weak = window.as_weak();
    window.on_time_zone_toggled(move || {
        if let Some(win) = weak.upgrade() {
            win.set_time_zone_utc(!win.get_time_zone_utc());
            refresh_datetime_sliders(&win);
            refresh(&win);
        }
    });

    let weak = window.as_weak();
    window.on_time_tick(move || {
        if let Some(win) = weak.upgrade() {
            refresh(&win);
        }
    });

    let weak = window.as_weak();
    window.on_time_date_at(move |fraction| {
        let Some(win) = weak.upgrade() else {
            return slint::SharedString::new();
        };
        let local = local_on_screen(&win, OffsetDateTime::now_utc());
        let days = datetime::days_in_year(local.year());
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a day of one year"
        )]
        let day = (fraction.clamp(0.0, 0.99999) * f32::from(days)).floor() as u16;
        time::Date::from_ordinal_date(local.year(), day + 1)
            .map_or_default(|date| day_and_month(date).into())
    });
}

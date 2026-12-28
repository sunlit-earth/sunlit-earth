//! What the engine's events do to the window.
//!
//! The engine runs on its own thread and hands out preview frames as pixel
//! buffers. This module parks the newest frame in a mailbox, wakes the event
//! loop once per arrival, and turns whatever is parked into a `slint::Image`.
//! Frames are replaced rather than queued: if the UI thread falls behind, only
//! the newest frame is worth showing, and an unbounded queue of 2 MB buffers is
//! exactly what this crate does not park in memory.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use slint::ComponentHandle;
use tracing::info;

use sunlit_core::cover::{Cover, Signal};
use sunlit_core::display::Monitor;
use sunlit_core::engine::EngineEvent;

use crate::MainWindow;
use crate::displays::{
    SharedMonitors, anchor_index, apply_diagram_to_window, apply_models_to_window, screen_ids,
    set_monitors,
};

/// A rendered preview frame on its way to the UI thread.
struct Frame {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    short_edge: f32,
    instant: time::OffsetDateTime,
}

/// Latest-value mailbox for preview frames, plus the flag that keeps at most
/// one wake-up in flight on the Slint event loop.
#[derive(Default)]
struct PreviewMailbox {
    slot: Mutex<Option<Frame>>,
    wake_pending: AtomicBool,
}

/// Build the engine event callback that feeds a Slint window.
///
/// The returned closure runs on the engine thread; everything it does to the
/// window goes through `invoke_from_event_loop`. `screens` is the window's own
/// monitor list, which a layout change replaces.
pub fn event_forwarder(
    window: &MainWindow,
    screens: &SharedMonitors,
    on_textures_ready: impl Fn() + Send + Sync + 'static,
) -> Arc<dyn Fn(EngineEvent) + Send + Sync> {
    let mailbox = Arc::new(PreviewMailbox::default());
    let weak = window.as_weak();
    let screens = Arc::clone(screens);
    let first_frame = AtomicBool::new(true);

    Arc::new(move |event| match event {
        EngineEvent::PreviewFrame {
            rgba,
            width,
            height,
            short_edge,
            instant,
        } => {
            *mailbox.slot.lock().expect("preview mailbox poisoned") = Some(Frame {
                rgba,
                width,
                height,
                short_edge,
                instant,
            });
            // One wake-up per burst: the closure below always takes whatever is
            // parked, so queueing a second one would only duplicate work.
            if mailbox.wake_pending.swap(true, Ordering::AcqRel) {
                return;
            }
            let mailbox = Arc::clone(&mailbox);
            let weak = weak.clone();
            let announce = first_frame.swap(false, Ordering::Relaxed);
            let _ = slint::invoke_from_event_loop(move || {
                mailbox.wake_pending.store(false, Ordering::Release);
                let parked = mailbox
                    .slot
                    .lock()
                    .expect("preview mailbox poisoned")
                    .take();
                if let (Some(frame), Some(win)) = (parked, weak.upgrade()) {
                    win.set_rendered_image(to_image(&frame));
                    show_framing(&win, &frame);
                    crate::time_bar::frame_shown(&win, frame.instant);
                    if announce {
                        println!("SIGNAL:first_frame_rendered");
                    }
                }
            });
        }
        EngineEvent::Status(text) => {
            crate::signals::signal(&format!("loading_text {text}"));
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    win.set_loading_text(text.into());
                }
            });
        }
        EngineEvent::AutoRefreshPaused(paused_by) => show_pause(&weak, paused_by.as_ref()),
        EngineEvent::TexturesReady => {
            on_textures_ready();
            let _ = slint::invoke_from_event_loop(crate::export::textures_ready);
        }
        EngineEvent::MonitorsChanged(monitors) => {
            // The count first, so the suite can wait for the reaction instead
            // of sleeping and hoping. In the voice of `wallpaper_set`.
            crate::signals::signal(&format!("displays_changed monitors={}", monitors.len()));
            let weak = weak.clone();
            let screens = Arc::clone(&screens);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    // The stored anchor rather than the row the combo is on: a
                    // screen that was unplugged shows as automatic, and this is
                    // what puts its own row back when it returns.
                    let stored = sunlit_core::config::load_config().anchor_monitor;
                    replace_monitors(&win, &screens, monitors, &stored);
                }
            });
        }
        EngineEvent::WallpaperSet(Ok(note)) => {
            info!("wallpaper updated");
            // What the desktop could not do is not a failure and does not go to
            // the error path, but it is the one thing the person looking at
            // three identical screens wants to read.
            if !note.is_empty() {
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = weak.upgrade() {
                        win.set_loading_text(note.into());
                    }
                });
            }
            crate::signals::signal("wallpaper_set");
        }
        EngineEvent::WallpaperSet(Err(e)) => {
            tracing::error!("wallpaper update failed: {e}");
            crate::signals::signal("wallpaper_failed");
        }
        // The engine's own publish gate waits for the layer's first answer,
        // so no wallpaper the running app asks for needs this event. The
        // export sheet does, since its exports are not publishes; the
        // one-shot commands read it to say why a picture has no clouds.
        EngineEvent::CloudsSettled { .. } => {
            crate::export::CLOUDS.settled.store(true, Ordering::Relaxed);
            let _ = slint::invoke_from_event_loop(crate::export::clouds_settled);
        }
        EngineEvent::Excursion(state) => {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    crate::time_bar::excursion_changed(&win, state);
                }
            });
        }
    })
}

/// Show in the window what the auto-refresh waits for, or that it does not.
fn show_pause(window: &slint::Weak<MainWindow>, paused_by: Option<&Cover>) {
    let reason = paused_by.map_or_else(String::new, pause_reason);
    let window = window.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(win) = window.upgrade() {
            win.set_auto_refresh_pause_reason(reason.into());
        }
    });
}

/// Why the auto-refresh is paused, as the hover text says it.
fn pause_reason(cover: &Cover) -> String {
    let application = cover.application.as_deref().map_or_else(
        || "another application".to_owned(),
        |name| {
            let stem = name.len().saturating_sub(4);
            match name.get(stem..) {
                Some(end) if stem > 0 && end.eq_ignore_ascii_case(".exe") => {
                    name[..stem].to_owned()
                }
                _ => name.to_owned(),
            }
        },
    );
    match cover.signal {
        Signal::FullScreenState | Signal::Geometry | Signal::ExclusiveDirect3D => {
            format!("{application} is in full screen")
        }
        Signal::PresentationMode => "Windows is in presentation mode".to_owned(),
        Signal::IdleInhibited => format!("{application} is keeping the screen awake"),
    }
}

/// Copy a frame into a Slint image.
fn to_image(frame: &Frame) -> slint::Image {
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &frame.rgba,
        frame.width,
        frame.height,
    );
    slint::Image::from_rgba8(buffer)
}

/// Tell the window how the frame it now shows was framed, so the frame guides
/// and the slow drag follow the frame on screen rather than the panel.
fn show_framing(window: &MainWindow, frame: &Frame) {
    let int = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
    window.set_frame_width(int(frame.width));
    window.set_frame_height(int(frame.height));
    window.set_frame_short_edge(frame.short_edge);
}

/// Rebuild the Displays group around a layout that changed, and say which row
/// the screen combo was put back on.
///
/// The row is returned rather than only set, because the write that sticks is
/// the second of [`crate::ui_callbacks::set_combobox_indices`], which lands
/// after Slint has processed the model change and therefore after this function
/// returns. A test with no event loop has nothing else to assert against.
///
/// `stored_anchor` is the id in the config file, which is written the moment the
/// plan changes and is therefore the anchor the engine is planning with. A
/// screen that comes back gets its row back; one that is gone shows as the
/// automatic row and the stored id is left alone.
///
/// Redrawing the diagram is also what hides the group when one screen is left
/// and shows it again when a second returns, since the group is bound to the
/// tile count.
pub fn replace_monitors(
    window: &MainWindow,
    screens: &SharedMonitors,
    monitors: Vec<Monitor>,
    stored_anchor: &str,
) -> i32 {
    // The rows first: replacing a combo's model is what can move its index, and
    // this one is putting four of them back where they already were.
    let mut indices = crate::ui_callbacks::ComboIndices::of_window(window);
    apply_models_to_window(window, &monitors);
    let row = anchor_index(&screen_ids(&monitors), stored_anchor);
    indices.display_anchor = row;
    crate::ui_callbacks::set_combobox_indices(&window.as_weak(), indices);
    let stored = (!stored_anchor.trim().is_empty()).then_some(stored_anchor);
    apply_diagram_to_window(window, &monitors, stored);
    set_monitors(screens, monitors);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(application: Option<&str>, signal: Signal) -> Cover {
        Cover {
            application: application.map(str::to_owned),
            pid: None,
            monitor: None,
            signal,
        }
    }

    #[test]
    fn the_pause_reason_names_the_application_without_its_extension() {
        for (name, shown) in [("vlc.exe", "vlc"), ("VLC.EXE", "VLC"), ("vlc", "vlc")] {
            assert_eq!(
                pause_reason(&cover(Some(name), Signal::Geometry)),
                format!("{shown} is in full screen")
            );
        }
    }

    #[test]
    fn the_pause_reason_does_without_a_name() {
        assert_eq!(
            pause_reason(&cover(None, Signal::FullScreenState)),
            "another application is in full screen"
        );
    }

    #[test]
    fn an_idle_inhibitor_is_not_called_full_screen() {
        let reason = pause_reason(&cover(Some("vlc"), Signal::IdleInhibited));
        assert!(!reason.contains("full screen"), "{reason}");
        assert!(reason.contains("vlc"), "{reason}");
    }
}

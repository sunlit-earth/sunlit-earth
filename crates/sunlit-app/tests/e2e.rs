//! End-to-end render export tests for the Sunlit Earth binary.
//!
//! All tests are marked `#[ignore]` because they require a desktop environment
//! and GPU. Run with `cargo test --test e2e -- --ignored`.

use std::fs;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use image::GenericImageView;
use serial_test::serial;
use sunlit_core::assets::tiles::{PackKind, pack_path};
use sunlit_earth::ipc::{DisplaysSignal, Windowing};

mod common;

use common::cloud_stub::{cloud_fixture_jpeg, spawn_cloud_stub, wait_for_downloads};
use common::feed_stub::{feed_listing, spawn_feed_stub};
use common::pixels::{
    assert_blue, assert_greenish, assert_ice, assert_night_land, assert_night_ocean,
    assert_space_corner, assert_yellowish, rgb_at,
};
use common::process::{
    AUTOSTART_OPT_IN, ChildGuard, PUBLISH, READY, REPORT_SECTIONS, Ready, SHUTDOWN, SIGNAL_REPLY,
    Spawn, StderrWatcher, StdoutWatcher, TEXTURE_RESOLUTION, TempDirGuard, WALLPAPER_OPT_IN,
    WALLPAPER_PLATFORM, app_command, assert_no_error_lines, autostart_target, fixture,
    isolated_config_path, memory_report, mib, parse_memory_entries, published_wallpaper_files,
    query_memory, quit_and_expect_clean_exit, send_ipc_command, skip_case, tray_supported,
    unique_socket_name, wait_with_timeout, wallpaper_supported,
};
use common::window_rect::{Key, MainWindow};

#[cfg(target_os = "linux")]
use common::desktop_linux::assert_the_desktop_holds_the_wallpaper;
use common::desktop_linux::{
    a_layout_change_this_session_can_make, plasmashell_answers, plasmashell_pid,
    the_window_manager_holds_a_window_of, xrandr,
};

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Every image a publish wrote is one this session has somewhere to put.
///
/// The count is the desktop's business and differs per backend, but the sizes
/// are not: a wallpaper is either one screen's own resolution or the bounding
/// box of all of them, and anything else is an image the desktop is going to
/// scale for itself. This is the assertion that a two-screen session got two
/// screens' worth of pixels rather than the primary's twice.
fn assert_the_files_match_the_layout(files: &[std::path::PathBuf]) {
    let monitors = sunlit_core::display::monitors().unwrap_or_default();
    let canvas = sunlit_core::display::layout::bounds_of(&monitors);
    let mut sizes: Vec<(u32, u32)> = monitors.iter().map(|m| (m.width, m.height)).collect();
    if let Some(canvas) = canvas {
        sizes.push((canvas.width, canvas.height));
    }
    for file in files {
        let image =
            image::open(file).unwrap_or_else(|e| panic!("{} is not a PNG: {e}", file.display()));
        let size = (image.width(), image.height());
        if sizes.is_empty() {
            // A session with no display to ask renders at the documented
            // default size, which is what this run cannot check against a
            // layout it does not have.
            println!("no monitors to check {} ({size:?}) against", file.display());
            continue;
        }
        assert!(
            sizes.contains(&size),
            "{} is {size:?}, which is neither a screen of this session nor the \
             box around them ({sizes:?})",
            file.display()
        );
    }
    println!(
        "the publish wrote {} image(s) for {} screen(s)",
        files.len(),
        monitors.len()
    );
}

#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_binary_exists() {
    let command = app_command();
    let path = std::path::Path::new(command.get_program());
    assert!(
        path.exists(),
        "binary not found at {} — was the project built?",
        path.display()
    );
}

#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_render_and_exit() {
    /// A cold-cache 800x800 render, the first frame's tile packs built
    /// included, on the software adapter of a guest.
    const RENDER: Duration = Duration::from_mins(1);

    let temp_dir = TempDirGuard::new();
    let output_path = temp_dir.path().join("render.png");
    let config_path = fixture("e2e_config.toml");
    // A cache directory of its own, so this case builds the first frame's tile
    // packs rather than inheriting a warm cache from whichever case ran first.
    // The memory profile asserted on below is the profile of a run that builds
    // them.
    let cache_dir = temp_dir.path().join("cache");

    // The render subcommand is the one start with no socket to answer on, so it
    // is spawned by hand. The watchers are not optional even so: a minute of
    // `--log-level debug` into a pipe nobody reads is how a child blocks on a
    // write and a case fails as a timeout naming nothing.
    let mut guard = ChildGuard::new(
        app_command()
            .env("SUNLIT_EARTH_NO_CLOUDS", "1")
            .env("SUNLIT_EARTH_CACHE_DIR", &cache_dir)
            .args([
                "--log-level",
                "debug",
                "--texture-resolution",
                TEXTURE_RESOLUTION,
                "render",
                "--output",
                output_path.to_str().expect("non-UTF-8 temp path"),
                "--width",
                "800",
                "--height",
                "800",
                "--config",
                config_path.to_str().expect("non-UTF-8 fixture path"),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to spawn sunlit-earth binary"),
    );
    let child = guard.child_mut();
    let _stdout_watcher = StdoutWatcher::new(child);
    let stderr_watcher = StderrWatcher::new(child);

    let output = wait_with_timeout(guard.take(), RENDER);
    let stderr_lines = stderr_watcher.into_lines();
    let stderr_text = stderr_lines.join("\n");

    assert!(
        output.status.success(),
        "process exited with non-zero status: {:?}\nstderr:\n{stderr_text}",
        output.status
    );

    assert!(
        output_path.exists(),
        "render output file was not created at {}",
        output_path.display()
    );
    let file_size = fs::metadata(&output_path)
        .expect("failed to read render output metadata")
        .len();
    assert!(file_size > 0, "render output file is empty (0 bytes)");

    let img = image::open(&output_path).expect("failed to decode render output PNG");

    let (width, height) = img.dimensions();
    assert_eq!(width, 800, "render output width mismatch");
    assert_eq!(height, 800, "render output height mismatch");

    // The fixture config places the camera at lon=11, lat=48 (Central Europe)
    // at 17:00 UTC on the summer solstice, so the terminator runs through
    // eastern Europe with India and Tibet in night, which is what the sample
    // coordinates below mean.
    let rgba = img.to_rgba8();

    assert_space_corner(&rgba, false, false, "top-left corner");
    assert_space_corner(&rgba, true, false, "top-right corner");
    assert_space_corner(&rgba, false, true, "bottom-left corner");
    assert_space_corner(&rgba, true, true, "bottom-right corner");

    assert_greenish(rgb_at(&rgba, 400, 400), "center (Central Europe)");
    assert_yellowish(rgb_at(&rgba, 420, 560), "Sahara");
    assert_blue(rgb_at(&rgba, 250, 400), "Atlantic Ocean");
    assert_ice(rgb_at(&rgba, 300, 175), "Greenland");
    assert_night_ocean(rgb_at(&rgba, 730, 500), "Indian Ocean (night)");
    assert_night_land(rgb_at(&rgba, 730, 300), "Tibet (night)");

    assert_no_error_lines(&stderr_lines);

    assert!(
        stderr_text.contains("first frame rendered"),
        "stderr does not contain 'first frame rendered':\n{stderr_text}"
    );

    let mem = parse_memory_entries(&stderr_text);
    assert!(
        !mem.is_empty(),
        "no memory usage entries found in stderr (is log level debug?)"
    );

    if let Some(entry) = mem.iter().find(|e| e.context == "after window creation") {
        assert!(
            entry.rss_mb < 300.0,
            "early memory too high: {:.0} MB at '{}' (expected < 300 MB)",
            entry.rss_mb,
            entry.context
        );
    }

    let peak = mem.iter().map(|e| e.peak_rss_mb).fold(0.0f64, f64::max);
    let exit = mem.iter().rev().find(|e| e.context == "before exit");
    println!(
        "render: peak RSS {peak:.0} MB, RSS at exit {} MB",
        exit.map_or_else(|| "unknown".to_owned(), |e| format!("{:.0}", e.rss_mb))
    );
    assert!(
        peak < 800.0,
        "peak RSS too high: {peak:.0} MB (expected < 800 MB)"
    );

    if let Some(entry) = exit {
        assert!(
            entry.rss_mb < 800.0,
            "exit memory too high: {:.0} MB (expected < 800 MB)",
            entry.rss_mb
        );
        // Only where there was something to settle. `peak_rss_mb` is this
        // process's own high-water mark, so `rss <= peak` holds by
        // construction and the comparison asks whether the decode's memory came
        // back before the last sample. With nothing decoded the profile is flat
        // and the last sample is the high-water mark itself, so the comparison
        // is a number against itself and the numbers are printed instead.
        if mem.iter().any(|e| e.context == "after texture decode") {
            assert!(
                entry.rss_mb < peak,
                "memory did not settle: exit RSS {:.0} MB >= peak {:.0} MB",
                entry.rss_mb,
                peak
            );
        } else {
            println!(
                "no surface texture was decoded, so there was nothing to settle: \
                 {:.0} MB at exit against a {peak:.0} MB peak",
                entry.rss_mb
            );
        }
    }
}

#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_tray_mode_ipc_lifecycle() {
    if !tray_supported() {
        skip_case(
            "test_tray_mode_ipc_lifecycle",
            "--tray-start hidden needs tray mode, and this session hosts no tray",
        );
        return;
    }
    let socket_name = unique_socket_name();

    // Waiting for the deferred hide is what `Ready::HiddenWindow` is: it fires
    // via `Timer::single_shot(ZERO)` once the event loop starts, and a
    // show-window sent before it races the timer that hides the window.
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name)
        .args(["--tray-start", "hidden"])
        .ready(Ready::HiddenWindow)
        .start();

    // A hidden window fires no Slint rendering callback, so the window has to
    // be shown before a frame can be waited for.
    send_ipc_command(&socket_name, "show-window");
    stdout_watcher.wait_for_signal("window_shown", SIGNAL_REPLY);
    stdout_watcher.wait_for_signal("first_frame_rendered", READY);

    send_ipc_command(&socket_name, "hide-window");
    stdout_watcher.wait_for_signal("window_hidden", SIGNAL_REPLY);

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    let stderr = stderr_watcher.lines().join("\n");
    assert!(
        stderr.contains("startup mode: tray"),
        "stderr missing 'startup mode: tray':\n{stderr}"
    );
    assert!(
        stderr.contains("ipc listener ready"),
        "stderr missing 'ipc listener ready':\n{stderr}"
    );
    assert!(
        stderr.contains("quit_event_loop"),
        "stderr missing 'quit_event_loop':\n{stderr}"
    );
}

/// Find the app's session-end listener window and check it belongs to `pid`.
///
/// Unlike the rest of the suite this case is `cfg`-gated rather than skipped at
/// runtime: the messages Windows sends before a reboot are Win32 calls, so the
/// body does not compile anywhere else. The decision they drive is unit-tested
/// on every platform in `session_end`.
#[cfg(windows)]
fn find_session_listener(pid: u32, timeout: Duration) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

    let class: Vec<u16> = sunlit_earth::session_end::CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: a NUL-terminated class name that outlives the call, and a
        // null window name, which means "any title".
        #[allow(unsafe_code)]
        let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
        if !hwnd.is_null() {
            let mut owner = 0u32;
            // SAFETY: a window handle just returned by FindWindowW and a
            // writable u32 for the process id.
            #[allow(unsafe_code)]
            unsafe {
                GetWindowThreadProcessId(hwnd, &raw mut owner);
            }
            assert_eq!(owner, pid, "the listener window belongs to another process");
            return hwnd as isize;
        }
        assert!(
            Instant::now() < deadline,
            "no session-end listener window appeared"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A reboot, as Windows conducts it: ask, then tell.
#[cfg(windows)]
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_session_end_shuts_down_promptly() {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    /// How long the listener window has to appear once the app is up.
    ///
    /// Not an IPC reply and so not `SIGNAL_REPLY`: `find_session_listener`
    /// polls `FindWindowW` for a window `session_end` creates on a thread of
    /// its own, which the app signals nothing about.
    const LISTENER_WINDOW: Duration = Duration::from_secs(30);

    let socket_name = unique_socket_name();
    let (mut guard, _stdout_watcher, stderr_watcher) = Spawn::new(&socket_name)
        .args(["--tray-start", "hidden"])
        .ready(Ready::HiddenWindow)
        .start();

    let hwnd = find_session_listener(guard.pid(), LISTENER_WINDOW);

    // SAFETY: a window handle whose owning process this test just verified, and
    // two documented messages. `SendMessageW` returns once it has been handled.
    #[allow(unsafe_code)]
    let permitted = unsafe {
        SendMessageW(
            hwnd as _,
            sunlit_earth::session_end::WM_QUERYENDSESSION,
            1,
            0,
        )
    };
    assert_eq!(
        permitted, 1,
        "vetoing is what makes Windows name the app as blocking the reboot"
    );

    let started = Instant::now();
    // SAFETY: as above. wParam 1 means the session really is ending.
    #[allow(unsafe_code)]
    unsafe {
        SendMessageW(hwnd as _, sunlit_earth::session_end::WM_ENDSESSION, 1, 0);
    }

    // Its own tail rather than `quit_and_expect_clean_exit`: no `quit` is sent
    // here, and what the case is measuring is how long the exit Windows asked
    // for takes.
    let output = wait_with_timeout(guard.take(), SHUTDOWN);
    let elapsed = started.elapsed();
    assert!(
        output.status.success(),
        "process exited with non-zero status: {:?}",
        output.status
    );
    // The point of the case is that it is quick: Windows shows its shutdown
    // screen while it waits, and kills the process after about five seconds.
    assert!(
        elapsed < Duration::from_secs(5),
        "the app took {elapsed:?} to exit after the session ended"
    );

    let stderr = stderr_watcher.lines().join("\n");
    assert!(
        stderr.contains("windows is ending the session"),
        "stderr missing the session-end log line:\n{stderr}"
    );
    assert_no_error_lines(&stderr_watcher.lines());
}

#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_windowed_mode_graceful_shutdown() {
    let socket_name = unique_socket_name();

    let (mut guard, _stdout_watcher, stderr_watcher) =
        Spawn::new(&socket_name).args(["--mode", "window"]).start();

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    let stderr = stderr_watcher.lines().join("\n");
    assert!(
        stderr.contains("startup mode: windowed"),
        "stderr missing 'startup mode: windowed':\n{stderr}"
    );
    assert!(
        stderr.contains("quit_event_loop"),
        "stderr missing 'quit_event_loop':\n{stderr}"
    );
}

/// Launch a second instance beside a running one and wait for it to exit.
///
/// The same socket name as the first, so it takes the mutex scoped to that
/// name rather than the default one, which a real running instance may hold.
/// It is spawned by hand because it is expected to exit on its own.
fn second_instance(socket_name: &str, extra: &[&str]) -> std::process::Output {
    let instance = app_command()
        .env("SUNLIT_EARTH_NO_CLOUDS", "1")
        .env("SUNLIT_EARTH_NO_UPDATE_CHECK", "1")
        .args(["--log-level", "debug", "--ipc-socket", socket_name])
        .args(extra)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn the second instance");
    let output = wait_with_timeout(instance, SHUTDOWN);
    assert!(
        output.status.success(),
        "the second instance exited with {:?}:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_single_instance_second_exits() {
    if !tray_supported() {
        skip_case(
            "test_single_instance_second_exits",
            "the app takes the single-instance mutex in tray mode only, so there \
             is nothing to enforce in a session that hosts no tray",
        );
        return;
    }
    let socket_name = unique_socket_name();

    // A starts hidden, so the frame that follows the activation is the proof
    // that the second launch brought its window back.
    let (mut guard_a, stdout_a, stderr_a) = Spawn::new(&socket_name)
        .args(["--tray-start", "hidden"])
        .ready(Ready::HiddenWindow)
        .start();

    let output_b = second_instance(&socket_name, &[]);
    let stderr_b = String::from_utf8_lossy(&output_b.stderr);
    assert!(
        stderr_b.contains("another instance is already running"),
        "instance B stderr missing single-instance message:\n{stderr_b}"
    );

    stdout_a.wait_for_signal("activated version_differs=false", SIGNAL_REPLY);
    stdout_a.wait_for_signal("first_frame_rendered", READY);

    quit_and_expect_clean_exit(&socket_name, &mut guard_a, &stderr_a);
}

/// An autostart entry that fires beside a running instance must not open its
/// window.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_a_hidden_second_launch_leaves_the_first_alone() {
    if !tray_supported() {
        skip_case(
            "test_a_hidden_second_launch_leaves_the_first_alone",
            "the app takes the single-instance mutex in tray mode only, and this \
             session hosts no tray",
        );
        return;
    }
    let socket_name = unique_socket_name();
    let (mut guard_a, stdout_a, stderr_a) = Spawn::new(&socket_name)
        .args(["--tray-start", "hidden"])
        .ready(Ready::HiddenWindow)
        .start();

    let output_b = second_instance(&socket_name, &["--tray-start", "hidden"]);
    let stderr_b = String::from_utf8_lossy(&output_b.stderr);
    assert!(
        stderr_b.contains("asked to start hidden"),
        "instance B did not say it stayed quiet:\n{stderr_b}"
    );

    std::thread::sleep(Duration::from_secs(3));
    let activated: Vec<String> = stdout_a
        .lines()
        .into_iter()
        .filter(|line| line.contains("SIGNAL:activated"))
        .collect();
    assert!(
        activated.is_empty(),
        "a hidden launch activated the running instance: {activated:?}"
    );

    quit_and_expect_clean_exit(&socket_name, &mut guard_a, &stderr_a);
}

/// Removes the real start-on-login entry when the case fails.
///
/// A case that passes has removed it itself and read back that it is gone.
/// One that fails may have left it, and the instance it wrote it through may
/// be gone with the failure, so a fresh instance removes it over IPC: this
/// process never claims user state, which the entry is part of.
struct RemoveAutostartEntry;

impl Drop for RemoveAutostartEntry {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let removed = std::panic::catch_unwind(|| {
            let socket_name = unique_socket_name();
            let (mut guard, stdout, stderr) = Spawn::new(&socket_name).start();
            let off = autostart_over_ipc(&socket_name, &stdout, "autostart-disable");
            quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr);
            off.state
        });
        match removed {
            Ok(state) if state == "off" => {}
            Ok(state) => eprintln!("the autostart entry the case wrote is still {state}"),
            Err(_) => eprintln!("the autostart entry the case wrote could not be removed"),
        }
    }
}

/// Send an autostart command and read the state it answers with.
fn autostart_over_ipc(
    socket_name: &str,
    stdout: &StdoutWatcher,
    command: &str,
) -> sunlit_earth::autostart::AutostartSignal {
    let from = stdout.line_count();
    send_ipc_command(socket_name, command);
    let line = stdout.wait_for_signal_line_from("autostart ", from, SIGNAL_REPLY);
    sunlit_earth::autostart::AutostartSignal::parse(&line)
        .unwrap_or_else(|| panic!("{command} answered a line nobody wrote: {line}"))
}

/// The entry is the setting: enabling writes one for this executable and
/// disabling removes it, each read back over IPC.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_autostart_round_trip_over_ipc() {
    const CASE: &str = "test_autostart_round_trip_over_ipc";
    if std::env::var_os(AUTOSTART_OPT_IN).is_none_or(|value| value.is_empty()) {
        skip_case(
            CASE,
            "it writes the real start-on-login entry of this machine, which \
             is harmless in a throwaway guest; the VM job sets SUNLIT_EARTH_E2E_AUTOSTART",
        );
        return;
    }
    let _cleanup = RemoveAutostartEntry;
    let socket_name = unique_socket_name();
    let (mut guard, stdout, stderr) = Spawn::new(&socket_name).start();

    let status = autostart_over_ipc(&socket_name, &stdout, "autostart-status");
    if status.state == "unsupported" {
        skip_case(CASE, "this session starts nothing at login");
        quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr);
        return;
    }

    let on = autostart_over_ipc(&socket_name, &stdout, "autostart-enable");
    assert_eq!(on.state, "on", "{on:?}");
    let written = std::path::PathBuf::from(&on.exe);
    let spawned = autostart_target();
    let same = match (written.canonicalize(), spawned.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => sunlit_earth::autostart::same_exe(&written, &spawned),
    };
    assert!(
        same,
        "the entry runs {} rather than {}",
        written.display(),
        spawned.display()
    );
    assert_eq!(
        autostart_over_ipc(&socket_name, &stdout, "autostart-status"),
        on
    );

    let off = autostart_over_ipc(&socket_name, &stdout, "autostart-disable");
    assert_eq!(off.state, "off", "{off:?}");
    assert_eq!(
        autostart_over_ipc(&socket_name, &stdout, "autostart-status").state,
        "off"
    );

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr);
}

#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_tray_hide_show_cycle() {
    let socket_name = unique_socket_name();

    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    send_ipc_command(&socket_name, "hide-window");
    stdout_watcher.wait_for_signal("window_hidden", SIGNAL_REPLY);

    send_ipc_command(&socket_name, "show-window");
    stdout_watcher.wait_for_signal("window_shown", SIGNAL_REPLY);

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// F11 fills the window's monitor, and Esc gives the window back the
/// rectangle it had.
///
/// The rectangles are the desktop's, read from outside the app, so this is
/// the platform honoring `full-screen` rather than the property flipping,
/// which `slint_ui` covers.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_f11_fills_the_monitor_and_escape_restores_the_window() {
    const CASE: &str = "test_f11_fills_the_monitor_and_escape_restores_the_window";
    const SETTLE: Duration = Duration::from_secs(10);

    let socket_name = unique_socket_name();
    let (mut guard, _stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();
    let pid = guard.child_mut().id();
    let Some((window, (before, monitor))) = find_main_window(pid, SETTLE)
        .and_then(|window| window.rects().map(|rects| (window, rects)))
    else {
        quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
        skip_case(
            CASE,
            "this session cannot read the window's rectangle (Wayland, macOS, or no xdotool)",
        );
        return;
    };
    assert_ne!(before, monitor, "the window starts windowed");
    let wait_for = |wanted: [i32; 4], what: &str| {
        let deadline = Instant::now() + SETTLE;
        loop {
            let now = window.rects().map(|(rect, _)| rect);
            if now == Some(wanted) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: the window is at {now:?}, not {wanted:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };

    window.press(Key::F11).expect("F11");
    wait_for(monitor, "F11 fills the monitor");
    window.press(Key::Escape).expect("Escape");
    wait_for(before, "Esc restores the window");

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// The app's main window once the desktop shows it, or `None` when this
/// session cannot look or it never appears within `settle`.
fn find_main_window(pid: u32, settle: Duration) -> Option<MainWindow> {
    let deadline = Instant::now() + settle;
    loop {
        let window = MainWindow::find(pid);
        if window.is_some() || Instant::now() >= deadline {
            return window;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A saved window at the origin and taller than any screen, the geometry a
/// test once wrote into a real config, comes back whole on the screen: inside
/// the monitor's work area on Windows, inside a monitor with the window
/// manager's frame on X11.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_a_saved_window_taller_than_the_screen_comes_back_inside_it() {
    const CASE: &str = "test_a_saved_window_taller_than_the_screen_comes_back_inside_it";
    const SETTLE: Duration = Duration::from_secs(10);

    let config = isolated_config_path();
    fs::write(
        &config,
        "[sunlit.earth]\nwindow_x = 0\nwindow_y = 0\nwindow_width = 1200\nwindow_height = 5000\n",
    )
    .expect("write the throwaway config");

    let socket_name = unique_socket_name();
    let (mut guard, _stdout_watcher, stderr_watcher) =
        Spawn::new(&socket_name).config(config).start();
    let pid = guard.child_mut().id();
    let Some(window) =
        find_main_window(pid, SETTLE).filter(|window| window.outer_and_areas().is_some())
    else {
        quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
        skip_case(
            CASE,
            "this session cannot read the window's rectangle (Wayland, macOS, or no xdotool)",
        );
        return;
    };

    let inside = |[left, top, right, bottom]: [i32; 4], area: &[i32; 4]| {
        area[0] <= left && area[1] <= top && right <= area[2] && bottom <= area[3]
    };
    let deadline = Instant::now() + SETTLE;
    loop {
        let (outer, areas) = window
            .outer_and_areas()
            .expect("the window's rectangle stays readable");
        if areas.iter().any(|area| inside(outer, area)) {
            println!("{CASE}: the window is at {outer:?}, inside one of {areas:?}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the window is at {outer:?}, inside none of {areas:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// A wallpaper export must still succeed on a hidden window.
///
/// Automatic refresh in tray mode is only viable without a show-render-hide
/// cycle if the GPU resources outlive `window.hide()`.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_gpu_persistence_after_hide() {
    let socket_name = unique_socket_name();

    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    send_ipc_command(&socket_name, "hide-window");
    stdout_watcher.wait_for_signal("window_hidden", SIGNAL_REPLY);

    // A `RenderingTeardown` on hide would fail this with "GPU not initialized".
    send_ipc_command(&socket_name, "export-test");
    stdout_watcher.wait_for_signal("export_test_ok", SIGNAL_REPLY);

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// Cloud updates arriving while the window is hidden must reach the GPU and
/// leave no decoded frame or download behind.
///
/// The case points the fetcher at a local stub server, hides the window,
/// publishes `WARMUP_UPDATES` updates and then `UPDATES` more, and asserts
/// that no decoded frame and no download is alive once each batch has landed,
/// that the updates still reach the GPU while hidden, and that private bytes
/// stay within a coarse limit across the later batch.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
#[allow(clippy::too_many_lines)]
fn test_hidden_window_cloud_updates_do_not_grow_memory() {
    /// A decoded frame is one channel, 2 MiB, and the cloud texture made from
    /// it 2.67 MiB with its mips.
    const FIXTURE_WIDTH: u32 = 2048;
    const FIXTURE_HEIGHT: u32 = 1024;
    /// Hidden updates before the baseline, which the allocators grow through
    /// once: glibc raises its mmap threshold to a decoded frame's size when
    /// the first one is freed, so the next decode lands in an arena and stays
    /// there, and the GPU allocator's blocks are touched up to two cloud
    /// textures and a staging buffer. On lavapipe both settle by the third
    /// update; what the case bounds is the growth after that.
    const WARMUP_UPDATES: u64 = 4;
    const UPDATES: u64 = 15;
    /// A backstop for what the two counts do not see, such as GPU memory or
    /// host memory outside a decoded frame and a download. The counts are the
    /// exact checks.
    const GROWTH_LIMIT_BYTES: u64 = 40 * 1024 * 1024;
    /// Long enough for at least one tick of the 5 s drain timer.
    const SETTLE: Duration = Duration::from_secs(8);
    /// How much longer than `SETTLE` a decoded frame or a download may stay
    /// alive before it counts as parked: two more ticks of the drain timer.
    const FRAME_DEADLINE: Duration = Duration::from_secs(10);
    /// One image served by the local stub, which is polled once a second.
    const DOWNLOAD: Duration = Duration::from_secs(15);

    let socket_name = unique_socket_name();
    let temp_dir = TempDirGuard::new();
    let cache_dir = temp_dir.path().join("cache");
    let textures_dir = temp_dir.path().join("textures");
    fs::create_dir_all(&cache_dir).expect("failed to create stub cache dir");
    fs::create_dir_all(&textures_dir).expect("failed to create empty textures dir");

    let (port, stub) = spawn_cloud_stub(cloud_fixture_jpeg(FIXTURE_WIDTH, FIXTURE_HEIGHT));

    // Windowed, so there is no tray icon and no single-instance mutex, while
    // hiding over IPC still reaches the same state. The empty textures
    // directory leaves the JXL slots unloaded, so cloud frames are the only
    // large allocations in flight, and this is the one case that lets the cloud
    // fetcher run at all.
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name)
        .args([
            "--mode",
            "window",
            "--textures-dir",
            textures_dir.to_str().expect("non-UTF-8 temp path"),
        ])
        .with_clouds()
        .env("SUNLIT_EARTH_SYNC_LOG", "1")
        .env(
            "SUNLIT_EARTH_CLOUD_URL",
            format!("http://127.0.0.1:{port}/clouds.jpg"),
        )
        .env("SUNLIT_EARTH_CLOUD_POLL_SECS", "1")
        .env("SUNLIT_EARTH_CACHE_DIR", &cache_dir)
        .start();

    wait_for_downloads(&stub, 1, READY);
    stderr_watcher.wait_for_log("GPU texture created", READY);

    send_ipc_command(&socket_name, "hide-window");
    stdout_watcher.wait_for_signal("window_hidden", SIGNAL_REPLY);

    let publish = |count: u64| {
        for _ in 0..count {
            let target = stub.gets.load(Ordering::SeqCst) + 1;
            stub.version.fetch_add(1, Ordering::SeqCst);
            wait_for_downloads(&stub, target, DOWNLOAD);
        }
    };

    // Once the last download has had its drain tick, asked until no decoded
    // frame and no download is alive or `FRAME_DEADLINE` has passed.
    let settled = || {
        std::thread::sleep(SETTLE);
        let deadline = Instant::now() + FRAME_DEADLINE;
        loop {
            let memory = query_memory(&socket_name, &stdout_watcher);
            let alive = memory.decoded_frames + memory.downloads;
            if alive == 0 || Instant::now() >= deadline {
                return memory;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    };

    publish(WARMUP_UPDATES);
    let baseline = settled();
    let stderr_cursor = stderr_watcher.line_count();

    publish(UPDATES);
    let end = settled();

    send_ipc_command(&socket_name, "export-test");
    stdout_watcher.wait_for_signal("export_test_ok", SIGNAL_REPLY);

    // Its own tail rather than `quit_and_expect_clean_exit`: shutting down
    // before asserting is what makes a failing run produce a complete log
    // instead of a killed process. Showing the window drains everything that
    // was parked, so the cursor must be taken before it.
    let stderr_cursor_end = stderr_watcher.line_count();
    send_ipc_command(&socket_name, "show-window");
    stdout_watcher.wait_for_signal("window_shown", SIGNAL_REPLY);
    send_ipc_command(&socket_name, "quit");
    let output = wait_with_timeout(guard.take(), SHUTDOWN);

    let private_growth = end.private_bytes.saturating_sub(baseline.private_bytes);
    let rss_growth = end.rss_bytes.saturating_sub(baseline.rss_bytes);
    let created_while_hidden = stderr_watcher.lines()[stderr_cursor..stderr_cursor_end]
        .iter()
        .filter(|line| line.contains("GPU texture created"))
        .count();

    println!(
        "baseline after {WARMUP_UPDATES} hidden cloud updates: rss={:.1} MiB private={:.1} MiB \
         decoded frames={} downloads={}",
        mib(baseline.rss_bytes),
        mib(baseline.private_bytes),
        baseline.decoded_frames,
        baseline.downloads
    );
    println!(
        "after {UPDATES} more: rss={:.1} MiB private={:.1} MiB peak_rss={:.1} MiB \
         decoded frames={} downloads={}",
        mib(end.rss_bytes),
        mib(end.private_bytes),
        mib(end.peak_rss_bytes),
        end.decoded_frames,
        end.downloads
    );
    println!(
        "growth: private={:.1} MiB rss={:.1} MiB (limit {:.0} MiB), \
         GPU textures created while hidden: {created_while_hidden}",
        mib(private_growth),
        mib(rss_growth),
        mib(GROWTH_LIMIT_BYTES)
    );

    for (when, memory) in [
        (format!("after {WARMUP_UPDATES} updates"), &baseline),
        (format!("after {UPDATES} more"), &end),
    ] {
        assert!(
            memory.decoded_frames == 0 && memory.decoded_bytes == 0,
            "{} decoded frames ({:.1} MiB) still alive {when} with the window hidden, {:?} \
             after the last download: a frame that outlives its upload is a decoded pixel \
             buffer parked in a queue, a cache or a long-lived struct",
            memory.decoded_frames,
            mib(memory.decoded_bytes),
            SETTLE + FRAME_DEADLINE
        );
        assert!(
            memory.downloads == 0 && memory.download_bytes == 0,
            "{} cloud downloads ({:.1} MiB) still alive {when} with the window hidden, {:?} \
             after the last download: a download that outlives its poll is parked in a \
             queue, a cache or a long-lived struct",
            memory.downloads,
            mib(memory.download_bytes),
            SETTLE + FRAME_DEADLINE
        );
    }

    // Private bytes (commit charge) rather than RSS, because working-set
    // trimming can hide heap growth from RSS.
    assert!(
        private_growth < GROWTH_LIMIT_BYTES,
        "private bytes grew by {:.1} MiB across {UPDATES} cloud updates while hidden \
         (limit {:.0} MiB, RSS grew by {:.1} MiB)",
        mib(private_growth),
        mib(GROWTH_LIMIT_BYTES),
        mib(rss_growth)
    );

    assert!(
        created_while_hidden > 0,
        "no 'GPU texture created' line after the window was hidden: \
         cloud updates are not reaching the GPU while hidden"
    );

    assert!(
        output.status.success(),
        "process exited with non-zero status: {:?}",
        output.status
    );
    assert_no_error_lines(&stderr_watcher.lines());
}

/// Verify that `memory-report` answers with the six sections, and print what
/// it said.
///
/// The printing is the point as much as the assertions are: this is the one
/// place a real report from a real GPU (a host desktop) or a real guest (the VM
/// job) is captured, and both run the suite with `--nocapture`. The assertions
/// are on the structure only, because the report promises stable section names
/// and nothing else.
///
/// Not gated on anything. The report degrades section by section on its own: a
/// backend with no allocator report says so on the line where the allocations
/// would be, which the prefix check below accepts.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_memory_report() {
    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    let report = memory_report(&socket_name, &stdout_watcher);

    println!("--- memory report ---");
    for line in &report {
        println!("{line}");
    }
    println!("--- end of memory report ---");

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    // Section headers start at column zero; rows beneath them are indented.
    let headers: Vec<&String> = report
        .iter()
        .filter(|line| !line.starts_with(' ') && !line.starts_with("memory report"))
        .collect();
    assert_eq!(
        headers.len(),
        REPORT_SECTIONS.len(),
        "expected {} sections, got:\n{}",
        REPORT_SECTIONS.len(),
        report.join("\n")
    );
    for (header, expected) in headers.iter().zip(REPORT_SECTIONS) {
        assert!(
            header.starts_with(expected),
            "expected a '{expected}' section, got '{header}'"
        );
    }
    assert!(
        report.iter().any(|line| line.contains("render_texture")),
        "the expected table should list the preview render target:\n{}",
        report.join("\n")
    );
}

/// Verify that a fresh install builds its tile packs once and a second start
/// builds nothing.
///
/// The first start has an empty cache directory, so the transcoder runs from
/// nothing: the case waits for every pack to land, reads the loading line the
/// main window would show from the `loading_text` signals, and checks that
/// it named the packs on the way. The second start has the cache the first left
/// behind and must neither name a pack nor touch one.
///
/// Skipped where the real cube is not present, since there is then nothing to
/// transcode.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
#[allow(clippy::too_many_lines)]
fn test_a_fresh_install_builds_its_packs_once() {
    /// Twelve months, the night and the mask, on a software adapter at below
    /// normal priority while the first frames draw.
    const FIRST_RUN: Duration = Duration::from_mins(15);
    /// Long enough for a second start to have begun a build, if it were going
    /// to.
    const SECOND_RUN: Duration = Duration::from_secs(20);

    let Some(textures) = sunlit_core::assets::texture_loader::resolve_textures_dir(None) else {
        skip_case(
            "test_a_fresh_install_builds_its_packs_once",
            "no textures directory",
        );
        return;
    };
    let real = sunlit_core::assets::cube_names::all_files()
        .iter()
        .all(|name| fs::metadata(textures.join(name)).is_ok_and(|meta| meta.len() > 1024));
    if !real {
        skip_case(
            "test_a_fresh_install_builds_its_packs_once",
            "the cube faces are not all present, or are Git LFS pointers",
        );
        return;
    }

    let socket_name = unique_socket_name();
    let temp_dir = TempDirGuard::new();
    let cache_dir = temp_dir.path().join("cache");
    let packs: Vec<(PackKind, std::path::PathBuf)> = PackKind::all()
        .map(|kind| (kind, pack_path(&cache_dir, kind)))
        .collect();
    let loading_lines = |watcher: &StdoutWatcher| -> Vec<String> {
        watcher
            .lines()
            .iter()
            .filter_map(|line| line.split_once("SIGNAL:loading_text "))
            .map(|(_, text)| text.trim().to_owned())
            .collect()
    };

    let started = std::time::Instant::now();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name)
        .env("SUNLIT_EARTH_CACHE_DIR", &cache_dir)
        .ready(Ready::Listener)
        .start();
    stdout_watcher.wait_for_signal("loading_text Preparing", READY);
    let mask_path = pack_path(&cache_dir, PackKind::Mask);
    let mask_first = mask_path.is_file();
    while !packs.iter().all(|(_, path)| path.is_file()) {
        assert!(
            started.elapsed() < FIRST_RUN,
            "after {:.0} s the packs still missing are {:?}; the loading line said:\n{}",
            started.elapsed().as_secs_f64(),
            packs
                .iter()
                .filter(|(_, path)| !path.is_file())
                .map(|(kind, _)| kind.file_name())
                .collect::<Vec<_>>(),
            loading_lines(&stdout_watcher).join("\n")
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    let built_in = started.elapsed();
    let settled = std::time::Instant::now();
    while loading_lines(&stdout_watcher)
        .last()
        .is_none_or(|last| !last.is_empty())
    {
        assert!(
            settled.elapsed() < SIGNAL_REPLY,
            "the loading line never cleared: {:?}",
            loading_lines(&stdout_watcher)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let lines = loading_lines(&stdout_watcher);
    println!(
        "first run: every pack landed after {:.0} s; loading line: {lines:?}",
        built_in.as_secs_f64()
    );
    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    let months: Vec<usize> = lines
        .iter()
        .filter_map(|line| {
            let (_, place) = line.strip_prefix("Preparing ")?.split_once(", ")?;
            place.strip_suffix(" of 12")?.parse().ok()
        })
        .collect();
    assert!(
        !months.is_empty(),
        "the loading line never named a month: {lines:?}"
    );
    assert!(
        months.windows(2).all(|pair| pair[0] <= pair[1]),
        "the months were counted out of order: {months:?}"
    );
    assert!(
        lines.iter().any(|line| line == "Preparing Night"),
        "the loading line never named the night: {lines:?}"
    );
    assert!(
        mask_first || lines.iter().any(|line| line == "Preparing Oceans"),
        "the loading line never named the oceans: {lines:?}"
    );

    let stamp = |path: &std::path::Path| {
        let meta = fs::metadata(path).expect("a pack's metadata");
        (meta.len(), meta.modified().expect("a pack's mtime"))
    };
    let before: Vec<_> = packs.iter().map(|(_, path)| stamp(path)).collect();
    let listing = |dir: &std::path::Path| {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("the pack directory")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    };
    let pack_dir = cache_dir.join(sunlit_core::assets::tiles::CACHE_SUBDIR);
    let names_before = listing(&pack_dir);

    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name)
        .env("SUNLIT_EARTH_CACHE_DIR", &cache_dir)
        .start();
    std::thread::sleep(SECOND_RUN);
    let lines = loading_lines(&stdout_watcher);
    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    assert!(
        lines.iter().all(|line| !line.starts_with("Preparing")),
        "the second start prepared something: {lines:?}"
    );
    let after: Vec<_> = packs.iter().map(|(_, path)| stamp(path)).collect();
    assert_eq!(before, after, "the second start rewrote a pack");
    assert_eq!(
        names_before,
        listing(&pack_dir),
        "the second start left or removed files in the pack directory"
    );
}

/// Verify that the app renders and publishes a real desktop wallpaper.
///
/// The one case that changes something outside the process, so it is opt-in
/// through `WALLPAPER_OPT_IN` rather than platform-gated.
///
/// What it exercises is the whole path the "Set as Wallpaper" button uses:
/// render at the sink's native resolution, read back, encode a PNG, and hand
/// it to the OS. The engine reports the outcome on its own channel, so the
/// signal waited for here is the completion rather than the request. It presses
/// the button twice, because a wallpaper that changes once and then stops is the
/// shape this feature fails in.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_set_wallpaper() {
    // `check_supported` is the product's own answer, and what it can be checked
    // against differs by platform. Windows has one setter and every session has
    // it, so absence there is a regression. A platform with no setter at all
    // must not claim one. Linux has a setter per desktop, so the answer belongs
    // to the session rather than to the build, and the guarantee is the narrower
    // one below.
    if cfg!(target_os = "windows") {
        assert!(
            wallpaper_supported(),
            "the wallpaper sink refuses on the platform that ships it"
        );
    }
    if !WALLPAPER_PLATFORM {
        assert!(
            !wallpaper_supported(),
            "the wallpaper sink claims support on a platform with no setter"
        );
    }

    let opted_in = std::env::var_os(WALLPAPER_OPT_IN).is_some();
    // The opt-in is set by the guest jobs and by nothing else, and a guest job
    // runs inside a desktop session that was chosen for having a setter. So on
    // Linux this is where a broken backend has to fail rather than skip: without
    // it, a session whose setter went missing would report itself unsupported
    // and this case would quietly pass.
    if opted_in && cfg!(target_os = "linux") {
        assert!(
            wallpaper_supported(),
            "this run opted in to replacing the wallpaper, so its desktop is one \
             that can: {:?} reports no setter",
            std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
        );
    }
    if !wallpaper_supported() {
        skip_case(
            "test_set_wallpaper",
            "the wallpaper sink reports no setter for this session",
        );
        return;
    }
    if !opted_in {
        skip_case(
            "test_set_wallpaper",
            "this case replaces the desktop wallpaper, so it runs only where \
             that is harmless; the VM job sets SUNLIT_EARTH_E2E_WALLPAPER",
        );
        return;
    }

    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    // Twice, because the second publish is its own case: a desktop keys the
    // wallpaper it is showing on the path it was handed, so a frame written to
    // the path already in that setting is one nothing reloads. A setter that
    // succeeded on a first publish and changed nothing on a second is exactly
    // what a single pass here cannot tell apart from working.
    let mut published: Vec<Vec<std::path::PathBuf>> = Vec::new();
    #[cfg(target_os = "linux")]
    let mut held: Vec<Option<String>> = Vec::new();
    let writes_files = writes_wallpaper_files();
    for pass in 1..=2 {
        let from = stdout_watcher.line_count();
        send_ipc_command(&socket_name, "set-wallpaper");
        let line = stdout_watcher.wait_for_signal_line_from("wallpaper_", from, PUBLISH);
        assert!(
            line.contains("wallpaper_set"),
            "publish {pass}: the engine reported a failure instead: {line}"
        );
        let files = if writes_files {
            let files = published_wallpaper_files().expect("a local data directory");
            assert!(
                !files.is_empty(),
                "publish {pass}: the engine reported a wallpaper and wrote no file"
            );
            assert_the_files_match_the_layout(&files);
            files
        } else {
            Vec::new()
        };

        // Everything above is the app's own account of what it did. This is the
        // desktop's.
        #[cfg(target_os = "linux")]
        held.push(assert_the_desktop_holds_the_wallpaper(&files));
        if writes_files {
            published.push(files);
        }
    }
    // Every path, not only one of them: the alternation has to hold per screen,
    // or a second monitor sits on a picture the desktop has no reason to reload.
    // A setter that writes no file has only its read-back to compare below.
    let published = if writes_files {
        published
    } else {
        vec![Vec::new(), Vec::new()]
    };
    assert_eq!(
        published[0].len(),
        published[1].len(),
        "the two publishes wrote a different number of images: {published:?}"
    );
    for (first, second) in published[0].iter().zip(&published[1]) {
        assert_ne!(
            first, second,
            "the second publish wrote a path the desktop was already showing, \
             which is a wallpaper that does not visibly change"
        );
    }
    // And the desktop stored the new one, where its setter has a store to ask.
    #[cfg(target_os = "linux")]
    if let [Some(first), Some(second)] = held.as_slice() {
        assert_ne!(
            first, second,
            "the desktop reports the same wallpaper after both publishes"
        );
    }

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    let stderr = stderr_watcher.lines().join("\n");
    assert!(
        stderr.contains("wallpaper updated"),
        "stderr missing 'wallpaper updated':\n{stderr}"
    );
}

/// `sunlit-earth displays` names the setter this session gets and the evidence
/// for it, the one line a bug report from an unusual desktop needs.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_displays_names_the_wallpaper_setter() {
    const CASE: &str = "test_displays_names_the_wallpaper_setter";
    if !cfg!(target_os = "linux") {
        skip_case(
            CASE,
            "the setter line is Linux's; the other platforms have one setter each",
        );
        return;
    }
    let out = app_command()
        .arg("displays")
        .output()
        .expect("sunlit-earth displays runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "displays failed: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let line = stdout
        .lines()
        .find(|line| line.starts_with("setter: "))
        .unwrap_or_else(|| panic!("displays printed no setter line:\n{stdout}"));
    println!("{line}");
    if wallpaper_supported() {
        assert!(
            !line.starts_with("setter: none"),
            "the sink accepts this session and displays names no setter: {line}"
        );
    } else {
        assert!(line.starts_with("setter: none"), "{line}");
    }
}

/// What `sunlit-earth displays`, run as a process of its own, says covers the
/// desktop: the `fullscreen:` line without its prefix and its duration. The
/// whole line is printed, duration included.
fn fullscreen_coverage() -> String {
    let out = app_command()
        .arg("displays")
        .output()
        .expect("sunlit-earth displays runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "displays failed: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("fullscreen: "))
        .unwrap_or_else(|| panic!("displays printed no fullscreen line:\n{stdout}"));
    println!("fullscreen: {line}");
    let (coverage, took) = line
        .rsplit_once(" (")
        .unwrap_or_else(|| panic!("a fullscreen line without its duration: {line}"));
    assert!(took.ends_with(" ms)"), "{line}");
    coverage.to_owned()
}

/// Print the window server's on-screen windows as the macOS probe's debug
/// lines list them.
fn print_mac_window_list() {
    let out = app_command()
        .arg("displays")
        .env("RUST_LOG", "sunlit_platform::cover=debug")
        .output()
        .expect("sunlit-earth displays runs");
    for line in String::from_utf8_lossy(&out.stderr)
        .lines()
        .chain(String::from_utf8_lossy(&out.stdout).lines())
        .filter(|line| line.contains("an on-screen window"))
    {
        println!("{line}");
    }
}

/// Ask `displays` until `wanted` holds or ten seconds have passed, since the
/// compositor may still be moving the window, and return the last answer.
fn fullscreen_coverage_until(wanted: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let coverage = fullscreen_coverage();
        if wanted(&coverage) || Instant::now() >= deadline {
            return coverage;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Why the cover probe has no route in this session, or `None` where it has
/// one: Windows, macOS, every X11 session, and Plasma, GNOME and sway under
/// Wayland. Another Wayland compositor may offer the wlr protocol or nothing,
/// which the case cannot tell from the environment.
fn no_cover_route() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !session_is_wayland() {
        return std::env::var_os("DISPLAY")
            .is_none_or(|display| display.is_empty())
            .then(|| "this session has no X display and is not a Wayland session".to_owned());
    }
    let known = ["KDE", "GNOME", "sway"];
    (!desktop
        .split(':')
        .any(|name| known.iter().any(|known| name.eq_ignore_ascii_case(known))))
    .then(|| format!("{desktop:?} under Wayland is none of the desktops a route is known for"))
}

/// The app's own window in full screen is, to `sunlit-earth displays` running
/// as another process, a window that covers the desktop, and once it leaves
/// full screen nothing does. On macOS nothing does once the app has quit.
///
/// Each session has its route: the window's geometry on Windows and macOS, its
/// state on X11, the `KWin` script on Plasma under Wayland, the foreign toplevel
/// list on wlroots compositors, which names the app ID rather than a process.
/// GNOME under Wayland shows no other client's window state, so there the case
/// holds an idle inhibitor of its own around the first query and expects it
/// named. An answer of unknown fails the case wherever a route is expected.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_another_full_screen_window_is_seen() {
    const CASE: &str = "test_another_full_screen_window_is_seen";
    const INHIBITOR: &str = "sunlit-earth-e2e-inhibitor";
    let gnome_wayland = session_is_wayland()
        && std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|desktop| desktop.split(':').any(|d| d == "GNOME"));

    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();
    let pid = guard.child_mut().id();
    let switch = |command: &str, answer: &str| {
        let from = stdout_watcher.line_count();
        send_ipc_command(&socket_name, command);
        let line = stdout_watcher.wait_for_signal_line_from("full_screen_", from, SIGNAL_REPLY);
        println!("{command}: {line}");
        assert!(line.contains(answer), "{command} answered {line}");
    };

    assert!(
        the_window_manager_holds_a_window_of(pid, Duration::from_secs(30)),
        "no window manager lists the app's window after 30 s: the session's window manager is \
         not running"
    );
    switch("enter-full-screen", "full_screen_entered");
    let mut inhibitor = gnome_wayland.then(|| {
        std::process::Command::new("gnome-session-inhibit")
            .args([
                "--app-id",
                INHIBITOR,
                "--reason",
                CASE,
                "--inhibit",
                "idle",
                "--inhibit-only",
            ])
            .stdout(Stdio::null())
            .spawn()
            .expect("gnome-session-inhibit starts")
    });
    let covered = fullscreen_coverage_until(|coverage| coverage != "none");
    if let Some(inhibitor) = inhibitor.as_mut() {
        let _ = inhibitor.kill();
        let _ = inhibitor.wait();
    }
    if let Some(reason) = covered.strip_prefix("unknown; ") {
        quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
        let Some(why) = no_cover_route() else {
            panic!("this session has a route, and the probe cannot tell: {reason}");
        };
        skip_case(CASE, &format!("{why}, and the probe cannot tell: {reason}"));
        return;
    }
    if gnome_wayland {
        assert!(
            covered.contains(INHIBITOR) && covered.ends_with("keeps the screen awake"),
            "the idle inhibitor is not what covers the desktop: {covered}"
        );
    } else {
        let names_the_app = covered.contains(&format!("(pid {pid})"))
            || covered.starts_with(&format!("pid {pid} "))
            || (!covered.contains("pid ") && covered.starts_with("sunlit-earth "));
        assert!(
            names_the_app,
            "the app (pid {pid}) is not what covers the desktop: {covered}"
        );
        assert!(covered.contains(" on "), "no monitor named: {covered}");
    }

    switch("leave-full-screen", "full_screen_left");
    if cfg!(target_os = "macos") {
        println!(
            "on macOS a broken copy of the window stays on screen after leaving full screen until \
             the app quits (docs/roadmap.md, \"Full screen on macOS, not observed\"), so the clear \
             answer is asked for once the app has quit"
        );
        fullscreen_coverage();
        quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
        let cleared = fullscreen_coverage_until(|coverage| coverage == "none");
        if cleared != "none" {
            print_mac_window_list();
        }
        assert_eq!(
            cleared, "none",
            "the desktop is still covered once the app quit"
        );
        return;
    }
    let cleared = fullscreen_coverage_until(|coverage| coverage == "none");
    assert_eq!(cleared, "none", "the desktop is still covered");

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// Whether a publish in this session leaves image files behind. The X11 root
/// pixmap is the one setter that writes none: its image goes to the X server.
fn writes_wallpaper_files() -> bool {
    #[cfg(target_os = "linux")]
    return common::process::as_the_app(sunlit_core::desktop::detect_current)
        .is_none_or(|backend| backend.mechanism() != sunlit_core::desktop::Mechanism::RootPixmap);
    #[cfg(not(target_os = "linux"))]
    true
}

/// Whether this run is inside a Wayland session, as the session says.
fn session_is_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.trim() == "wayland")
}

/// The window is a client of the display server the session runs, which on
/// Linux is what `WAYLAND_DISPLAY` reaching the app decides.
///
/// The session type is the session's claim and the signal is winit's choice,
/// read from the window's own handle, so a Wayland session whose app came up
/// through Xwayland fails here rather than passing every other case as an X11
/// client. Elsewhere only the signal's arrival is checked.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_the_window_is_a_client_of_the_sessions_display_server() {
    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();
    let line = stdout_watcher.wait_for_signal_line_from("windowing", 0, READY);
    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);

    let windowing = Windowing::parse(&line)
        .unwrap_or_else(|| panic!("a windowing line the app did not write: {line:?}"));
    println!("the window is a {} client", windowing.name());
    if cfg!(target_os = "linux") {
        let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
        match session.trim() {
            "wayland" => assert_eq!(
                windowing,
                Windowing::Wayland,
                "a Wayland session's app came up as a {} client; is \
                 WAYLAND_DISPLAY ({:?}) reaching it?",
                windowing.name(),
                std::env::var("WAYLAND_DISPLAY").ok()
            ),
            "x11" => assert_eq!(windowing, Windowing::X11, "an X11 session"),
            other => skip_case(
                "test_the_window_is_a_client_of_the_sessions_display_server's check",
                &format!("XDG_SESSION_TYPE is {other:?}, which names no display server"),
            ),
        }
    }
}

/// What the running app says this session's screens are.
///
/// The Linux half of the platform seam, and the half a unit test cannot reach:
/// every layout case in `display::layout` runs against a fabricated list, and
/// this is the one place a real session fills that list in. It publishes
/// nothing, so unlike the wallpaper cases it needs no opt-in and runs wherever
/// the suite runs.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_displays_reports_the_session_layout() {
    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    let from = stdout_watcher.line_count();
    send_ipc_command(&socket_name, "displays");
    let line = stdout_watcher.wait_for_signal_line_from("displays ", from, SIGNAL_REPLY);
    println!("the session reports: {line}");
    let plan = DisplaysSignal::parse(&line).unwrap_or_else(|| {
        panic!(
            "missing '{}' in the displays line: {line}",
            DisplaysSignal::missing_field(&line).unwrap_or("a field")
        )
    });

    assert!(
        plan.monitors >= 1,
        "a session the app is running in has at least one screen: {line}"
    );
    assert!(
        plan.anchor >= 0 && plan.anchor < i32::try_from(plan.monitors).unwrap_or(i32::MAX),
        "the anchor is a position in the list of {}: {line}",
        plan.monitors
    );
    assert!(
        !plan.images.is_empty(),
        "a plan with no export in it is a wallpaper that never appears: {line}"
    );

    // The test process asks the same platform the same question. Where it gets
    // an answer, the two have to agree exactly: this is the assertion that the
    // rectangles the layout math is fed are the rectangles the session has.
    let monitors = sunlit_core::display::monitors().unwrap_or_default();
    if monitors.is_empty() {
        println!(
            "this platform has no monitor query, so {:?} stands unchecked",
            plan.rects
        );
    } else {
        let expected: Vec<String> = monitors
            .iter()
            .map(|m| format!("{},{},{},{}", m.x, m.y, m.width, m.height))
            .collect();
        assert_eq!(
            plan.rects, expected,
            "the app and this test disagree about the session's own screens"
        );
        assert_eq!(plan.monitors, monitors.len());
    }

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// One view across every screen, and the files that come out of it.
///
/// What a publish writes in this mode is not one shape: a desktop that spans
/// takes the canvas whole, one that addresses monitors takes a cut piece each,
/// and one that holds a single image takes the anchor's piece and nothing else.
/// So the case asserts the shape this session's own desktop can hold, which is
/// the same rule the sink used to decide, read back out of the files.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_across_screens_writes_what_this_desktop_can_hold() {
    if !wallpaper_supported() {
        skip_case(
            "test_across_screens_writes_what_this_desktop_can_hold",
            "the wallpaper sink reports no setter for this session",
        );
        return;
    }
    if std::env::var_os(WALLPAPER_OPT_IN).is_none() {
        skip_case(
            "test_across_screens_writes_what_this_desktop_can_hold",
            "this case replaces the desktop wallpaper, so it runs only where \
             that is harmless; the VM job sets SUNLIT_EARTH_E2E_WALLPAPER",
        );
        return;
    }
    if !writes_wallpaper_files() {
        skip_case(
            "test_across_screens_writes_what_this_desktop_can_hold",
            "this session's setter paints the X11 root and writes no file whose \
             size could be checked; test_set_wallpaper reads the root back",
        );
        return;
    }

    // The mode is a stored setting and this is the one case that needs it set,
    // so the config is written rather than driven through the window.
    let config = isolated_config_path();
    fs::write(
        &config,
        "[sunlit.earth]\ndisplay_mode = \"across-screens\"\n",
    )
    .expect("write the throwaway config");

    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) =
        Spawn::new(&socket_name).config(config).start();

    let from = stdout_watcher.line_count();
    send_ipc_command(&socket_name, "set-wallpaper");
    let line = stdout_watcher.wait_for_signal_line_from("wallpaper_", from, PUBLISH);
    assert!(
        line.contains("wallpaper_set"),
        "the engine reported a failure instead: {line}"
    );

    let files = published_wallpaper_files().expect("a local data directory");
    assert!(!files.is_empty(), "a publish that wrote no file");
    assert_the_files_match_the_layout(&files);

    let monitors = sunlit_core::display::monitors().unwrap_or_default();
    let sizes: Vec<(u32, u32)> = files
        .iter()
        .map(|file| {
            let image = image::open(file).expect("a PNG");
            (image.width(), image.height())
        })
        .collect();
    println!(
        "across-screens wrote {sizes:?} for {} screen(s)",
        monitors.len()
    );

    #[cfg(not(target_os = "macos"))]
    if let Some(bounds) = sunlit_core::display::layout::bounds_of(&monitors) {
        let canvas = (bounds.width, bounds.height);
        #[cfg(target_os = "linux")]
        {
            use sunlit_core::desktop::Reach;
            let backend = common::process::as_the_app(sunlit_core::desktop::detect_current)
                .expect("a session with no backend could not have published");
            match backend.reach() {
                Reach::Spanned => assert_eq!(
                    sizes,
                    vec![canvas],
                    "{} spans one image over the whole desktop, so the canvas is \
                     what it should have been handed",
                    backend.desktop
                ),
                Reach::PerMonitor => {
                    let expected: Vec<(u32, u32)> =
                        monitors.iter().map(|m| (m.width, m.height)).collect();
                    assert_eq!(
                        sizes, expected,
                        "{} addresses its monitors, so each one gets its own piece \
                         of the canvas at its own size",
                        backend.desktop
                    );
                }
                Reach::OneImage => {
                    let anchor = sunlit_core::display::layout::resolve_anchor(&monitors, None)
                        .expect("a session with a screen");
                    let screen = &monitors[anchor.index];
                    assert_eq!(
                        sizes,
                        vec![(screen.width, screen.height)],
                        "{} holds one wallpaper for every screen, so it gets the \
                         anchor's piece rather than a canvas it would zoom",
                        backend.desktop
                    );
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            // Windows spans through the shell rather than by being cut, so the
            // one file is the canvas whatever the screen count.
            assert_eq!(sizes, vec![canvas], "the span writes one canvas");
        }
    }
    #[cfg(target_os = "macos")]
    if !monitors.is_empty() {
        let expected: Vec<(u32, u32)> = monitors.iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(
            sizes, expected,
            "macOS has no spanning setter, so each screen gets its own piece of \
             the canvas at its own size"
        );
    }

    // The desktop's own account of what it is holding, for the mode where the
    // image is not the shape any single screen is.
    #[cfg(target_os = "linux")]
    assert_the_desktop_holds_the_wallpaper(&files);

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// A layout that changed, against a real X server, end to end.
///
/// What it proves is the whole path: that a `RandR` change wakes the watcher,
/// that the settle collapses the burst into one query, that the engine sees the
/// new list, and that the desktop was handed images for it. Every layout
/// question below the watcher is decided against fabricated monitor lists in
/// `display::layout` and `tests/engine.rs`; this is the one place a real
/// session's own screens move.
///
/// Gated like the other wallpaper cases, and additionally on this session
/// having a layout it can move at all: two outputs to switch one off, or a
/// second mode to switch to.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_a_layout_change_republishes_the_wallpaper() {
    const CASE: &str = "test_a_layout_change_republishes_the_wallpaper";

    // First, because under Wayland the gate below still passes: it finds the
    // outputs through Xwayland, and the change it then makes moves nothing.
    if session_is_wayland() {
        skip_case(CASE, "xrandr cannot move a Wayland session's outputs");
        return;
    }

    if !wallpaper_supported() {
        skip_case(
            CASE,
            "the wallpaper sink reports no setter for this session",
        );
        return;
    }
    if std::env::var_os(WALLPAPER_OPT_IN).is_none() {
        skip_case(
            CASE,
            "this case replaces the desktop wallpaper, so it runs only where \
             that is harmless; the VM job sets SUNLIT_EARTH_E2E_WALLPAPER",
        );
        return;
    }
    if !writes_wallpaper_files() {
        skip_case(
            CASE,
            "this session's setter paints the X11 root and writes no file, and \
             the files are what this case compares across the change",
        );
        return;
    }
    let Some(mut change) = a_layout_change_this_session_can_make() else {
        skip_case(
            CASE,
            "this session offers no layout change this case can make: it needs \
             two outputs to switch one off or a second mode to switch to, and \
             every change it makes is an xrandr command, so off Linux it always \
             lands here",
        );
        return;
    };
    println!("{CASE}: the change is {}", change.what);

    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    // A wallpaper on the desk first: the engine only renders again for a layout
    // change where it is already holding one.
    let from = stdout_watcher.line_count();
    send_ipc_command(&socket_name, "set-wallpaper");
    let line = stdout_watcher.wait_for_signal_line_from("wallpaper_", from, PUBLISH);
    assert!(
        line.contains("wallpaper_set"),
        "the first publish failed: {line}"
    );
    let before = published_wallpaper_files().expect("a data directory");
    assert!(!before.is_empty(), "the first publish wrote no file");
    let was = sunlit_core::display::outputs().unwrap_or_default();

    let from = stdout_watcher.line_count();
    assert!(
        xrandr(&change.apply),
        "the case cannot change a layout xrandr will not move"
    );
    if sunlit_core::display::outputs().unwrap_or_default() == was {
        skip_case(
            CASE,
            "this session put its own layout straight back, so there is nothing \
             here for the app to have noticed",
        );
        return;
    }

    let line = stdout_watcher.wait_for_signal_line_from("displays_changed ", from, PUBLISH);
    assert!(
        line.contains(&format!("monitors={}", change.monitors_after)),
        "the app was told about a layout that is not the one this case made: {line}"
    );
    let line = stdout_watcher.wait_for_signal_line_from("wallpaper_", from, PUBLISH);
    assert!(
        line.contains("wallpaper_set"),
        "the republish after the layout change failed: {line}"
    );

    let after = published_wallpaper_files().expect("a data directory");
    assert!(!after.is_empty(), "the republish wrote no file");
    assert_the_files_match_the_layout(&after);
    for path in &after {
        assert!(
            !before.contains(path),
            "{} is a path the desktop was already showing, which is a wallpaper \
             that does not visibly change",
            path.display()
        );
    }

    let from = stdout_watcher.line_count();
    assert!(change.guard.restore(), "the layout could not be put back");
    let line = stdout_watcher.wait_for_signal_line_from("displays_changed ", from, PUBLISH);
    println!("{CASE}: the layout came back as {line}");
    let line = stdout_watcher.wait_for_signal_line_from("wallpaper_", from, PUBLISH);
    assert!(
        line.contains("wallpaper_set"),
        "the republish after the layout came back failed: {line}"
    );
    assert_the_files_match_the_layout(&published_wallpaper_files().expect("a data directory"));

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// A burst of re-publishes does not crash plasmashell.
///
/// Plasma's `MediaProxy` keeps a `KDirWatch` on the current wallpaper file, so a
/// file rewritten in its live path can be decoded half-written, and a file
/// deleted and recreated can trip an assertion in the plugin, which on a distro
/// that ships it with assertions live takes the shell down. The other guest
/// desktops read the wallpaper once at set time and never watch it, so only a
/// Plasma session exercises this, and only a rapid re-publish makes the watch and
/// the rewrite race.
///
/// So this publishes several times back to back with no pause and then asks
/// whether plasmashell is still the same process answering D-Bus. A shell that
/// crashed would answer under a new pid, or not answer at all. It is the cheap
/// standing proxy for "it did not crash"; the definitive check stays the hand
/// check on a two-screen Plasma machine.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_plasmashell_survives_rapid_republishing() {
    const CASE: &str = "test_plasmashell_survives_rapid_republishing";
    const BURST: usize = 5;

    if !wallpaper_supported() {
        skip_case(
            CASE,
            "the wallpaper sink reports no setter for this session",
        );
        return;
    }
    if std::env::var_os(WALLPAPER_OPT_IN).is_none() {
        skip_case(
            CASE,
            "this case replaces the desktop wallpaper, so it runs only where \
             that is harmless; the VM job sets SUNLIT_EARTH_E2E_WALLPAPER",
        );
        return;
    }
    #[cfg(target_os = "linux")]
    let is_plasma = common::process::as_the_app(sunlit_core::desktop::detect_current)
        .is_some_and(|backend| backend.desktop == "KDE Plasma");
    #[cfg(not(target_os = "linux"))]
    let is_plasma = false;
    if !is_plasma {
        skip_case(
            CASE,
            "the MediaProxy file watch this exercises is Plasma's; this session \
             is not KDE, so the crash cannot happen here",
        );
        return;
    }
    let Some(before) = plasmashell_pid() else {
        skip_case(
            CASE,
            "plasmashell is not answering the session bus, so it cannot be the \
             survival proxy",
        );
        return;
    };

    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();

    // Several full renders, readbacks, encodes and sets in a row, with nothing
    // between them, which is what makes the watch and the rewrite race.
    for pass in 1..=BURST {
        let from = stdout_watcher.line_count();
        send_ipc_command(&socket_name, "set-wallpaper");
        let line = stdout_watcher.wait_for_signal_line_from("wallpaper_", from, PUBLISH);
        assert!(
            line.contains("wallpaper_set"),
            "publish {pass} of {BURST} failed: {line}"
        );
    }

    // Still the same process, which is what "did not crash" means here.
    let after = plasmashell_pid();
    assert_eq!(
        after.as_deref(),
        Some(before.as_str()),
        "plasmashell is no longer answering as pid {before} after {BURST} rapid \
         publishes, which is the crash this fix removes (now {after:?})"
    );
    assert!(
        plasmashell_answers(),
        "plasmashell stopped answering evaluateScript after {BURST} rapid publishes"
    );
    println!("{CASE}: plasmashell survived {BURST} rapid publishes as pid {before}");

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

// ---------------------------------------------------------------------------
// Export Image over IPC
// ---------------------------------------------------------------------------

/// Send `export-image` and wait for its answer, `SIGNAL:exported path=<path>`
/// or `SIGNAL:export_failed reason=<text>`, returning the line.
fn export_over_ipc(socket_name: &str, watcher: &StdoutWatcher, arguments: &str) -> String {
    let from = watcher.line_count();
    send_ipc_command(socket_name, &format!("export-image {arguments}"));
    watcher.wait_for_signal_line_from("export", from, PUBLISH)
}

/// A PNG and a JPEG exported over IPC are files of the size asked for that
/// decode, and the IPC answer names the file written.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_export_image_writes_a_png_and_a_jpeg_of_the_size_asked() {
    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();
    let folder = TempDirGuard::new();

    for (name, format, width, height) in [
        ("earth.png", "png 3", 640, 360),
        ("earth.jpg", "jpeg 90", 360, 640),
    ] {
        let target = folder.path().join(name);
        let line = export_over_ipc(
            &socket_name,
            &stdout_watcher,
            &format!("{} {width} {height} {format}", target.display()),
        );
        assert!(
            line.contains(&format!("SIGNAL:exported path={}", target.display())),
            "the {format} export did not answer with its path: {line}"
        );
        let image = image::open(&target)
            .unwrap_or_else(|e| panic!("{} does not decode: {e}", target.display()));
        assert_eq!(
            image.dimensions(),
            (width, height),
            "{} has the wrong size",
            target.display()
        );
    }
    let leftovers: Vec<_> = fs::read_dir(folder.path())
        .expect("the export folder")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "earth.png" && name != "earth.jpg")
        .collect();
    assert!(
        leftovers.is_empty(),
        "files left beside the exports: {leftovers:?}"
    );

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// An export wider than any GPU renders fails with the sentence that names
/// the limit, writes nothing, and the app goes on answering.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_export_image_past_the_device_side_fails_and_the_app_keeps_running() {
    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();
    let folder = TempDirGuard::new();
    let target = folder.path().join("too-wide.png");

    let line = export_over_ipc(
        &socket_name,
        &stdout_watcher,
        &format!("{} 100000 100 png", target.display()),
    );
    assert!(
        line.contains("SIGNAL:export_failed reason=")
            && line.contains("is larger than this GPU can render"),
        "an export past the device side was not refused with the limit: {line}"
    );
    assert!(
        !target.exists(),
        "the refused export wrote {}",
        target.display()
    );

    let memory = query_memory(&socket_name, &stdout_watcher);
    assert!(
        memory.rss_bytes > 0,
        "the app stopped answering after the refusal"
    );
    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// `export-cancel` during a large export ends it as cancelled and leaves
/// neither the image nor its temporary file.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_export_cancel_during_a_large_export_leaves_no_file() {
    let socket_name = unique_socket_name();
    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name).start();
    let folder = TempDirGuard::new();

    // A small export first, so the scene is ready and the large one starts on
    // the controller's first look rather than after a wait of unknown length.
    let warm = folder.path().join("warm.png");
    let line = export_over_ipc(
        &socket_name,
        &stdout_watcher,
        &format!("{} 64 64 png", warm.display()),
    );
    assert!(
        line.contains("SIGNAL:exported"),
        "the warm-up export failed: {line}"
    );
    fs::remove_file(&warm).expect("remove the warm-up export");

    let target = folder.path().join("large.png");
    let from = stdout_watcher.line_count();
    send_ipc_command(
        &socket_name,
        &format!("export-image {} 7680 4320 png 9", target.display()),
    );
    std::thread::sleep(Duration::from_millis(1500));
    send_ipc_command(&socket_name, "export-cancel");
    let line = stdout_watcher.wait_for_signal_line_from("export", from, PUBLISH);
    assert!(
        line.contains("SIGNAL:export_failed reason=cancelled"),
        "the export was not cancelled: {line}"
    );
    let left: Vec<_> = fs::read_dir(folder.path())
        .expect("the export folder")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .collect();
    assert!(left.is_empty(), "the cancelled export left {left:?}");

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

/// Ask for an update check over IPC and read the state and version it
/// answers with.
fn check_update(socket_name: &str, stdout: &StdoutWatcher) -> (String, String) {
    let from = stdout.line_count();
    send_ipc_command(socket_name, "check-update");
    let line = stdout.wait_for_signal_line_from("update ", from, SIGNAL_REPLY);
    let field = |name: &str| {
        line.split_whitespace()
            .find_map(|part| part.strip_prefix(name))
            .unwrap_or_else(|| panic!("no {name} in {line}"))
            .to_owned()
    };
    (field("state="), field("version="))
}

/// A check against a loopback copy of the release file: a newer version is
/// offered, the second check is a 304 that answers the same, a file listing
/// only the running version is up to date, and a server that is gone is a
/// failure.
#[test]
#[ignore = "requires desktop environment and GPU"]
#[serial]
fn test_update_check_over_http() {
    let socket_name = unique_socket_name();
    let temp_dir = TempDirGuard::new();
    let cache_dir = temp_dir.path().join("cache");
    fs::create_dir_all(&cache_dir).expect("failed to create the cache dir");
    let running = env!("CARGO_PKG_VERSION");
    let stub = spawn_feed_stub(feed_listing(&["99.0.0", running]));

    let (mut guard, stdout_watcher, stderr_watcher) = Spawn::new(&socket_name)
        .with_update_feed(stub.url())
        .env("SUNLIT_EARTH_CACHE_DIR", &cache_dir)
        .start();

    // The suite's binary is never one a package manager installed.
    stderr_watcher.wait_for_log("how this copy was installed", READY);
    let install = stderr_watcher
        .lines()
        .into_iter()
        .find(|line| line.contains("how this copy was installed"))
        .expect("the install line");
    println!("{install}");
    assert!(install.contains("Archive"), "{install}");

    assert_eq!(
        check_update(&socket_name, &stdout_watcher),
        ("available".to_owned(), "99.0.0".to_owned())
    );
    assert!(
        cache_dir.join("update_feed.json").is_file(),
        "the body is kept"
    );

    let not_modified = stub.not_modified.load(Ordering::SeqCst);
    assert_eq!(
        check_update(&socket_name, &stdout_watcher),
        ("available".to_owned(), "99.0.0".to_owned())
    );
    assert!(
        stub.not_modified.load(Ordering::SeqCst) > not_modified,
        "the second check sent the kept ETag and got a 304"
    );

    stub.publish(feed_listing(&[running]));
    assert_eq!(
        check_update(&socket_name, &stdout_watcher),
        ("up_to_date".to_owned(), "-".to_owned())
    );

    stub.stop();
    assert_eq!(
        check_update(&socket_name, &stdout_watcher),
        ("failed".to_owned(), "-".to_owned())
    );

    quit_and_expect_clean_exit(&socket_name, &mut guard, &stderr_watcher);
}

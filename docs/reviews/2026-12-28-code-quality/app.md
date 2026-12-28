# Review: `crates/sunlit-app` and `crates/sunlit-ui`

Tree cf0518a. Read only, nothing was run. `export.rs`, `ui_callbacks.rs` (production), `time_bar.rs` (production), `app.rs`, and the production parts of `ipc.rs` and `activation.rs` were read in full; `main.slint` was read in large part (its Advanced section by structure and samples); the rest was skimmed with grep. Paths below are relative to `crates/sunlit-app/src` unless they start with `ui/`, which means `crates/sunlit-ui/ui`.

## Summary

The shell is in reasonable shape, and most of the 2026-09-04 findings are fixed: `main.rs` is split, the slider no longer writes the config per tick, the IPC, tray and `PlatformError` panics are handled, `apply_whole_config` exists, the gamma curve is pushed from Rust, and widgets, tray, about and overlays have their own `.slint` files. What is left is growth: `main.slint` went from 1644 to 3481 lines and `ui_callbacks.rs` from 674 to 1496.

Ranked:

1. Bug: Load Defaults and Revert to Saved change the auto-refresh checkbox and interval but never tell the engine or the tray (`ui_callbacks.rs:686-717`). S.
2. `ui/main.slint` can now be split cheaply. The settings are one struct per group, so each Advanced group becomes a component with three bindings. About 1200 lines move out. The previous review's argument against this no longer holds. M.
3. Module cycles all run through a few items (`EngineLink::push_params`, `ipc::signal`, `displays::replace_monitors`, `menu::save_geometry`). Breaking them is small and makes the file splits clean. M.
4. Split `time_bar.rs`, `ui_callbacks.rs` and `export.rs`; all three are over 1000 production lines. M each.
5. Move the large `mod tests` blocks to sibling files. Nothing stands in the way. S to M.
6. A separate crate for the Slint-free code is not worth doing for compile time.

## Bugs

### B1. Load Defaults and Revert to Saved leave the auto-refresh schedule running as before (verified by reading)

`apply_config_to_window` writes `auto_refresh_enabled` and `auto_refresh_interval` into the window (`ui_callbacks.rs:869-876`). `apply_whole_config` then sends `SetTextureResolution`, `SetDisplayPlan` and `push_params`, but no `SetAutoRefresh` (`ui_callbacks.rs:686-717`). Writing a property from Rust does not fire `toggled` or `released` (`ui/main.slint:1036-1037`, `1069-1070`), and there is no `changed auto-refresh-enabled` handler; the only senders of `SetAutoRefresh` are the two callbacks in `app.rs:274-321`. So after either command the engine keeps its old schedule and interval, the tray checkmark keeps its old state (`tray.rs:304-310` is only called from `app.rs:283`), and `prev_enabled` (`app.rs:272`) is stale, so the next enable can skip the immediate refresh. Example: auto-refresh on, choose a saved config with it off via Revert to Saved; the box is unchecked, the wallpaper keeps updating.

Fix: have `apply_whole_config` end by invoking the same path the checkbox uses without the save (for example move `send_auto_refresh` next to it, and follow the tray). `invoke_auto_refresh_changed()` would also save the config, which Load Defaults must not do. A case in `tests/slint_ui.rs` next to the existing `invoke_load_defaults` ones (lines 1192, 2125, 9419) can assert on the command channel. S.

### B2. Minor

- `ipc.rs:107-112` still reads an unbounded line on the accept thread itself (E6 of the previous review). A client that sends no newline also blocks every later command. Only reachable with `--ipc-socket`. `activation.rs` already has the bounded pattern (`take(MAX_BYTES)` at 439). S.
- `export.rs:704-726` gives the wait timer a clone of its own `Rc`, and `stop()` does not drop the closure, so each IPC export that has to wait leaks a timer. The leak part is inferred from Slint's `Timer` semantics. Only the IPC path. S.

## Long files

| File | Total | Production | Tests |
|---|---|---|---|
| `ui/main.slint` | 3481 | 3481 | |
| `time_bar.rs` | 1618 | 1417 | 201 |
| `ui_callbacks.rs` | 1496 | 1383 | 113 |
| `ui/overlays/time-bar.slint` | 1386 | 1386 | |
| `export.rs` | 1314 | 1111 | 203 |
| `activation.rs` | 998 | 737 | 261 |
| `app.rs` | 956 | 924 | 32 |
| `ipc.rs` | 906 | 672 | 234 |
| `ui/overlays/common.slint` | 898 | 898 | |

### `ui/main.slint`

Map: imports and re-exports 1-26; settings structs 27-196; `MainWindow` properties, full screen state machine and callbacks 198-797; menu bar 799-969; sidebar 972-2536 (Advanced groups 1252-2472); splitter 2538; preview 2550-3453, including 77 distinct `root.` names; sheets and blank to the end.

It can be split. Recommended:

| New file | Content | Lines |
|---|---|---|
| `ui/settings.slint` | the structs, `export`ed and re-exported from `main.slint` | 27-196 |
| `ui/panel/rendering.slint` | Rendering | 1252-1299 |
| `ui/panel/camera.slint` | Position, Orientation, Framing | 1301-1487 |
| `ui/panel/datetime.slint` | Date / Time | 1489-1559 |
| `ui/panel/clouds.slint` | Clouds | 1561-1753 |
| `ui/panel/celestial.slint` | Celestial | 1755-2110 |
| `ui/panel/atmosphere.slint` | Atmosphere | 2112-2267 |
| `ui/panel/lighting.slint` | Lighting, Color Correction | 2269-2472 |

What it needs, per group: `in-out property <CloudSettings> settings; in property <CloudSettings> defaults; callback edited();`, and at the call site `settings <=> root.clouds; defaults: root.defaults.clouds; edited => { root.sliders-changed(); }`. Rows keep their shape (`value <=> root.settings.haze.equator`, already the form used at 1636). `modified:` and `reset` stay inside the component, so the rule stated at lines 27-31 (the nesting says which setting belongs where) is unchanged. No Rust property or callback changes, so `ui_callbacks.rs` is untouched.

The extra inputs, from the `root.` references of each group:

- Celestial: `sky-fov-minimum`, `sky-fov-maximum` (keep the `out` properties on `MainWindow`, tests read them).
- Color Correction: `day-gamma-value`, `night-gamma-value`.
- Camera Position: `solar-time-label`, `zoom-display-distance`, `eclipse-follow-label`, `camera-frame-toggled`.
- Date / Time: `hour-label`, `day-label`, `max-day-of-year`, `datetime-edited`, `datetime-override-toggled`.
- Rendering has no settings struct: three option lists, three indices, three callbacks, `renderer-info`. It can stay in `main.slint`.

Cost in tests: element ids are qualified by the declaring component, so 14 ids that `tests/slint_ui.rs` looks up as `MainWindow::...` change their prefix (`longitude-slider`, `latitude-slider`, `zoom-slider`, `solar-time-slider`, `custom-hour-slider`, `custom-day-slider`, `cloud-opacity-slider`, `cloud-haze-equator-slider`, `cloud-gamma-ocean-slider`, `sun-glow-slider`, `rayleigh-intensity-slider`, `day-ocean-color`, `night-ocean-color`, `adapter-line`). The id prefix rule is how Slint behaves as far as I know; it was not run here.

Source-reading tests and what each pins:

| Test | Reads | Effect of this split |
|---|---|---|
| `slint_ui.rs:5307` hint ids | `main.slint` for `property <string> hint-id:`, plus `camera-panel`, `time-bar`, `eclipse-panel` for `hovered-hint` | none while the preview stays |
| `slint_ui.rs:6960` menu roles | `main.slint` | none |
| `slint_ui.rs:7291` tray says Quit | `tray.slint`, `main.slint` | none |
| `slint_ui.rs:8665` menus and sheet | `main.slint`, finds `"    MenuBar {"` with that indent | none |

No xtask or core test reads a `.slint` file by path.

Result: `main.slint` at about 2150 lines. Do not go further for now. The preview (2550-3453) would need most of its 77 `root.` names forwarded, and the menu bar has to be a direct child of the `Window`. Getting under that needs a `global` for shared window state, which changes every `window.get_*` / `set_*` and many tests (L). The keyboard handling (the `key-*` properties and `track-key`, roughly 350 lines inside the preview) is the best second step if wanted, as a `PreviewKeys` component with callbacks.

Compile time: this split does not help it. `slint-build` compiles `main.slint` and all its imports into one generated file in one crate (`crates/sunlit-ui/build.rs`), and `docs/architecture.md:60` puts that at about 10 MB of Rust already isolated in `sunlit-ui`. Inference: any `.slint` edit still rebuilds all of it. One lever worth a measurement: `build.rs:3` sets `with_debug_info(true)` for every profile; the testing backend needs it for element ids, a release build does not.

### `ui/overlays/time-bar.slint` and `common.slint`

`time-bar.slint`: structs 10-83 and leaf components 84-322 (`Glyph`, `TimeButton`, `SpeedRuler`, `DriveLabel`, `Track`) go to `time-bar-types.slint` and `time-bar-parts.slint`; `TimeBar` (323 on) stays, still about 1060 lines. Optional. `common.slint`: `OverlayHints` (47-272) is a table of hint texts and would read better as `hints.slint`; the widgets stay. S each. Keep `hovered-hint:` in the files the hint test reads.

### `time_bar.rs` into `time_bar/`

| New file | Items (current lines) |
|---|---|
| `mod.rs` | window reading and refresh 337-450, 528-713, `register`, transport and setting callbacks 714-910 |
| `transport.rs` | `Transport`, `Action`, `default_rate` 62-195 |
| `text.rs` | labels 197-276, `day_and_month`, `clock_text` 496-508 |
| `shading.rs` | constants 46-60, `altitude_color`, `shading`, `snap_to_season` 278-335 |
| `eclipse.rs` | everything from 912 to 1416 |

Visibility: `on_screen`, `write_time`, `year_fraction`, `refresh` become `pub(super)` for `eclipse.rs`; `refresh_eclipse` and `register_eclipse` become `pub(super)`; the `YEAR_ECLIPSES` write in `refresh_year` (646) moves behind a function in `eclipse.rs`. `pub use` keeps the `sunlit_earth::time_bar::X` paths the tests use. M.

### `ui_callbacks.rs`

| New file | Items (current lines) |
|---|---|
| `camera_callbacks.rs` | 57-117, 119-467, `register_mouse_callbacks` 469-545 |
| `window_bridge.rs` | color helpers 828-850, `apply_config_to_window`, `scene_settings`, `apply_params_to_window`, `settings_from_window`, `read_params_from_window` 852-1154, `read_config_from_window*` 1289-1355 |
| `datetime_fields.rs` | `scene_time_of` through `refresh_datetime_sliders` 1156-1287, labels 1357-1382 |
| `combo.rs` | `ComboIndices`, `set_combobox_indices` 751-826 |
| `ui_callbacks.rs` (left) | change, action and display callbacks 547-749, about 200 lines |

The cast helpers (26-55) are used by other modules and fit `combo.rs` or a `convert.rs`. Re-export from `ui_callbacks` to keep the paths the tests use unchanged. M.

`scene_settings` (120 lines) and `read_params_from_window` (93) are long because they are one field per line and are the documented translation point. Leave them as they are.

### `export.rs` into `export/`

`naming.rs`: constants and pure functions 40-54, 83-221, `thumbnail_size`, plus nearly all the tests. `job.rs`: `Report`, `Job`, `start`, `cancel`, `report`, `encode`, `post`, `remember` 223-242, 753-1015. `dialog.rs`: `browse` 1034-1110. `mod.rs`: `Controller`, `register`, open, close, thumbnail. The `impl Controller` halves in `job.rs` and `dialog.rs` need the fields `pub(super)`. M.

### The rest

`app.rs` is one concern. `run_app` is back to 142 lines (348-489); the placement and windowing polls (651-729, 824-863) could move to `window_state.rs`, which takes about 190 lines out. `activation.rs` is cohesive; split it only along the protocol and UI line (608-675 use `MainWindow`). `ipc.rs` has two concerns: command dispatch (48-401, 623-671) and the signal line formats (403-621) that the e2e suite parses; the latter is a natural `signals.rs`. `dispatch_command` (161 lines) is a flat match and can stay.

## Inline tests

Move to sibling files with `#[cfg(test)] mod tests;` (`foo.rs` gets `foo/tests.rs`, as `sunlit-core/src/cover/tests.rs` does): `mouse_math.rs` (464 of 700 lines), `activation.rs` (261), `about.rs` (259), `autostart/linux.rs` (256), `ipc.rs` (234), `displays.rs` (220), `install.rs` (205), `export.rs` (203), `tray.rs` (203), `time_bar.rs` (201), `camera_controls.rs` (199). Below about 180 lines it is not worth a file, except where the splits above relocate them anyway. S to M in total.

Private access keeps working for a child module. There is no `include_str!` in any of these test modules; the `CARGO_MANIFEST_DIR` paths in `about.rs:556`, `install.rs:233` and `app.rs:944` do not depend on the source file's location. One line-scanning test does apply: `sunlit-core/src/user_state.rs:658-706` walks `src` and allows tokens such as `HKEY_CURRENT_USER` and `"HOME"` by file name (444-470). In the autostart files the tokens are in production code and in the test-only helpers inside the Windows `mod win` (around 376-390), not in the `mod tests` blocks, so moving the latter is safe.

## Dependencies

Non-test edges inside the crate (`crate::` references). `app` depends on everything and nothing depends on it, which is right. The cycles:

| Cycle | Cause | Break |
|---|---|---|
| `engine_client` with `ui_callbacks`, `time_bar` | `push_params` reads the window and refreshes the bar (`engine_client.rs:152-161`); both modules hold an `EngineLink` | make `push_params` a function in `window_bridge`; `EngineLink` only sends |
| `engine_client` with `export`, `time_bar`, `displays` | `event_forwarder` (`engine_client.rs:169-285`) calls all of them | move `event_forwarder`, `show_pause`, `to_image`, `show_framing` to `events.rs`, a leaf under `app` |
| `displays` with `ui_callbacks` | `replace_monitors` uses `ComboIndices` (`displays.rs:213-217`) | move `replace_monitors` to the bridge or to `events.rs` |
| `menu` with `full_screen` | `menu.rs:24` wires full screen, `full_screen.rs:29` calls `menu::save_geometry` | move `save_geometry`, `current_geometry`, `is_on_screen` (`menu.rs:85-132`) to `geometry.rs`; this also removes `ui_callbacks` to `menu` (`ui_callbacks.rs:1347`) |
| `window_state` with `activation` | `window_state.rs:430` uses `activation::startup_time`, `activation.rs:625` shows the window | move `startup_time` into `window_state` |
| `window_state` with `autostart`, `export`, `full_screen` | `window_state.rs:88`, `156`, `183` call them on show and hide | tolerable; the visibility listener already there (`window_state.rs:48`) could carry `export::close` |

Two more edges matter for any crate split: `autostart/mod.rs:75,105` and `tray.rs:193` borrow `percent_encode`, `percent_decode` and `user_part` from `activation`, and `ipc::signal` (the `SIGNAL:` stdout writer, `ipc.rs:665`) is what makes `activation`, `export`, `update` and `engine_client` depend on the whole IPC module and through it on everything it dispatches to. Move `signal` and the percent helpers to a small leaf module. S.

### Should the Slint-free parts be a crate?

Candidates with no Slint dependency in production code: `cli`, `logging`, `session_end`, the protocol part of `activation`, `autostart/{mod,linux,macos,windows}`, `install`, `open` (only its test uses `MainWindow`), `mouse_math`, `camera_controls`, `startup`, and the signal formats in `ipc`. Roughly 4,500 to 5,000 of the crate's 16,600 lines.

Recommendation: no, not for compile time. The generated UI code, which was the expensive part, is already in `sunlit-ui`. The new crate would still depend on `sunlit-core` (`user_state`, config types), so its tests would still build wgpu. These modules are stable OS glue that incremental compilation already handles, and `headless` and `startup` end up in the same binary anyway. This is inference; the measurements running for this review should decide whether `sunlit-app` itself is a significant part of a rebuild. What would pay is the leaf-module moves above, which give the same boundary clarity at S cost. If a crate is ever wanted, those moves are its precondition.

## Other findings

Duplication:

- The wait for a window handle is written twice (`app.rs:698-729` `place_once_created`, `829-863` `report_windowing`). One `when_window_exists(window, f)` helper. S.
- `key=value` signal parsing exists in `ipc.rs:547-570` and again in `autostart/mod.rs:92-107`. S.
- `export.rs`: PNG level to slider position at 395-398 and 467-470; reading the PNG level and JPEG quality back at 785/793 and 1005/1011. Two small helpers. S.
- `mouse_math.rs:11-19`: `wrap_longitude` and `wrap_angle_180` still have identical bodies. S.
- The callback prologue (clone weak and link, upgrade, act, `push_params`) repeats about 30 times in `ui_callbacks.rs` and `time_bar.rs`. A helper function `on(window, link, |win, link| ...)` would only fit the zero-argument ones; leave it unless the files are being split anyway.

Long functions over 100 lines: `ipc::dispatch_command` 161, `run_app` 142, `scene_settings` 120, `event_forwarder` 117, `register_camera_panel` 103. Only `event_forwarder` and `register_camera_panel` would gain from extraction.

Public surface: about 55 `pub` items are used only in their own file (word grep over `src` and `tests`), mostly in `export.rs` (13), `time_bar.rs` (8) and `activation.rs` (7). Several are there for unit tests in the same file, which does not need `pub`. Narrowing them lets `dead_code` work again. `lib.rs` declares every module `pub` for the integration tests, so the compiler reports nothing here. S.

Errors: no `unwrap` or `panic!` in production code; the two `expect`s left are the mailbox poison ones (`engine_client.rs:188`, `208`). `session_end.rs:177` `zeroed<T>` is still generic (E9 of the previous review). `#[expect]` with reasons is now the habit.

Threads and sleeps in production are sound: `activation.rs:604` is a bounded connect retry, `session_end.rs` sleeps in the force-exit guard, `tray.rs` injects its sleep.

## Tests

Only the unit tests in `src` were considered; `tests/slint_ui.rs` and `e2e.rs` belong to the test review. One observation that affects the splits: `slint_ui.rs` is now 10,458 lines with 224 tests, up from 1,165 and 45 at the previous review, and it already has section banners that would serve as module boundaries for a `tests/slint_ui/main.rs` layout.

- `activation.rs:966-969` waits 500 ms to assert that nothing arrives. It cannot flake toward failure, it only costs the half second.
- `logging.rs:177` uses a hand-made temp directory although `test_support::ScratchDir` is available, and compares the appender's date with a second `now_utc()`, which can differ across midnight UTC. Trivial.
- `ui_callbacks.rs` action callbacks are now covered from `slint_ui.rs`, but no case covers what B1 needs: the commands sent by Load Defaults for settings outside `SceneParams`.

## Not verified

- Nothing was compiled or run. The element id prefix change, the Slint timer leak, and all compile time statements are inference.
- `main.slint` lines inside the Advanced groups were sampled; the per-group dependency lists come from a script over `root.` references, which would miss a reference to a sibling element by id.
- `update.rs`, `window_state.rs`, `viewport.rs`, `about.rs`, `displays.rs`, the autostart backends and the overlay `.slint` files were skimmed, so their absence here is weak evidence.

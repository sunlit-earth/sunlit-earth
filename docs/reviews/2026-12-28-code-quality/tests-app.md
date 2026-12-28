# Review notes: the integration tests of `crates/sunlit-app`

Tree cf0518a. Area: `tests/slint_ui.rs` (read in full), `tests/e2e.rs` (read in full), `tests/common/` (`process.rs`, `desktop_linux.rs`, `pixels.rs`, `cloud_stub.rs`, `feed_stub.rs`, `mod.rs` read; `window_rect.rs` skimmed). Nothing was run. Line numbers are of this tree.

## Summary

Both suites are in much better shape than on 2026-09-04: the e2e plumbing is shared (`Spawn`, `quit_and_expect_clean_exit`, four named timeouts, typed signal parsers), and the self-testing and default-pinning cases in `slint_ui` are gone. The main problem now is size. `slint_ui.rs` went from 1550 lines and 53 tests to 10458 lines and 224 tests, and is the only file in the area that clearly needs splitting.

| Rank | Finding | Effort |
|---|---|---|
| 1 | Split `tests/slint_ui.rs` into a directory target with about 20 case modules and a shared `support` module. No Cargo, CI or alias change. | M |
| 2 | Consolidate the element lookup helpers during the split: `the_button`, `the_element`, `the_labeled`, `the_labelled`, `labelled`, `one_element`, `update_button`, `the_card`, `the_descendant` overlap. | S |
| 3 | Two tests install a copy of product callbacks and then assert on the copy (`slint_ui.rs:1124`, `:2158-2177`), although `wired_window` registers the real ones. | S |
| 4 | Tests that read `.slint` source as text came back after being removed once (`slint_ui.rs:5308-5327`, `:6961`, `:7292`, `:8666`). Two are justified, `:7292` is low value, `:8666` hand-rolls a brace parser. | S |
| 5 | e2e: the wallpaper gate is written three times, the publish-and-check block six times. | S |
| 6 | e2e: `test_export_cancel_during_a_large_export_leaves_no_file` depends on a 1.5 s sleep landing inside the export (`e2e.rs:2162`). Flake risk, inferred. | S |
| 7 | Splitting `e2e.rs` (2256 lines, 27 cases) by feature is optional and worth less than rank 1. | M |

## Long files

### `tests/slint_ui.rs`, 10458 lines, all test code

Counts (grep): 224 `#[test]`, 76 textual `create_window()` occurrences, 96 lines using `wired_window`, 4 inline `slint::slint!` blocks.

Concerns are already sectioned by banner comments and by helper clusters. The problem is that helpers are declared beside their first user and then used far away: `press_at` (`:926`, in the ocean colors section) is used by 9 sections, `wired_window` (`:1910`, Sun-fixed section) by 14, `let_pass`, `the_element` and `point_in` (`:2724-2765`, camera panel section) by most of the second half, and `camera` (`:4192`) and `edges` (`:5122`) sit between tests. There is also a `use` in the middle of the file (`:3796`).

#### Proposed layout: `tests/slint_ui/main.rs` plus modules

Cargo discovers `tests/slint_ui/main.rs` as the target `slint_ui`, so `cargo test -p sunlit-earth --test slint_ui` is unchanged, the same way `sunlit-core/tests/engine/main.rs` works. `main.rs` holds the module list, `AA_COUNTS` and the `test_support` path module.

Support (all items become `pub(crate)`):

| Module | Items, with current lines |
|---|---|
| `support/window.rs` | `init` 41-51, `create_window` 62-76, `set_longitude` 78-83, `scratch_user_state` 1924-1942, `wired_window` 1910-1916, `wired_window_and_link` 1945-1971, `release_every_modifier` 3064-3079, `idle_link` 6472-6475, `counter` 6906-6910, `about_window`/`open_tab`/`materialize_about` 2561-2587, `materialize` 1788-1796, `widest_panel_state` 1801-1809, `set_content_size`/`menu_bar_height` 5096-5119 |
| `support/find.rs` | `the_button` 291, `all_of` 298, `the_element` 2724, `one_element`/`all_elements` 2512-2520, `the_labeled` 3827, `labelled` 6478, `the_labelled` 8238, `the_descendant` 5129, `texts_on_screen` 6669, `edges` 5122, `point_in` 2731, `overlap` 5722 |
| `support/input.rs` | `press_at` 926, `click_at` 2593, `hold_at`/`release_at`/`let_pass` 2738-2765, `drag_to` 2795, `click_the_globe`/`key_down`/`key_up`/`tap` 3042-3085, `choose`/`menu_texts`/`view_toggles` 6882-6903 and 7017-7027, `hint_over` 5137 |
| `support/scene.rs` | `resolved`/`east_of`/`rows_shown`/`last_pushed` 1974-2002, `excursion_commands`/`open_the_bar` 3800-3824, `paused` 3854, `running_at`/`clock_ladder` 4117-4135, `camera` 4192-4204, `holds` 8251 |

Case modules:

| Module | Current lines | Tests | Approx. lines |
|---|---|---|---|
| `params.rs` | 85-263 | 4 | 180 |
| `resets.rs` (with `Part`, `part_of`, `panel_parts`, row and slider helpers 269-443) | 265-867 | 10 | 600 |
| `ocean.rs` | 869-1115 | 5 | 250 |
| `config.rs` (load defaults, save, geometry) | 1117-1275, 1358-1504, 7210-7285 | 9 | 380 |
| `panel.rs` (visibility, sidebar widths, adapter line, loading line) | 1277-1356, 1774-1898, 2613-2638, 2691-2717 | 10 | 270 |
| `displays.rs` (with the sky slider test) | 1506-1772 | 8 | 270 |
| `sun_fixed.rs` (with the preset button test) | 1900-2209 | 6 | 250 |
| `about.rs` | 2211-2611, 2640-2689, 7300-7317 | 12 | 470 |
| `camera_panel.rs` (with `cursor`) | 2719-3308 | 13 | 560 |
| `guides.rs` | 3310-3561 | 3 | 250 |
| `time_bar.rs` (date and time group, transport keys) | 3725-4101 | 10 | 380 |
| `held_keys.rs` | 3563-3723, 4191-4713, 4759-5042 minus shuttle cases | 22 | 900 |
| `shuttle.rs` (J and L) | 4102-4189, 4257-4288, 4394-4430, 4527-4559, 4756-4790, 4832-4857, 4990-5060 | 8 | 320 |
| `hints.rs` (hover hints, shortcut sheet, key caps, speed list and speed hint) | 5094-5554, 5610-5681, 6208-6379 | 8 | 700 |
| `bar_layout.rs` | 5556-5608, 5683-6206, 6381-6469 | 12 | 660 |
| `menu.rs` (menus, tray, autostart, version notices) | 6471-7208, 7287-7298 | 18 | 750 |
| `full_screen.rs` | 7319-8210 | 24 | 890 |
| `export.rs` | 8212-8940 | 16 | 730 |
| `eclipse.rs` | 8942-9531 | 12 | 590 |
| `update.rs` | 9533-10021, 10414-10458 | 12 | 530 |
| `update_layout.rs` | 10023-10412 | 2 | 390 |

The line counts are approximate. The per-module test counts add up to 224.

What the move has to take care of:

- Relative paths gain one level: `#[path = "../../sunlit-core/src/test_support.rs"]` (`:23`), `include_bytes!` (`:9537`), and `include_str!` (`:5313-5325`, `:6961`, `:7292-7293`, `:8666`). These fail at compile time, so nothing can go unnoticed.
- The `slint!` import `"../sunlit-ui/ui/overlays/common.slint"` (`:6272`) resolves today. `slint-macros` 1.19 bases it on the invoking file's path where the span gives one and on `CARGO_MANIFEST_DIR` otherwise (`slint-macros-1.19.0/lib.rs:476-490`). Check it when the block moves; it may need another `../`.
- Test names gain a module prefix. Substring filters keep working.
- `sunlit_core::user_state`'s source scan walks `tests/` recursively (`user_state.rs:650-663`), so it keeps covering the new files.
- `docs/testing.md` names `tests/slint_ui.rs` at lines 33, 43 and 181 and in later paragraphs.

#### The inline `slint!` blocks

Four, each compiled by a proc macro expansion inside the test crate:

| Component | Lines | Used by |
|---|---|---|
| `FamilyProbe` | 2642-2654 | the monospace family test |
| `WordProbe` | 5439-5450 | the shortcut sheet card test |
| `SqueezedCap` (imports `common.slint`) | 6270-6293 | the squeezed key cap test |
| `ClipboardProbe` | 10416-10425 | the update window's Copy test |

Inference, not measured: they are small and their share of the target's compile time is likely minor beside type checking and code generation for 10k lines of test code and the link against `sunlit-earth` and Slint. I would not remove them. If the compile measurements show macro expansion matters, the four components can sit in one `slint!` invocation in `support/probes.rs`.

Splitting into modules of one target does not reduce the clean build time of the target. Do not split into several integration targets, since each adds a link of the whole app (inference).

### `tests/e2e.rs`, 2256 lines

27 cases and about 300 lines of case-specific helpers. It is readable and each function is one thing. If split, use `tests/e2e/main.rs` with `#[path = "../common/mod.rs"] mod common;` (keeping `tests/common/` where it is, because `user_state.rs:478` names `sunlit-app/tests/common/process.rs` as the only allowed spawner):

| Module | Current lines |
|---|---|
| `render.rs` | 97-250 |
| `lifecycle.rs` (binary, tray, windowed, session end, single instance, hide and show) | 84-95, 252-529, 627-642, 762-782 |
| `autostart.rs` | 531-625 |
| `window.rs` (F11, saved geometry, full screen cover, windowing) | 644-760, 1382-1563, 1580-1617 |
| `resources.rs` (clouds memory, memory report, packs) | 784-1199 |
| `wallpaper.rs` | 45-82, 1201-1380, 1565-1578, 1682-2036 |
| `displays.rs` | 1619-1680 |
| `export.rs` | 2038-2177 |
| `update.rs` | 2179-2256 |

`#[serial]` holds across modules of one binary, so nothing changes in behavior.

### `tests/common/`

`process.rs` (887 lines) holds spawning, watchers, IPC, temp dirs, session probes and log parsing. It could give the watchers their own file (604-814), but it is coherent enough to stay. The other files should stay whole.

## Inline tests

None. These are integration targets.

## Dependencies

- `slint_ui` uses `sunlit_earth::{ui_callbacks, displays, engine_client, time_bar, about, activation, autostart, tray, window_state, menu, viewport, full_screen, export, update, install}` and the generated UI types, plus `sunlit_core::{color, config, params, display, scene, engine, update, user_state}`. It is a test of the app's controllers over the real UI, so in a crate split it follows whichever crate owns those controllers.
- It reaches into two sibling crates by path: `sunlit-core/src/test_support.rs` and a `sunlit-core` fixture, and four `.slint` files of `sunlit-ui`. A crate move breaks these at compile time.
- `e2e` uses `sunlit_earth::{ipc, autostart, session_end}` and `sunlit_core::{assets, display, desktop, wallpaper, user_state, engine::wallpaper_sink}`. It links core for signal types and platform queries.
- No cycles in the test code.

## Other findings

### Duplication and drift

- Element lookup (rank 2). `the_element` (`slint_ui.rs:2724`), `one_element` (`:2512`) and the inline `assert_eq!(found.len(), 1)` blocks (`:478-479`, `:780-781`, `:835`, `:858-859`, `:880-882`, `:1890-1891`, `:2635-2636`, `:8743-8745`) are the same operation. `the_labeled` (`:3827`, buttons only), `the_labelled` (`:8238`, any role), `the_button` (`:291`, any element) and `update_button` (`:9626`) differ only in the role filter and the root. A lookup generic over the root (`&impl ElementRoot`) would serve all three window types.
- `edges` (`:5122`) and `rectangle_of` (`:8748`) return the same rectangle in two shapes.
- `[1, 2, 4, 8]` is written out 9 times although `AA_COUNTS` exists (`:27`), and `use` of items already imported is repeated inline with full paths throughout (`sunlit_earth::ui_callbacks::...`).
- `capture_open_url` (`:2522`) and `capture_update_url` (`:9634`) are the same function for two window types.
- `SWITCH_SETTLES` (`:7349`) restates the delays in `full_screen.rs` as `100 + 500 + 32`, so a changed wait there shows up as unrelated assertion failures.
- e2e: the three-part wallpaper gate with identical messages at `e2e.rs:1693-1707`, `:1845-1859`, `:1969-1983` could be one `wallpaper_gate(CASE) -> bool`. The publish block (`line_count`, `set-wallpaper`, wait for `wallpaper_`, assert `wallpaper_set`) is at `:1278-1284`, `:1730-1736`, `:1885-1891`, `:1915-1919`, `:1937-1941`, `:2012-2018`. The tray gate repeats at `:256`, `:460`, `:496`. `app_command().arg("displays")` plus status check at `:1357-1366` and `:1386-1395`.
- e2e: `check_update` (`:2181-2192`) splits `state=` and `version=` by hand while memory, displays, autostart and windowing signals have typed parsers beside their producers (`update.rs:446` writes the line).
- `TempDirGuard` (`common/process.rs:285-328`) duplicates `test_support::ScratchDir`, which `slint_ui` already uses. Its name is pid plus milliseconds, so two guards made in the same millisecond would share a directory; no current case makes two.
- `#[allow(clippy::...)]` remains at `slint_ui.rs:3347`, `e2e.rs:795`, `:1050` and `common/process.rs:833`, against the `#[expect(..., reason)]` convention the last cleanup established.

### Left over from the previous review

Checked and fixed: D-1, D-2, D-3 (spawn and quit helpers), C-1 (timeouts), D-4 (typed signals), B-1 (harness split), E-1 (watchers in the render case), E-3 (job timeouts are 75 and 90 minutes), F-1 to F-6 (redundant `slint_ui` cases).

Still open, all minor:

- E-2: `isolated_state_dir()` is never cleaned (`common/process.rs:337-341`); one config file per spawn accumulates in the temp directory.
- E-4: the cloud stub thread has no stop (`common/cloud_stub.rs:43-51`), while `feed_stub` does.
- C-4: `test_binary_exists` is `#[ignore]`d and needs no desktop (`e2e.rs:84-95`).
- F-9: `test_tray_hide_show_cycle` (`e2e.rs:630`) is still a boot that `test_gpu_persistence_after_hide` (`:769`) nearly covers.
- G-1: `parse_memory_entries` compiles its regex per call (`common/process.rs:405`).

## Tests

### Redundancy and low value in `slint_ui`

- `test_load_defaults_fires_a_callback_that_can_reset_the_window` (`:1123-1157`) asserts on a handler it wrote itself. `test_load_defaults_applies_the_whole_config_the_app_would` (`:1168`) runs the real one. Keep only the check that the "Load Defaults" button exists and fires, or move it into the real case.
- `test_every_preset_button_fires_the_index_it_is_named_for` (`:2149`) reimplements `apply_preset` in its handler (`:2160-2176`) because it "cannot do without an `EngineLink`". `wired_window` provides one, so the test can press the buttons against the real callback and drop the copy.
- `test_window_creates_successfully` (`:85-88`) is covered by every other case.
- The two 27-field tests (`:117-263`) list every value by hand, one per direction. `test_the_ocean_colors_round_trip_through_scene_params` (`:961-977`) shows the shorter form: apply a `SceneParams` with non-default values, read it back, compare the whole struct. One such test with a fully non-default value would also cover fields added later only if the value is updated, so this saves lines rather than adding coverage.
- `test_the_tray_says_quit` (`:7291-7298`) checks that a source file contains a literal and that two files do not contain another.
- The source readers at `:5308-5327` (every hint id is classified) and `:6961-6975` (menu roles no backend can observe) earn their place. `:8665-8692` counts braces line by line to find callback bodies and will misread a brace inside a string or comment; keep it only if the property cannot be observed.

Apart from these, I found little real redundancy. The long runs of held-key and full-screen cases each pin a distinct behavior.

### Time and stability

- `slint_ui` uses mock time throughout; it has no `sleep`. The one wall-clock read (`:3777-3789`) has tolerance on both sides. Its run time was 0.61 s for 45 tests on 2026-09-04; it was not measured now.
- Inference: the heaviest `slint_ui` cases are those building a fresh wired window per loop iteration, for example `:4212` (42 windows), `:4496` and `:4717` (about 31 each), `:3640` (25) and `:662` (one per heading and group).
- Slint keeps modifier state per thread, and `wired_window` releases every modifier (`:1969`). `create_window` alone does not, which is fine while each libtest test has its own thread.
- `test_the_path_field_stays_editable_and_warns_before_replacing` (`:8382-8392`) and `:8508` use `std::env::temp_dir()` with pid-named files instead of `ScratchDir`, which the same file already uses.
- e2e unconditional sleeps: `:517` (3 s, a negative assertion), `:869` (8 s, twice), `:1184` (20 s), `:2162` (1.5 s). The first three assert that something does not happen, so a fixed wait is reasonable. The last one is different: it needs the export to be running when it sends `export-cancel`. On a fast GPU the 7680x4320 export could finish first, and the case would then fail on `SIGNAL:exported` (inference, never observed). Waiting for a progress or started signal before cancelling would remove the dependency.
- The expensive e2e case is the fresh install pack build, 297 s of about 519 s in the Windows guest (`docs/testing.md`, "The e2e suite's own budget"). That is the behavior under test.

### Bugs

None found in the test code or in the product code it exercises.

## Not verified

- Compile time of either target, and the cost of the `slint!` blocks.
- Current run time of `slint_ui`.
- Whether the `slint!` import path needs changing after the file moves.
- The export cancel flake, which is inferred from the code.
- `window_rect.rs` was only skimmed.
- The exact line counts of the proposed modules.

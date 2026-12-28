# Code Quality and Technical Debt Review

Date: 2026-12-28. Tree: commit `cf0518a` (0.6.1-beta.1). Scope: all four crates, the shaders, the `.slint` sources and the tests. Status: findings, recommendations and the maintainer's decisions of the same day (section 9). Of the recommendations, only the test placement rules are in place, in CLAUDE.md.

The maintainer named four concerns: compile times and whether smaller crates would help, the many files over 1000 lines, unit tests mixed into source files, and the run time and stability of the tests. This document is the synthesis. The per-area notes, with split plans down to line ranges, are in [2026-12-28-code-quality/](2026-12-28-code-quality/).

## 1. Summary

The code is in good shape. Nearly all findings of the September review are fixed, and the reviewers found no structural problem in production code. The tree has grown from 44,000 reviewed lines to 157,000 (now with the xtask included), and the debt is mostly that growth: files that were never divided, tests that share a file with their subject, and a few small dependency cycles.

1. **Splitting `sunlit-core` will not fix compile times.** After an edit, the workspace rebuilds in 3 to 10 seconds. The long waits are cold dependency builds, and commands that each compile their own variants of the same dependencies. Both have cheap fixes in configuration and in how commands are written (section 3).
2. **Moving unit tests to sibling files has a measured benefit.** A change to a test in its own file rebuilds in 4.2 s, a change inside a `sunlit-core` source file in 10 s, because cargo does not rebuild the library for a file only the test build reads.
3. **Six bugs were confirmed by reading the code**, three of which can affect users: a corrupt or briefly unreadable config file is overwritten with defaults, Revert to Saved and Load Defaults do not reach the auto-refresh schedule, and the wallpaper sweep can delete a file a second monitor still shows (section 4).
4. **29 source files exceed 1000 lines, but only 10 have that much production code.** Moving tests out settles the other 19. The two largest files in the repository are test files: `slint_ui.rs` (10,458 lines) and `render_pipeline.rs` (5870).
5. **The engine test target is 67 s of a 107 s run.** About 40 s of its serial work is fixed sleeping, most of which `finish_tick` can replace with a check that is also stricter.

Recommended order: the bugs, then the build settings, then the mechanical test moves, then the file splits (section 10).

## 2. Method

- Eight reviewers in parallel, one per area, reading only. Each read the large production files of its area in full and skimmed the rest. Their notes say what was not read.
- Compile measurements in a separate clone on the development desktop (Ryzen 7 5800X, 16 threads, Windows, MSVC linker, Defender real-time protection on). Incremental figures are two samples each: one after adding a private function, one after removing it. Cold figures are single runs.
- One full run of `cargo test --workspace --no-fail-fast` with the real textures: 2252 passed, 0 failed, 28 ignored.
- The six bugs in section 4, the module cycles and the main test findings were checked against the code a second time. Remaining claims in the notes rest on one reviewer.

Where the notes speculate about compile time, the figures here take precedence.

## 3. Compile times

### 3.1 Where the time goes

| Situation | Time |
|---|---|
| Edit in `sunlit-core`, `cargo check` | 2.6 s |
| Edit in `sunlit-core`, `cargo build` | 5.7 to 6.0 s |
| Edit in `sunlit-core`, `cargo test --no-run` | 9.6 to 10.0 s |
| Edit in `sunlit-app`, `cargo build` | 4.5 to 4.7 s |
| Edit in `sunlit-app`, `cargo test --no-run` | 6.1 to 6.2 s |
| Edit in `slint_ui.rs`, `cargo test --no-run` | 4.5 s |
| Edit in `sunlit-core/src/cover/tests.rs`, `cargo test --no-run` | 4.2 s |
| Edit in the xtask, `cargo test --no-run` | 3.2 s |
| A `.slint` file touched, `cargo test --no-run` | 12 s |
| Cold, `cargo test --no-run`, 664 units | 271 s |

Within the 10 s for a core edit, `sunlit-core` itself is 1.7 s. The rest is the unit test builds of core and the app (about 6 s each, side by side) and linking the integration test binaries.

### 3.2 Each command compiles its own dependencies

Cargo resolves features for the packages a command selects. `-p` selects one package, so the same dependency gets a different feature set, and with it another copy, than under a plain `cargo test`. In a target directory where `cargo test` and `cargo build` were both up to date:

| Command | First run | Crates compiled |
|---|---|---|
| `cargo build -p sunlit-earth` (what `cargo app` builds) | 38 s | 20 |
| `cargo build -p xtask` (what `cargo xtask` builds) | 28 s | 31 |
| `cargo test -p sunlit-core --no-run` | 86 s | 83 |
| `cargo test -p sunlit-earth --no-run` | 15 s | 1 |
| `cargo build --bin sunlit-earth`, no `-p` | 1 s | 0 |
| `cargo build --bin xtask`, no `-p` | 1 s | 0 |
| `cargo test --test engine --no-run`, no `-p` | 1 s | 0 |

The copies are cached, so this is paid once per variant after each toolchain change, dependency update, clean or sweep. After an edit, though, the workspace crates are rebuilt again for each variant used, and the copies add to the size of `target/`.

Decided (S): change the aliases to `app = "run --bin sunlit-earth"` and `xtask = "run --bin xtask"`, and document `cargo test --test engine` instead of `cargo test -p sunlit-core --test engine` in CLAUDE.md and `docs/testing.md`. The builds were measured; the `run` form was not, so check it once. The trade is that `cargo xtask` then resolves features for the whole workspace, which on a machine that builds nothing else means more to compile. The CI jobs and the VM builds should keep `-p`.

`cargo build` after `cargo test` still compiles 24 crates (62 s), because the `naga` dev-dependency turns on `msl-out` and so changes `naga` and everything above it. Turning that feature on for the normal dependency too should close the gap, at the price of compiling the Metal writer into the shipped binary on every platform. Not tried, and worth it only if the 62 s are felt. Cargo's own setting for this, `resolver.feature-unification`, is still unstable in 1.100.

### 3.3 Build tools are optimized like runtime code

`[profile.dev.package."*"] opt-level = 2` is right for wgpu, image decoding and Slint's renderer. It also applies to proc macros and build tools such as `syn`, `bindgen` and `i-slint-compiler`, which run for moments. `build-override` cannot undo it, because `package."*"` takes precedence; only overrides by name can.

| Cold `cargo test --no-run` | Wall | Sum of unit times |
|---|---|---|
| Today | 271 s | 3225 s |
| 78 build-only crates at `opt-level = 0` (`i-slint-compiler` at 1), `sunlit-ui` without its test harness | 205 s | 2344 s |

That is 24% less wall time, and the smaller sum should matter more on CI runners with few cores. Incremental times did not change measurably (9.3 s for a core edit, 13 s for a touched `.slint` file). An earlier baseline of 350 s ran beside the reviewers and is discarded. The list is in the appendix; a shorter one of the expensive names probably gets most of the gain, which is inference.

Two related changes, both S:

- `[lib] test = false` and `doctest = false` in `crates/sunlit-ui/Cargo.toml`. The crate has no tests, yet `cargo test` compiles its 10 MB of generated code a second time as an empty harness (42 s of CPU in a cold build). This is part of the measurement above.
- The workspace builds `resvg` and `usvg` twice, 0.49 for Slint and 0.50 for the xtask. Pin the xtask to Slint's version.

### 3.4 Would smaller crates help?

Not for build time. In a cold build, `sunlit-core` finishes well before the end and is not on the critical path, which runs through `i-slint-compiler`, `sunlit-ui` and the app. In an incremental build it is 1.7 s of 10. Most core edits are in modules that nearly everything depends on, so a split would rebuild nearly as much, plus the overhead of more crates. This agrees with the decision in the `sunlit-ui` plan of 2026-10-25.

There is an architectural case for one new crate, `sunlit-platform`, and the maintainer favors it. It holds `wallpaper`, `desktop`, `display` and `cover`, and the utilities both sides need: `user_state`, `env_override`, `files` and `image_file`. Those four depend on nothing else in core, so they need no crate of their own; the base crate the platform notes propose is dropped. `sunlit-core` depends on `sunlit-platform` and the app on both. The framing math of `display/layout.rs` stays in core, because it needs `SceneParams`.

It takes about a dozen OS dependencies out of the rendering core, lets the compiler enforce the boundary, and lets the area's roughly 175 tests run without building wgpu. It costs some `pub(crate)` items becoming `pub`, and it does not shorten a normal build. The cycles of section 7 between these modules and the rest of core have to be broken first. Effort L.

Not recommended: a renderer or engine crate (about 30 `pub(crate)` renderer methods would become public), a Slint-free app crate (it would still depend on `sunlit-core`), and splitting the xtask (the app never compiles it).

### 3.5 Tried, optional

Linking with `rust-lld` took the test build after a core edit from 9.6 to 10.0 s down to 8.0 to 8.4 s. The gain is small, and the release builds would need a decision of their own. Merging the `render_pipeline`, `shading` and `bc7` test binaries saves two links that run in parallel with longer ones, so the gain is small as well. Do it for the shared code (section 6), not for speed.

## 4. Bugs

All six were confirmed by reading the code involved. None was reproduced by running the app.

| # | Bug | Where | Effort |
|---|---|---|---|
| 1 | Settings can be lost. When `config.toml` does not parse, or cannot be read for any reason, `load_config` returns the defaults. Closing the window then loads, sets the geometry and saves, which replaces the file with defaults. The migration path keeps a backup, this one does not. | `config/window_geometry.rs:17`, `config/mod.rs:601-689` | S |
| 2 | Revert to Saved and Load Defaults change the auto-refresh checkbox and interval in the window only. `apply_whole_config` sends no `SetAutoRefresh`, so the engine keeps its old schedule and the tray its old checkmark. | `sunlit-app/src/ui_callbacks.rs:686` | S |
| 3 | The wallpaper sweep can delete a file still on screen. Off macOS, only the new generation and the last committed one are kept. In one screen mode with several monitors, the second publish removes the file the other monitors still point to. The same follows when a setter fails twice in a row, because the commit runs before the setter. The test for this stops one publish too early. | `wallpaper/mod.rs:357-440`, test at `:844` | M |
| 4 | If the cached cloud image is missing or damaged but its sidecar is intact, the next poll still sends the ETag, gets a 304 and shows no clouds until a new map is published upstream. | `assets/cloud_fetcher.rs:355`, `:451` | S |
| 5 | A failed e2e suite build in the xtask does not show the compiler errors. They arrive as JSON on stdout, and only the WSL path prints them. | `xtask/src/guest/artifacts.rs:349-375` | S |
| 6 | `--allow-expired-image` does not reach the builder guest, so on a Linux host the e2e run for Windows still refuses. | `xtask/src/guest/artifacts.rs:287`, `:545` | S |

What a desktop shows once its wallpaper file is gone (bug 3) was not tested. Suggested fix: sweep only after the setter succeeded, and keep each generation some monitor was last painted from.

Two smaller defects: a blank `WGPU_ADAPTER_NAME` matches every adapter and takes the first one instead of the best (`wgpu_init.rs:270`), and `TileLoader::purge` clears `taken` but not `in_view` (`engine/tile_loader.rs:1012`), which would panic at line 730 if the call order around it changed. The app does not reach that today.

## 5. File size and inline tests

### 5.1 Metrics

| | Lines |
|---|---|
| Rust, Slint and WGSL in total | 156,600 |
| Production Rust in `src/` | about 70,000 |
| Unit tests inside `src/` | about 39,000 |
| Source files over 1000 lines | 29 |
| of those, over 1000 lines of production code | 10 |
| Files with more than 200 lines of inline tests | about 65 |

### 5.2 Move the tests first

The rule, now in CLAUDE.md: new tests go to the crate's `tests/` folder, inline tests are for what has to reach private items, and an inline module over about 200 lines moves to a sibling file, `foo.rs` with `#[cfg(test)] mod tests;` and `foo/tests.rs`. `cover/tests.rs` is the precedent. As a child module it keeps access to private items. The change is mechanical and moves most of the 39,000 lines. It also gives the faster rebuild from section 3.1 whenever only a test changes.

Known obstacles, all small:

- `nothing_reaches_user_state_around_this_module` exempts exactly `sunlit-core/src/user_state.rs` (`user_state.rs:690`), so moving that file's own tests fails it until the new path is exempt too.
- `include_str!` and `include_bytes!` paths may need one more `../`. A wrong path does not compile.
- An xtask test looks for `fn resolve_textures(` in the text of `sunlit-app/src/startup.rs` (`xtask/src/guest/artifacts.rs:1244`), so that function cannot move unnoticed.

### 5.3 Then split what is still too long

| File | Production lines | Split | Effort |
|---|---|---|---|
| `xtask/commands/dist.rs` | 2111 | build, record and verify parts; shared items out of reach of `bundle` | M to L |
| `xtask/commands/vm.rs` | 1877 | a `session/` module that five other modules already use, leaving about 550 lines | M to L |
| `sunlit-core/engine/mod.rs` | 1632 | `setup`, `preview`, `automatic`, `wanted`, leaving about 900 | M |
| `xtask/commands/bundle.rs` | 1451 | see the notes | M |
| `sunlit-app/time_bar.rs` | 1417 | a `time_bar/` directory | M |
| `sunlit-app/ui_callbacks.rs` | 1383 | callbacks apart from the config bridge | M |
| `xtask/provider/hyperv.rs` | 1159 | see the notes | M |
| `sunlit-core/engine/tile_loader.rs` | 1112 | `drag.rs` and `worker.rs` | S |
| `sunlit-app/export.rs` | 1111 | see the notes | M |
| `sunlit-ui/ui/main.slint` | 3481 | one component per Advanced group, leaving about 2150 | M |
| `sunlit-core/shaders/sphere.wgsl` | 1547 | by section; the build already concatenates two files | M |

`main.slint` can be split now because its settings are one struct per group, which was not so in September. The Rust side does not change; 14 element ids in `slint_ui.rs` get a new prefix. It does not shorten compilation, since `slint-build` still writes one file.

Below 1000 production lines, `display/layout.rs` and `scene/eclipse.rs` are worth splitting because they hold separate concerns. Leave whole once their tests are out: `build_hyperv.rs`, `residency.rs`, `params.rs`, `sun_occlusion.rs`, `transcoder.rs`, `choose.rs` and `teardown.rs`. A length limit is a prompt to look, not a reason to cut a single algorithm in half.

### 5.4 The two large test files

Turn both into directory targets, the way `tests/engine/` is laid out. Target names and commands stay the same.

- `slint_ui.rs`: 224 tests, up from 53 in September. About 21 case modules under 900 lines each and four support modules. Helpers are now declared beside their first user and called thousands of lines away, and five overlapping element lookups can become one set. Effort M.
- `render_pipeline.rs`: 52 tests in about ten modules. Effort M, together with section 6.

## 6. Test suite

| Target | Tests | Time |
|---|---|---|
| `engine` | 180 | 67.0 s |
| `slint_ui` | 224 | 6.5 s |
| xtask unit | 713 | 6.2 s |
| `soak` | 1 | 6.1 s |
| `sunlit-core` unit | 834 | 5.8 s |
| `golden` | 29 | 3.9 s |
| `render_pipeline` | 52 | 2.2 s |
| `shading`, `bc7`, app unit | 246 | 3.0 s |
| Whole run | 2252 | 107 s |

`docs/testing.md` records 46 s for the engine target on this machine. One run does not explain the difference.

1. **Replace fixed sleeps in the engine target (S to M).** The reviewer counted about 40 s of waiting to show that nothing happens, 26 of them in `clouds.rs`, and estimates 32 s can go through `finish_tick`. Cases run up to eight at a time, so the wall time gain will be a fraction of that on this desktop and larger on small runners. The present checks are also weaker: `drained_frame` (`tests/engine/harness.rs:323`) misses a wrong frame that arrives after its sleep.
2. **Put the cloud retry on the injected clock (M).** `rest_while_enabled` (`engine/cloud_worker.rs:255`) sleeps on wall time, against the rule in CLAUDE.md. Three cases race a real 15 s backoff, which makes them the most likely to fail on a loaded machine.
3. **Start fewer engines (M, measure first).** A run starts about 100 engines, and `tests/engine/main.rs` puts a start at 1.3 s. Fifteen of the 22 readiness cases also rebuild fixture packs that already exist.
4. **Test the production setup (M).** `render_pipeline.rs` copies the bind group layout, bind group, pipelines and blend states by hand, so a change to the real ones goes unnoticed. Export the originals and delete about 250 lines. A 460 line GPU readback of uniform offsets can be replaced by asking `naga`, already a dev-dependency.
5. **Fix tests that do not test their name (S).** `day_side_brighter_than_night_side` (`render_pipeline.rs:845`) never looks at the night side. Two `slint_ui` cases (`:1124`, `:2158`) install copies of product callbacks and assert on the copies.
6. **Move `the_real_day_packs_store_the_sea_ice_and_flag_the_open_water` out of the default run (S).** It starts no engine and tests the texture assets, for about 10 s according to `docs/testing.md`.
7. **Make the cloud unit tests ignore the developer's shell (S).** They read `SUNLIT_EARTH_CLOUD_URL`, which already made a run fail once, as the `sunlit-ui` plan records.

The unit tests need no work for speed, and the soak test is sound.

## 7. Module cycles

Each hangs on one or two items and is an S fix unless noted. They are worth breaking whether or not a crate is ever split off.

| Cycle | Cause | Fix |
|---|---|---|
| `engine`, `wallpaper` | the job types in `engine/wallpaper_sink.rs` | move the file to `wallpaper` |
| `update` on `engine` | `engine::clock` | move it to the crate root |
| `memory`, `renderer`, `assets` | the memory budget reads renderer and asset constants (`memory/mod.rs:91-100`) | move the budget out of `memory` |
| `assets`, `renderer` | `MAX_TILED_LEVELS` (`assets/tiles/mod.rs:115`) | move the constant |
| `config` on `renderer` | `resolve_sample_count` (`config/mod.rs:756`) | move the function |
| `scene`, `display` | `SKY_FOV_MIN` and `SKY_FOV_MAX` (`scene/sky_lens.rs:18`) | move the constants |
| `display`, `wallpaper` | the Windows monitor enumeration lives in `wallpaper`, with a second copy in `cover` | move it to `display/windows.rs` (M) |
| `desktop`, `wallpaper` | `desktop/probe.rs:100` | pass the directory in |
| `params`, `config`, `display` | `config` uses `DisplayMode` and `Rect` from `display/layout.rs`, whose framing math uses `SceneParams`, which uses `AppConfig` | split `layout.rs`: geometry apart from framing (M). `params` then depends on `config` one way |

In the xtask, `guest` and `provider` call up into `commands::vm`. The `session/` split removes that.

If a crate is added later, extend the user state scan, which has a fixed list of three crates (`user_state.rs:662`) and would silently skip a fourth, and the log filter `sunlit_core::cover` in `tests/e2e.rs:1413`.

## 8. Other debt

1. **`AppConfig` repeats `SceneParams` field for field.** Embedding it with `#[serde(flatten)]` would take a new shader parameter from 14 edits to 11 and remove about 160 lines. Decided against: the benefit is too small.
2. **Setter programs and `xrandr` run without a timeout on the engine thread (S).** A hanging `gsettings` would stop rendering (`wallpaper/linux.rs:111`, `display/mod.rs:222`). That one ever hangs is inference.
3. **Five variants of write, then rename (M).** `files.rs` argues for unique temporary names, and `write_toml` in the same file uses a fixed one.
4. **The owed wallpaper in `Engine` is nine loose fields (M).** One struct inside an `Option` would rule out invalid combinations.
5. **Per-OS files follow several conventions (M).** Settle on one submodule per OS when `display` is touched.
6. **The build cache of `cargo xtask dist` (M).** Releases come from `release.yml`. `dist` stays, for a release build without GitHub and for the check on a clean desktop VM. Its build cache goes: `store/cache.rs`, `plan_cache`, `pull_cache`, the cache parts of `build_job`, `--no-cache` and `vm purge --cache`. Every `dist` run is then a cold build. The usage lines in CLAUDE.md and `docs/vm-setup.md`, which a test reads, and `docs/building.md` change with it.

## 9. Decisions

Made by the maintainer on 2026-12-28.

| Question | Decision |
|---|---|
| Where tests go | New tests in the crate's `tests/` folder. Inline only for what has to reach private items, and in a sibling file past about 200 lines. In CLAUDE.md |
| A home for plain logic tests | A `logic` target in `sunlit-core` and `sunlit-app`, and `cargo unit` runs it. The xtask is a binary without a library, so its tests stay in `src/`, and CLAUDE.md gets that exception |
| When to move the inline tests | Now. `feature/sea-ice-look` is merged, and its worktree is kept only for reference |
| `sunlit-platform` | Yes, with the shared utilities inside it and no separate base crate |
| Flattening `SceneParams` into `AppConfig` | No, it stays as it is |
| `cargo xtask dist` | Keep it, remove its build cache |
| `-p` in the `app` and `xtask` aliases | Drop it |
| An unreadable config file | Keep a copy as `config.toml.bad` before anything overwrites it |
| The texture asset test in the engine target | Out of the default run, to be run after a texture rebake |

## 10. Recommended plan

Each step can be merged on its own. Efforts: S is one file, M several, L cross-cutting.

| Step | Content | Effort | Risk |
|---|---|---|---|
| 1 | The bugs of section 4, each with a regression test. For bug 1, keep a copy as `config.toml.bad` before anything overwrites the file | S each, bug 3 M | low |
| 2 | Aliases and documented commands without `-p`; `opt-level` for build-only crates; no test harness for `sunlit-ui`; one `resvg` | S | low |
| 3 | Move inline test modules over 200 lines to sibling files, one commit per crate, moves only. Can start now | M | low |
| 4 | `slint_ui` and `render_pipeline` as directory targets, helpers merged, production setup exported. A `logic` target in `sunlit-core` and `sunlit-app`, added to `cargo unit` | M | low |
| 5 | Engine target: `finish_tick` for sleeps, the cloud retry on the injected clock, the texture asset test out of the default run | M | medium |
| 6 | Break the cycles of section 7 | M | low |
| 7 | Split the files of section 5.3, `engine/mod.rs` and `tile_loader.rs` first | M each | low to medium |
| 8 | Extract `sunlit-platform` | L | medium |
| 9 | Remove the build cache of `dist` | M | low |

Steps 1 and 2 bring the most for the least effort. Step 3 touches many files, so it is best done in one go rather than beside other work. Step 9 depends on nothing else and can be done at any time.

## 11. Not verified

- No bug was reproduced by running the app. macOS and Linux code was only read.
- All compile figures are from one Windows desktop. Linux, macOS and CI were not measured, and each cold figure is a single run.
- The effect of the `opt-level` change on test run time was not measured. The changed crates run only during builds, so none is expected.
- Savings in test run time are estimates from counting waits and engine starts.
- The parts each reviewer skimmed are listed in their notes.

## Appendix: notes and the build-only crates

| Area | Notes |
|---|---|
| Renderer, shaders, GPU tests | [renderer.md](2026-12-28-code-quality/renderer.md) |
| Engine, memory, engine tests | [engine.md](2026-12-28-code-quality/engine.md) |
| Textures, clouds, update check | [assets.md](2026-12-28-code-quality/assets.md) |
| Scene, params, config, user state | [scene-config.md](2026-12-28-code-quality/scene-config.md) |
| Display, desktop, wallpaper, cover | [platform.md](2026-12-28-code-quality/platform.md) |
| App and Slint sources | [app.md](2026-12-28-code-quality/app.md) |
| App tests | [tests-app.md](2026-12-28-code-quality/tests-app.md) |
| xtask | [xtask.md](2026-12-28-code-quality/xtask.md) |

The 78 crates that only proc macros and build scripts use on Windows, from comparing `cargo tree` with and without them:

annotate-snippets, autocfg, bindgen, by_address, bytemuck_derive, cc, cexpr, cfg_aliases, clang-sys, clap_derive, const-field-offset-macro, convert_case, countme, derive_more-impl, displaydoc, doctest-file, document-features, embed-resource, errno, find-msvc-tools, gl_generator, glob, heck, home, i-slint-compiler, i-slint-core-macros, khronos_api, lazycell, litrs, minimal-lexical, natord, nom, num_enum, num_enum_derive, peeking_take_while, pin-project-internal, pin-utils, prettyplease, proc-macro-crate, proc-macro2, quote, regex, rowan, rspolib, rustc_version, rustix, rustversion, serde_derive, serial_test_derive, shlex, slint-build, slint-macros, snafu, snafu-derive, spin_on, strum_macros, syn, synstructure, text-size, thiserror-impl, time-macros, toml_edit, tracing-attributes, typed-index-collections, unicode-xid, version_check, vswhom, vswhom-sys, vtable-macro, which, windows-implement, windows-interface, xml-rs, yoke-derive, zerocopy-derive, zerofrom-derive, zeroize_derive, zerovec-derive.

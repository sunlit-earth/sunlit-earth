# Plan: Code quality and technical debt (2026-12-28)

## Summary

This plan implements the nine steps of [reviews/2026-12-28-code-quality-review.md](../reviews/2026-12-28-code-quality-review.md), section 10, with the decisions of its section 9. The review and its notes under `reviews/2026-12-28-code-quality/` carry the detail down to line ranges. This document says how the steps are cut into jobs, which run in which order, which run side by side, who may edit what, and how done is proven.

The steps become eleven jobs in five waves. Three lanes, core, app and xtask, touch disjoint files and run in parallel. The build settings come first, because every later build profits from them, and `sunlit-platform` comes last and alone, because it changes imports everywhere.

## Order

```
Wave 0   B   build settings, logic targets
             |
Wave 1   C1  core bugs           A1  app bug, slint_ui split     X1  xtask bugs, dist cache, tests out
             |                       |                               |
Wave 2   C2  core tests out      A2  app and .slint splits       G   GPU and engine test targets
             |                       |                               |
Wave 3   C3  engine, renderer    C4  scene, config, display      X2  xtask splits
             |
Wave 4   P   sunlit-platform
```

A wave starts when every job of the wave before it is validated and merged. Lanes that share no files could overlap further, but at most three implementers run at a time and a wave boundary is where the merged tree gets its full gate run.

| Job | Review steps | Needs | Branch |
|---|---|---|---|
| B | 2, and the `logic` targets of 4 | | `refactor/quality-b` |
| C1 | 1 (bugs 1, 3, 4 and the two smaller defects) | B | `refactor/quality-c1` |
| A1 | 1 (bug 2), 4 (`slint_ui`) | B | `refactor/quality-a1` |
| X1 | 1 (bugs 5, 6), 9, 3 for the xtask | B | `refactor/quality-x1` |
| C2 | 3 for `sunlit-core` | C1 | `refactor/quality-c2` |
| A2 | 3, 6 and 7 for the app and `sunlit-ui` | A1 | `refactor/quality-a2` |
| G | 4 (`render_pipeline`), 5 | C1 | `refactor/quality-g` |
| C3 | 6 and 7 for `engine`, `renderer`, `assets`, `memory`, shaders | C2, G | `refactor/quality-c3` |
| C4 | 6 and 7 for `scene`, `config`, `display`, `desktop`, `wallpaper` | C2, G | `refactor/quality-c4` |
| X2 | 6 and 7 for the xtask | X1 | `refactor/quality-x2` |
| P | 8 | C3, C4, A2 | `refactor/quality-p` |

Why these cuts:

- Bugs come before moves, so that each fix is a small diff against the code the review describes.
- Bug 2 is in A1 and not with the other bugs, because its regression test belongs in `slint_ui.rs`, the file A1 divides.
- Tests move out (C2, X1) before files are split (C3, C4, X2), so that less code moves in the splits.
- X1 removes the `dist` cache before it moves tests, so that nothing is moved that is about to be deleted.
- C2 and G run side by side: C2 moves inline tests under `src/`, G works in `tests/` and in files C2 does not touch.

## Jobs

Find items by name. The line numbers in the notes hold for `cf0518a` and drift with every edit.

### B: build settings and logic targets

Owns `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, every crate manifest, `.github/workflows/`, `crates/*/tests/logic/`, `CLAUDE.md`, `docs/testing.md`, `docs/building.md`.

1. Aliases `app = "run --bin sunlit-earth"` and `xtask = "run --bin xtask"`. Check that `cargo app -- render ...` and `cargo xtask vm status` work, and that neither compiles a dependency after `cargo build`.
2. The three workflows that call `cargo xtask` (`release.yml`, `macos-build.yml`, `package-managers.yml`) call `cargo run -p xtask --` instead, so that a runner does not resolve features for the whole workspace. Other uses of `-p` in the workflows stay.
3. `opt-level = 0` for build-only crates, `i-slint-compiler` at 1. Start from the review's appendix and look for a shorter list of the expensive names that keeps most of the gain. The list must produce no cargo warning on Windows or in WSL.
4. `test = false` and `doctest = false` for the `sunlit-ui` library.
5. `resvg = "0.49"`. If the icon bake test then fails, keep 0.50 and record a departure.
6. `tests/logic/main.rs` in `sunlit-core` and `sunlit-app`, each with at least one module of real tests taken from inline tests that use only public items. `cargo unit` becomes `test --workspace --lib --bins --test logic`.
7. Documentation: `cargo test --test <target>` instead of `-p <crate> --test <target>`, the `logic` targets, and the exception for the xtask, whose tests stay in `src/` because it has no library.

Accepted when a cold `cargo test --workspace --no-run` on the development desktop is clearly below 271 s (the review measured 205 s with the full list), and a core edit rebuilds in the 10 s of the review or less.

### C1: core bugs

Owns `crates/sunlit-core/src/{config,wallpaper,wgpu_init.rs}`, `assets/cloud_fetcher.rs`, `engine/tile_loader.rs`.

1. Bug 1. A config that does not load is copied to `config.toml.bad` before anything overwrites it. When the copy cannot be made, for example because the file is locked, the save is skipped. A missing file is not a failure and still gives defaults.
2. Bug 3. The sweep runs only after the setter succeeded, and never removes a generation some monitor was last painted from. This has to hold after a restart of the app too, where nothing in memory says which generation that was. The number of kept generations stays bounded. Tests: three publishes in one screen mode with two monitors, the same across a restart, and two failed setters in a row.
3. Bug 4. No ETag is sent when the cached image is missing or does not decode.
4. A blank `WGPU_ADAPTER_NAME` counts as unset, and `TileLoader::purge` resets `in_view` and `beyond`.
5. The cloud unit tests do not read `SUNLIT_EARTH_CLOUD_URL` from the shell. Added to the review's step 1, because agents run the tests side by side in shells they did not set up.

Accepted when each fix has a test that fails without it.

### A1: app bug and the slint_ui target

Owns `crates/sunlit-app/src/{ui_callbacks,app,tray}.rs` for bug 2 only, and `crates/sunlit-app/tests/slint_ui*`.

1. Bug 2. Revert to Saved and Load Defaults send `SetAutoRefresh` and update the tray's checkmark. Load Defaults must not save the config by doing so. Test first, in the old file.
2. `tests/slint_ui/main.rs` with the support and case modules from the notes. The first commit moves code and changes nothing else.
3. Then merge the overlapping element lookups, and let the two cases that install copies of product callbacks (`slint_ui.rs:1124`, `:2158` at `cf0518a`) use the real ones.

Accepted when the target reports the same tests as before by name, apart from module prefixes and the new cases, and no module exceeds 1000 lines.

### X1: xtask bugs, dist cache, tests out

Owns `crates/xtask/`, and the `dist` and `purge` usage lines in `CLAUDE.md`, `docs/vm-setup.md`, `docs/building.md` and `docs/vm-internals.md`.

1. Bugs 5 and 6.
2. Test directories carry the process id, through one helper. Added to the review's steps, because the fixed names collide when two worktrees run the tests at once.
3. Remove the build cache of `dist`: `store/cache.rs`, `plan_cache`, `pull_cache`, the cache parts of `build_job`, `--no-cache` and `vm purge --cache`. `vm purge` still removes a cache an older version left. The usage lines and the tests that read them change in the same commit.
4. Move the inline test modules over 200 lines to sibling files. Moves only, in commits of their own.

Accepted when a `cargo xtask dist --target linux` run by the orchestrator succeeds.

### C2: core tests out

Owns `crates/sunlit-core/src/`, except `engine/mod.rs`, `engine/cloud_worker.rs`, `engine/clock.rs` and `renderer/gpu_setup.rs`, which G may edit.

The 26 modules over 200 lines, 12,700 lines in all, move to sibling files. `user_state.rs` needs its scan to exempt the new path as well. Tests that turn out to need no private item may stay with the others; sorting them into `logic` is not part of this job.

Accepted when the list of test names is unchanged and `git diff --color-moved` shows moved code only.

### G: GPU and engine test targets

Owns `crates/sunlit-core/tests/`, except `tests/logic/`, and in `src/`: `engine/mod.rs`, `engine/cloud_worker.rs`, `engine/clock.rs`, `renderer/gpu_setup.rs`, and visibility changes in `renderer/mod.rs`.

1. `render_pipeline` as a directory target. First commit moves only.
2. The production bind group layout, bind group, pipelines, blend states and shader source are used instead of the copies. The GPU readback of the uniform offsets is replaced by reading them from naga. `day_side_brighter_than_night_side` compares both sides.
3. Merge `shading` and `bc7` into the same target, with one lock held for a whole case.
4. Fixed sleeps in the engine target become checks after `finish_tick`, as in the engine notes, T1. Waits on other threads stay.
5. The cloud retry follows the injected clock, and dropping the worker ends its wait.
6. `the_real_day_packs_store_the_sea_ice_and_flag_the_open_water` is `#[ignore]`d with a reason, and its command is documented with the texture bake.

Accepted when the engine target passes five times in a row with eight seats and once with one seat, and both times are recorded against the same tree without the change.

### A2: app and .slint splits

Owns `crates/sunlit-app/src/`, `crates/sunlit-ui/`, and element ids in `crates/sunlit-app/tests/slint_ui/`.

1. Nine inline test modules over 200 lines to sibling files.
2. `ipc::signal`, the percent helpers, `save_geometry` and `event_forwarder` to leaf modules, which breaks the cycles listed in the app notes.
3. Split `time_bar.rs`, `ui_callbacks.rs` and `export.rs`.
4. Split `main.slint` into `settings.slint` and one component per Advanced group. The preview and the menu bar stay.

`resolve_textures` stays in `startup.rs`, because an xtask test reads it there. Accepted when the settings panel looks and behaves as before, checked by the maintainer at the end of the wave.

### C3: engine and renderer

Owns `crates/sunlit-core/src/{engine,renderer,assets,memory,update}`, `src/memory_report.rs`, `src/lib.rs`, `shaders/`, and one line in `config/mod.rs`.

1. Cycles: `MAX_TILED_LEVELS` to `assets::tiles`, the memory budget out of `memory`, `engine/clock.rs` to the crate root, `resolve_sample_count` out of the renderer, `NotifyFn` to a neutral module.
2. Splits: `engine/mod.rs`, `engine/tile_loader.rs`, `renderer/tiles.rs`, `sphere.wgsl`.

Accepted when the golden suite passes with no reference changed.

### C4: scene, config and display

Owns `crates/sunlit-core/src/{scene,config,display,desktop,wallpaper,cover}`, `params.rs`, and `engine/wallpaper_sink.rs` with its `mod` and `use` lines in `engine/`.

1. Cycles: `wallpaper_sink.rs` into `wallpaper`, re-exported from `engine`, with its memory log line moved to the call site; `SKY_FOV_MIN` and `SKY_FOV_MAX` to `scene::sky_lens`; the Windows monitor enumeration to `display/windows.rs`, used by `cover` as well; the directory passed into `desktop::probe`.
2. `display/layout.rs` into geometry, which stays, and framing, which moves to `scene/framing.rs`.
3. `scene/eclipse.rs` into light, ground and search.
4. One file per OS in `display` and `display/watch`, since P moves these files next.

Accepted when none of `wallpaper`, `desktop`, `display` and `cover` uses anything in core except `user_state`, `env_override`, `files`, `image_file`, `test_support` and each other. This is the precondition of P.

### X2: xtask splits

Owns `crates/xtask/`. The `session/` module out of `commands/vm.rs`, a `release/` module for what `dist` and `bundle` share, and the splits of `dist.rs`, `bundle.rs`, `provider/hyperv.rs` and `guest/artifacts.rs` from the notes. Accepted when `guest` and `provider` import nothing from `commands`, and an e2e run through the new code passes.

### P: sunlit-platform

Runs alone and may edit everything.

1. `crates/sunlit-platform` with `wallpaper`, `desktop`, `display`, `cover`, `user_state`, `env_override`, `files` and `image_file`, moved with `git mv`. Their OS dependencies leave `sunlit-core`.
2. `sunlit-core` re-exports the modules, so that paths in the app and the tests keep working. New visibility is limited to what core and the app use.
3. The user state scan covers the new crate, and finds its crates by listing `crates/` rather than from a fixed list. The xtask stays out of it by name.
4. The log filter in `tests/e2e.rs` and any `RUST_LOG` example follow the new target names.
5. `docs/architecture.md`, `docs/platforms.md`, `docs/testing.md`, `CLAUDE.md` and a README for the crate. The license bake stays unchanged.

Accepted when `cargo test -p sunlit-platform` compiles neither `wgpu` nor `naga`, and an edit in `sunlit-core` rebuilds no slower than after wave 3.

## How a wave runs

- **Branches.** `refactor/quality` is cut from `main` and collects everything. Each job branch is cut from it at the start of its wave and merged back after validation. `main` is not touched until the maintainer has approved the result.
- **Worktrees.** `.worktrees/quality` for merges and final gates, and `.worktrees/quality-1` to `-3`, one per implementer, reused from wave to wave so that the cold build is paid once each. The main checkout and the existing worktrees are left alone.
- **Agents.** One `implementer` and, once it declares done, one fresh `validator` per job, both on Opus. A major finding goes back to the implementer and gets another round. Minor findings are fixed or declined with a reason in this document.
- **Shared documents.** Outside B and P, implementers do not edit `CLAUDE.md` or `docs/`, apart from the lines X1 owns. They hand over the text, and the orchestrator applies it after the merge, with an entry in `docs/roadmap.md`. `README.md` and `CHANGELOG.md` are not edited.
- **Departures** from this plan are numbered and recorded below.

## Gates

Every job, in its worktree:

- `cargo fmt --check`, `cargo clippy --all-targets` without warnings, `cargo test --workspace`.
- No file under `tests/golden/` changed.
- Commits that move code contain nothing else.
- Jobs that touch Linux code (C1, C2, C4, P) also run clippy and the unit tests in WSL, with `CARGO_TARGET_DIR=$HOME/sunlit-target-<worktree>`, because a Windows build does not compile that code.

After each merge, in `.worktrees/quality`: the same, run by the orchestrator. In addition:

| After | Check | Needs approval |
|---|---|---|
| Wave 1 | e2e suite in the Linux and the Windows guest, for the wallpaper sweep; `cargo xtask dist --target linux` | no |
| Wave 2 | the maintainer looks at the settings panel | the maintainer's time |
| Wave 3 | e2e in the Linux guest; `macos-build.yml` in `check` mode, the only compiler for the macOS code C4 moves | yes, it needs a push |
| Wave 4 | e2e in both guests; `ci.yml` on all three systems | yes, it needs a push |

## Rules for agents

- Only one full `cargo test`, or run of the engine target, at a time on this machine, taken by creating a lock directory in the run directory. Each run starts up to eight GPU engines, so two at once would make timing-sensitive cases unreliable. `cargo unit` and single small targets need no lock.
- Never: launch the app's window on the desktop, set the real wallpaper, `cargo e2e`, boot a VM, `vm setup`, `vm build-image`, regenerate golden images, push, rewrite history, or touch another worktree. VMs are the orchestrator's, and it shuts them down after use.
- Commits have no `Co-Authored-By` or other trailer and use the configured git identity.
- The rules of `CLAUDE.md` apply. In particular, comments carry no history, plan names or bug stories.
- 147 GB are free on the disk. The orchestrator checks before each wave, runs `cargo sweep` over the worktrees and the WSL directories, and stops under 40 GB.
- The usage window is read at every check-in. No new agent above 80 percent, controlled pause at 90.

## Not included

These findings of the review are not among its nine steps and stay open for the roadmap: a timeout for setter programs and `xrandr`, one helper for writing and renaming files, the owed wallpaper as one struct, sharing more engines and fixture packs between test cases, `rust-lld`, and turning on `msl-out` for `naga` in normal builds.

## Risks

- **A move changes behavior unnoticed.** Moves are commits of their own, test names are compared before and after, and the golden and e2e suites run on the result.
- **Linux and macOS code breaks.** Windows builds do not see it. WSL is a gate for every job that touches it. macOS is only checked after wave 3, so C4 and P are the riskiest jobs.
- **The sweep fix keeps files forever or deletes too early.** The bound and the restart case are explicit requirements of C1.
- **Two jobs meet in one file.** Ownership above is exclusive. A job that needs a file it does not own asks the orchestrator.

Rollback is per job: each is one merge commit on `refactor/quality`.

## Departures

1. **Pushes and CI runs need no separate approval.** At kickoff the maintainer allowed pushing `refactor/quality` and running CI jobs on it whenever a gate needs one, and asked for a draft pull request from the start. The approvals in the gate table for waves 3 and 4 are thereby given. Job branches are not pushed.
2. **`cargo unit` excludes `sunlit-ui` by name** (B). `--lib` builds a library's test harness even where the manifest says `test = false`, which cost 32.6 s of compiling for no test.
3. **`macos-build.yml` runs `cargo unit --locked` in its unit test step** (B), so that it covers the `logic` targets.
4. **The auto-refresh callbacks moved to `ui_callbacks.rs`** (A1). `app` is private, so a test could not reach them, and `apply_whole_config` needs the same state. `tray::follow_auto_refresh`, a setter with one caller left, is folded into `tray::wire`.
5. **Load Defaults and Revert to Saved do not refresh the wallpaper at once when they turn the auto-refresh on** (A1). The plan left this open. They put settings back, and the schedule counts one interval from there. They also drop an interval change whose delayed save is pending, which would otherwise have written the defaults to disk.
6. **A2 starts before the rest of wave 1 is merged.** It depends on A1 alone and shares no file with C1 or X1. At most three implementers still run at a time. X2 starts early in the same way, after X1, and G before C1 is merged, since the two share no file. G works in a fourth worktree, `.worktrees/quality-4`.
10. **Worktrees are removed as soon as no job needs them.** The maintainer asked for this to save disk space. A worktree goes after the merge of the last job that uses it, together with its `~/sunlit-target-<worktree>` in WSL.
11. **Module names and placements that differ from the notes** (X2): `hyperv/screen.rs` and `release/render.rs` instead of `console.rs` and `verify.rs`, and `script_syntax` at the crate root, because it also checks the commands' scripts.
12. **`run_script` stays in three copies** (X2). Their error texts differ and no split brought two together. `move_file` is one function now and removes a partial copy for image builds as well.
13. **`bundle --verify` and `dist` read their renders through one function** (X2), so the wording for a missing or wrongly sized render changed slightly.
14. **A record per wallpaper generation on disk** (C1), `screens.toml`. File names do not say which screens show a generation, and memory is gone after a restart.
15. **Generations no setter confirmed are capped before the setter runs** (C1), never confirmed ones. With a sweep only after success, a setter that fails at every refresh would add images without a bound. More than four failures that may have painted a screen since it was last painted for certain can still cost it its file.
16. **A publish that fails before it is recorded removes its own directory** (C1). It would otherwise look like one of an older version.
17. **`macos-build.yml` runs after wave 1 already**, because C1 changes `wallpaper/macos.rs`.
18. **`push_params` is in `time_bar`, not in the window bridge** (A2). It refreshes the bar and the bar uses the bridge, so the place the notes propose would have made a new cycle.
19. **`replace_monitors` and `is_on_screen` moved without re-exports** (A2), since those would bring the cycles back. `user_part` stays in `activation`, where it is in no cycle.
20. **Rendering is a component of the settings panel too** (A2), with its lists and callbacks instead of a settings struct.
21. **The split commits of A2 are not pure moves.** They carry imports, visibility, paths, and two small functions, `auto_refresh::follow_window` and `eclipse::show_year`, that hold lines moved out of others.
22. **C4 starts before G is merged.** It needs C2 and shares no file with G except `mod` and `use` lines in `engine/`, which wait for G's merge.
23. **`desktop::probe` asks `user_state` for the data folder itself** (C4) rather than being handed the wallpaper directory. `user_state` goes to the same crate in P, so nothing is gained by passing it in. Asking no longer creates the directory.
24. **C4 changed calls in `engine/mod.rs`, `engine/publish.rs`, `tests/engine/harness.rs` and the app** from `layout::` to `framing::`, since `display` cannot re-export from `scene`.
25. **The memory line after a publish is logged for every sink** (C4), the ones in tests included, because it moved from the system's sink to the engine.
26. **The READMEs of the crates are kept current.** The maintainer clarified that the rule about permission is for the root `README.md`, and CLAUDE.md says so now.
27. **G edited `renderer/uniforms.rs`** for the comparison with naga, which belongs in that file's test module.
28. **The renderer makes its pipelines before the grid, the bind groups and the targets** (G). `PassSetup` is what `create_renderer` and the tests both build from. The golden suite sees no difference.
29. **G's engine target gains less than the review expected**: about 5 s of 73 with eight seats, and 12 and 22 s of about 262 with one, where the review estimated 32. Two new cases cost about 5 s of it.
30. **The three minor findings on G go to C3**, which owns the same files next.
31. **The order of the shader's items changed** (C3). The sky lens stood in four places and the shells in several, so files that keep the order would not be sections. The items themselves are identical, and WGSL does not depend on their order. `common.wgsl` replaces the notes' `uniforms.wgsl`, because it holds shared helpers as well.
32. **`OutputParams::framed` is gone** (C3). `OutputFraming::applied_to` moved to `params.rs` and is the only way to an `OutputParams`, inside the crate as well. That cut the last cycle, which C4's `scene/framing.rs` had brought in.
33. **`memory::record_metrics_sample` takes the resolution besides the budget** (C3), so that its warning keeps its fields.
34. **The e2e run after wave 3 is split.** The Linux and the Windows guest passed on 466b5d27, which has C4. C3 is covered by the runs in both guests after P.
35. **`notify` and `test_support` moved to `sunlit-platform` as well** (P). `display::watch` needs the first, and the tests of both crates the second, of which the texture fixtures stay in core.
36. **P's move commit carries the wiring** that makes it compile, so that every commit builds. There is no `logic` target in the new crate, since P wrote no test for one.
37. **`sunlit-platform` has a `logic` target after all.** On the maintainer's request the tests of `cover` and `display::layout` moved there, 37 of 195. One round trip case of `DisplayMode` needs `from_name` and stays in `layout.rs`.
38. **The modules whose tests need no private items moved to `tests/logic/` too.** On the maintainer's request, 114 tests: 50 of the core, 50 of the app, 14 of the platform crate. A module moved when nearly all of its tests compile outside the crate; the ones that need private items, files or sockets stayed behind. Modules of which only a part could go, such as `config` and `mouse_math`, are left whole.
7. **`vm purge <image> --image` also takes a build cache an older version left** (X1). Without `--cache` no narrowed purge would reach it. `vm status` still counts it.
8. **`BUILD_INFO_VERSION` is 4** (X1), because the record of a build lost its `cache` field.
9. **Some xtask test modules under 200 lines moved as well** (X1): short second modules of files whose first one moved, and `provider/mod.rs` with 199 lines.

## Validation record

| Job | Round | Major | Minor | Outcome |
|---|---|---|---|---|
| B | 1 | 0 | 2 | Both documentation, fixed at the merge. Cold build 271 s before, 209 and 208 s after; core edit 9.6 to 9.7 s |
| A1 | 1 | 0 | 2 | A stale comment and an import order, fixed at the merge. All five mutations of the fix are caught by the new cases |
| X1 | 1 | 0 | 2 | A comment naming a flag that does not exist, and `dist` timings taken with the cache; both fixed after the merge. The generated job scripts are byte-identical to the former `--no-cache` ones. `cargo xtask dist --target linux` on 4302a08: built and verified in 8m01s |
| A2 | 1 | 0 | 3 | A new case checks that every row of every settings group reaches the window's callback; stale names in comments and documents corrected. Positions and sizes of all elements equal in 16 window states |
| C1 | 1 | 1 | 1 | The sweep missed screens that XFCE paints while they are unplugged, and a clock set back. Both fixed |
| C1 | 2 | 0 | 4 | Two fixed (a simpler rule for generations without a record, the cap on failed ones) and read by the orchestrator. Two declined, see below |
| C2 | 1 | 0 | 0 | 27 modules moved, 837 test names on Windows and 835 in WSL unchanged, token streams equal |
| C4 | 1 | 0 | 2 | A stale comment and an unrecorded departure, both settled at the merge. The four platform modules also compiled as a crate of their own for all three systems |
| G | 1 | 0 | 3 | A five minute limit that delays ordinary failures, a rule of the cloud retry no case covers, three fields public without need. All go to C3. 17 mutations by the implementer and 7 of 8 by the validator caught |
| C3 | 1 | 0 | 1 | Three shader files without a header, added at the merge. The three findings on G are settled. 3249 Rust items and all shader items identical, no cycle left in the core |
| P | 1 | 0 | 1 | A sentence in `docs/testing.md`, fixed at the merge. 2323 test names on Windows unchanged, one copy of the crate per binary, user state still refused in every unclaimed process. A core edit rebuilds as before (20.0 and 20.2 s on a busy desktop), a platform edit in 23.0 s instead of 21.1 |
| X2 | 1 | 0 | 5 | A gap in the import guard and four comments, fixed at the merge. All 703 tests, 61 generated scripts and `e2e::job_script` unchanged |

Platform checks of `refactor/quality`:

| Commit | Check | Result |
|---|---|---|
| 4302a084 | `cargo xtask dist --target linux` | built and verified |
| 96ff62c0 | e2e, Linux guest, KDE X11 | 25 of 26. `test_render_and_exit` ran past its 60 s while other builds loaded the host |
| 025c080e | e2e, Windows guest | 26 of 27. One start took more than 60 s under the same load |
| 7d81736b | `macos-build.yml`, `check` mode, Intel | compiles with warnings as errors, unit tests green. Two attempts on Apple Silicon got no runner |
| 466b5d27 | e2e, Linux guest, on a quiet host | 26 of 26 in 503 s |
| 466b5d27 | e2e, Windows guest, on a quiet host | 27 of 27 in 604 s |
| 38ea0705 | `macos-build.yml`, `check` mode, Intel | green |
| a85e55e7 | `cargo clippy --all-targets`, `cargo test --workspace`, Windows desktop | no warnings, 2,294 passed, none failed |
| a85e55e7 | e2e, Linux guest, KDE X11 | 26 of 26 in 494 s |
| a85e55e7 | e2e, Windows guest | 27 of 27 in 542 s |
| a85e55e7 | `macos-build.yml`, `check` mode, Intel | green |
| a85e55e7 | `ci.yml`, Linux, Windows and macOS on Apple Silicon | green. The macOS job got a runner on the second attempt |
| a85e55e7 | `release.yml` without publishing | green for Windows, Linux on both architectures and macOS on Intel. The Apple Silicon build got no runner in two attempts, so it has not run |
| 694bf921 | clippy and `cargo test --workspace` on Windows, clippy and `cargo unit` in WSL, `macos-build.yml` in `check` mode on Intel | green, 2,294 tests on Windows with the names unchanged |

## Declined findings

- C1, round 2: KDE's `dbus-send` is called without `--print-reply`, so a script plasmashell never ran counts as success. Older than this work, and it needs a check in the guest. On the roadmap.
- C1, round 2: a switch from KDE to another desktop and back can lose KDE's file. No session in use is affected, and it was so before. On the roadmap.

## Open items

- Clippy on macOS reports 13 pedantic lints in `display/macos.rs` and `wallpaper/macos.rs`. They are older than this work, and no gate runs clippy there.

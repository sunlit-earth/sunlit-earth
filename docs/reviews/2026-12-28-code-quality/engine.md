# Engine, memory and their integration tests

Tree: cf0518a. Read in full: `engine/{mod,tile_loader,surface,publish,cloud_worker,handle}.rs`, `memory_report.rs` production code, `memory/{mod,macos,windows}.rs`, `thread_priority.rs`, `tests/soak.rs`, and in `tests/engine/` the modules `main`, `harness`, `turns`, `packs`, `clouds` (from line 325), `lifecycle`, `loading`, `months`, `memory` and `preview_framing`. The other files were read in part. Nothing was compiled or run. Counts of engines and sleeps come from reading the code; statements about time saved are inference unless a measurement is cited.

Paths are relative to `crates/sunlit-core` unless they start with `crates/` or `docs/`.

## Summary

The area is in good shape. The findings of 2026-09-04 that mattered here are fixed: `engine/mod.rs` was split, `wgpu_init::init` and `engine::start` return errors, publishes are coalesced, and the support check no longer runs on every tick of a deferred publish. The scheduling contract still holds on the engine thread. I found no bug a user would see. I found two latent defects and one place where a background producer runs on wall time.

Ranked by value:

1. **About 40 seconds of the engine target are fixed waits on wall time, and about 32 of them can go** (S to M). They wait to show that nothing happens, although `EngineHandle::finish_tick`, added by the faster-tests merge, answers most of those questions exactly. 26 of the 40 seconds are in `tests/engine/clouds.rs`. The waits are also the weaker check: a wrong frame or publish that comes late passes. See Tests, T1.
2. **`engine/tile_loader.rs` (1967 lines) should become three files plus a test file** (S). 855 lines are tests, and `DragWatch` has nothing to do with loading tiles. See Long files.
3. **`engine/mod.rs` (1754 lines, 1632 of them production) should lose about 850 lines to four sibling modules** (M). `Engine` has 45 fields, and the ones about an owed wallpaper form a state machine spread over two files. See Long files.
4. **Three small moves remove every dependency of the rest of the crate on `engine`** (S to M): `engine::clock`, the wallpaper job types in `engine::wallpaper_sink`, and the memory budget. After them the engine is a top layer that could be a crate of its own. See Dependencies.
5. **The cloud worker's retry sleeps on wall time rather than on the injected clock** (`src/engine/cloud_worker.rs:255-264`) (M). Three test cases therefore race a real 15 second backoff, and no mock clock test can simulate an outage. See Other findings, O1.
6. **`TileLoader::purge` clears the taken tiles and leaves `in_view` standing** (`src/engine/tile_loader.rs:1012-1025`) (S, two lines). Not reachable as a panic in the app today, but every report taken between the purge and the next draw is inconsistent. See Other findings, O2.
7. **The Earth fixture's packs are still built by most readiness cases** (M, measure first). See Tests, T3.

## Long files

| File | Total | Production | Tests | Verdict |
|---|---|---|---|---|
| `src/engine/tile_loader.rs` | 1967 | 1112 | 855 | Split |
| `src/engine/mod.rs` | 1754 | 1632 | 122 | Split |
| `src/engine/publish.rs` | 766 | 716 | 50 | Keep whole |
| `src/memory_report.rs` | 697 | 381 | 316 | Keep, move the tests |
| `src/memory/mod.rs` | 596 | 319 | 277 | Keep, move the tests and the budget |
| `src/engine/surface.rs` | 499 | 440 | 59 | Keep whole |
| `tests/engine/readiness.rs` | 1214 | | | Optional split |
| `tests/engine/clouds.rs` | 1176 | | | Split |

### `src/engine/tile_loader.rs`

| New file | Items | Current lines |
|---|---|---|
| `engine/drag.rs` | `DRAG_PAUSE`, `DragWatch`, `Watched` | 131-252 |
| `engine/drag/tests.rs` | the drag cases and their helpers `at`, `MS`, `draw` | 1793-1966 |
| `engine/tile_loader/worker.rs` | `Slot`, `Claim`, `Shared`, `Loaded`, `TileGate`, `LoaderConfig`, `work` | 300-427, 437-495, 1067-1087 |
| `engine/tile_loader/tests.rs` | the loader cases | 1113-1791 |
| `engine/tile_loader.rs` | `TileTarget`, `View`, `TileReport`, `OpenPack`, `Admit`, `TileLoader`, `finest_allowed`, `pack_order` | the rest, about 780 lines |

Visibility: `DragWatch` is already `pub(super)`, and only `surface.rs:31` and `mod.rs:52` import from here. The fields of `Slot`, `Claim`, `Shared` and `Loaded` become `pub(super)`, since the parent reads them. `TileGate` stays re-exported at `mod.rs:53`. The tests keep their access to private fields as a child module.

### `src/engine/mod.rs`

`publish.rs` already shows the pattern: an `impl Engine` block in a child module, which can read the parent's private fields. Methods called from elsewhere become `pub(super)`.

| New file | Items | Current lines |
|---|---|---|
| `engine/setup.rs` | `Engine::new`, `checked_mailbox`, `start_surface`, `open_gpu`, `resolve_and_warn` | 254-444, 1452-1476, 1508-1577 |
| `engine/preview.rs` | `PreviewState`, `retime_sky`, `preview_output`, `see_monitors`, `update_preview_screen`, `render_if_dirty`, `emit_preview`, `preview_screen_of`, `preview_target_size`, `sky_interval`, the sky constants, and the tests, which cover only the last two functions | 70-83, 239-251, 762-778, 1121-1158, 1331-1346, 1362-1391, 1497-1506, 1588-1754 |
| `engine/automatic.rs` | `set_auto_refresh`, `cover_admits`, `publish_automatic`, `park`, `refresh`, `publish_requested`, `restart_auto_refresh`, `note_paused` | 780-909, 1038-1052 |
| `engine/wanted.rs` | `sync_month`, `want_tiles`, `want_now`, `watched_camera`, `tile_output` | 1073-1099, 1233-1329, 1478-1495 |

What stays is the struct, `run`, `handle`, `tick`, `shut_down`, the excursion and hold commands, `draw` and the `note_` functions: about 900 lines. `preview_target_size` is public and used by `crates/sunlit-app/src/viewport.rs:16`, so it needs a `pub use`.

A step worth taking with this split, though not mechanical: the state of an owed wallpaper is nine separate fields (`wallpaper_owed`, `wallpaper_shots`, `tiles_awaited_since`, `clouds_awaited_since`, `reexport`, `exports`, `publish_asked`, `parked`, `published`, lines 145-201), and `report_wallpaper` resets five of them by hand (`publish.rs:310-315`). One `Owed` struct holding the shots and the two waits, inside an `Option`, would make that reset a single assignment and rule out combinations such as shots without a debt. Effort M. The readiness and hold cases cover this behavior well.

### `src/engine/publish.rs`

Keep it whole. It has one concern, the longest function is `publish` at 114 lines (118-231), and that is a sequence of guards whose order is the contract.

### Test files

`tests/engine/clouds.rs` holds two unrelated suites. Lines 1-323 are about how the clouds look and use the shared surface engine. Lines 325-1176 are about when the layer fetches and what a publish waits for, on engines of their own. Move the second half to `tests/engine/clouds_wait.rs`.

`tests/engine/readiness.rs` is one theme with one rig. If it is split, exports and shutdown (lines 845-1117) are the natural part to take out, with the rig (39-160) in a file both use.

## Inline tests

Worth moving, largest gain first:

| From | Lines | To |
|---|---|---|
| `src/engine/tile_loader.rs` | 1113-1967 | as above |
| `src/memory_report.rs` | 382-697 | `src/memory_report/tests.rs` |
| `src/memory/mod.rs` | 320-596 | `src/memory/tests.rs` |
| `src/engine/excursion.rs` | 224-404 | `src/engine/excursion/tests.rs` |
| `src/engine/wallpaper_sink.rs` | 318-494 | `src/engine/wallpaper_sink/tests.rs` |
| `src/engine/mod.rs` | 1633-1754 | with `preview.rs` |

Leave the rest inline: `clock`, `cover`, `loading`, `protocol`, `publish`, `schedule`, `surface`, `memory/linux` and `thread_priority` have between 20 and 70 lines of tests each.

Nothing stands in the way. No test reads a file of this area by path. `nothing_reaches_user_state_around_this_module` (`src/user_state.rs:659`) scans every `.rs` file under `src` and `tests`, and its allow list (`src/user_state.rs:447-473`) names no file here, so new files are scanned and pass as the old ones do.

## Dependencies

What `engine` uses: `assets` (tiles, cloud fetcher and source, mailbox, cube layout), `renderer`, `scene`, `params`, `display`, `config`, `cover`, `image_file`, `memory`, `memory_report`, `thread_priority`, `user_state`, `wallpaper`, `wgpu_init`. It is the top of the crate, as it should be.

What uses `engine` from inside the crate, which is what makes cycles:

| Cycle | Cause | Fix | Effort |
|---|---|---|---|
| `engine` and `wallpaper` | `wallpaper` takes `WallpaperJob`, `Frame` and `JobImages` from `engine::wallpaper_sink` (`src/wallpaper/mod.rs:301,305`, `linux.rs:16`, `linux/root_pixmap.rs:8`, `macos.rs:30`, `windows.rs:279`), and `SystemWallpaper` calls back into `wallpaper` (`src/engine/wallpaper_sink.rs:212,253`) | Move the whole file to `wallpaper/sink.rs`. It needs only `display`, `memory`, `user_state` and `wallpaper` | S |
| `update` on `engine` | `update` uses `engine::clock::Clock` and `MockClock` (`src/update/checker.rs:19,260`, `src/update/mod.rs:29,122`) | Move `engine/clock.rs` to `src/clock.rs`. It has no dependency on the engine | S |
| `memory` with `renderer` and `assets` | The budget reads `assets::tiles::GEOMETRY`, `renderer::residency::finest_level` and `renderer::tiles::CPU_TILE_LAYER_BUDGET` (`src/memory/mod.rs:91-100`), while `renderer` and `assets` call `memory::log_memory_usage` (for example `src/renderer/mod.rs:875`, `src/assets/cloud_fetcher.rs:503`) | Move the budget (`src/memory/mod.rs:43-166` and its tests) beside the engine, and pass the figure to `record_metrics_sample`. `memory` then depends on `user_state` alone | S |

`memory_report` is fine: `renderer` uses it, and it uses `assets` and `memory`. `thread_priority` is a leaf with two users, `assets::tiles::transcoder` and the tile loader.

`NotifyFn` is a plain callback type that lives in `assets::cloud_fetcher` (`src/assets/cloud_fetcher.rs:32`), so the tile loader and the renderer import from the cloud code to name it. `display/watch.rs:25` declares the same type again. One definition in a neutral module would do.

For the crate split: with the three moves above, `engine` can become a crate that depends on the rest. The cost is visibility. The renderer's interface to it is `pub(crate)` throughout: the struct itself (`src/renderer/mod.rs:91`), its configuration (62), and about 30 methods. They would have to be `pub`. Whether it is worth it depends on where the compile time goes, which another part of this review measures.

## Other findings

**O1. The cloud worker's backoff runs on the wall clock.** `rest_while_enabled` (`src/engine/cloud_worker.rs:255-264`) sleeps in slices against `Instant::now()`, though the engine is given a `Clock`. Two consequences, both verified by reading. An outage cannot be tested on the mock clock, so `tests/engine/clouds.rs:504`, `:546` and `:850` measure against the real 15 seconds instead. And the worker is never joined or told to stop: when the engine goes away during a backoff, nothing ends the sleep, so the thread lives on until the delay runs out, which `MAX_RETRY_DELAY` allows to be five minutes (`src/assets/cloud_fetcher.rs:49`). In the app the process exits anyway. The second is a small fix, a `Drop` for `CloudWorker` that stores `false` in `enabled`, which the loop already obeys. For the first, let the engine own the retry: the worker reports a failure and the engine's tick asks again when the injected clock says so, as it already does for an abandoned poll (`src/engine/mod.rs:941-958`). Effort S and M.

**O2. `purge` leaves `in_view` and `beyond` from the old set.** `TileLoader::purge` (`src/engine/tile_loader.rs:1012-1025`) clears `taken` but not `in_view`. `missing_by_surface` slices `self.taken[..self.in_view]` (line 730), which panics if it runs before the next `apply`. I traced the callers: `set_texture_resolution` marks the frame dirty (`src/engine/mod.rs:746`), so the tick draws and recomputes the set before `note_status` reads it. The app cannot reach the panic today, but only because of that order. A `ReportTiles` handled in the same batch as the switch does return `in_view` larger than `wanted`. The test helpers slice `report.wanted[..report.in_view]` in ten or more places (for example `tests/engine/readiness.rs:116`); none of them does so right after a switch, so no case fails for it now. Reset both fields in `purge`.

**O3. A stale justification at the command channel.** `src/engine/handle.rs:343-344` says the producers are human-rate and lists four. The transcoder and the tile loader workers now send `Poke` through the same channel (`src/engine/mod.rs:306-308`). The bound still holds, because the loader wakes the engine at most once per drain (`src/engine/tile_loader.rs:1083`), but `docs/architecture.md:413` asks for this comment to be kept true. Effort S.

**O4. Five copies of one round trip.** `export_pixels`, `report_memory`, `tile_report`, `finish_tick` and `render_to_file` (`src/engine/handle.rs:211-295`) each create a reply channel, send, receive and map two errors. A private helper that takes a closure from `Sender<T>` to `EngineCommand` replaces them. Effort S.

**O5. The wanted set of a waiting output is recomputed on every tick.** `shots_pending` and `export_pending` call `TileLoader::missing_for`, which runs the residency computation for that output each time (`src/engine/tile_loader.rs:756-765`), about every 50 ms while a wallpaper waits, up to `TILE_WAIT` of 5 seconds. `want` avoids the same work by comparing its inputs. Whether it matters is not measured. Noted for whoever profiles a publish.

**Long functions.** Three are over 100 lines: `Engine::new` (`src/engine/mod.rs:258-444`), a linear setup with a justified `expect`; `tick` (912-1036), an ordered list whose comments explain the order; and `publish` (above). `handle` is 103 lines of match arms. None needs a rewrite. `spawn_cloud_worker` has 9 parameters and 128 lines, and would read better with a config struct and the loop as a function of its own.

**Panics in production.** All are startup failures or broken invariants: thread spawns (`cloud_worker.rs:232`, `tile_loader.rs:598`) and the tile loader's lock (`tile_loader.rs:365,382`). `engine::start` turns a failed engine thread into an error, but a failed worker spawn is still a panic inside `Engine::new` after `ready` was sent, so the caller would hold a handle to a dead engine. Rare enough to leave.

## Tests

### What the merge did and what remains

d823958 let cases run side by side: up to eight seats on Windows and Linux, one on macOS (`tests/engine/turns.rs:35-48`). It also builds the Earth packs once (`tests/engine/packs.rs:18`), adds `finish_tick`, and keeps the clouds' seam out of the picture. `docs/testing.md` records 236 s with one seat and 46 s with eight. The work itself did not shrink, so the serial figure is what a small runner feels. The seat count is half the hardware threads, so a runner with four threads gets two seats, for which the same table has 125 s.

### Engines started

The target has 181 test functions, one of them ignored. By my count a run starts about 100 engines: eight shared ones (`Group` in `turns.rs:9-18`, one of which needs the real assets) and about 94 that cases start for themselves.

| Module | Cases | Own engines |
|---|---|---|
| `readiness` | 22 | 22 |
| `clouds` | 20 | 17 |
| `months` | 11 | 11 |
| `cube` | 9 | 10 |
| `textures` | 11 | 5 |
| `tiles` | 5 | 5 |
| `preview_framing` | 3 | 5 |
| `cover` | 19 | 3 |
| all others | 81 | 16 |

`tests/engine/main.rs:8` puts a start at about 1.3 s. That is about 120 s of the serial 236 s, if the figure still holds. Most of these engines have a reason: the cloud layer's first answer happens once per engine, and the transcoder's first run happens once per cache. Two groups are candidates for sharing. Three of the five in `preview_framing` differ only in preview size and monitor list, and both can be changed on a running engine through `SetPreviewSize` and the sink. The `readiness` cases that differ only in scene, clock position and gate could share one engine in the way the `Covering` group does, but each leaves tiles resident that the next one's premise needs absent, so a reset would have to purge. I would not start there.

### T1. Fixed waits on wall time

These always run to the end when the test passes, because they show that something does not happen.

| Where | Waits | Seconds |
|---|---|---|
| `clouds.rs`, `publish_within(.., QUIET)` | 13 of 1 s | 13 |
| `clouds.rs:599`, the mask held, two cases | 2 of 3 s | 6 |
| `clouds.rs:818`, the first map held | 1 of 3 s | 3 |
| `clouds.rs`, watching for a fetch | 4 of 1 s | 4 |
| `cover.rs`, `NOTHING_HAPPENS_IN` | 9 of 0.4 s | 3.6 |
| `display_change.rs` | 6 of 0.4 s | 2.4 |
| `cube.rs:363` | 1 of 2 s | 2 |
| `textures.rs`, `lifecycle.rs`, `sun_fixed.rs`, `display_plan.rs`, `drained_frame` | 8 of 0.3 or 0.5 s | 3.2 |
| `months.rs:337` | 40 of 25 ms | 1 |
| `readiness.rs`, `hold.rs`, `clouds_variant.rs` | 6 of 0.2 or 0.4 s | 1.6 |
| Total | | about 40 |

One case, `a_cube_that_is_not_resident_starts_the_cloud_wait_over` (`clouds.rs:997`), waits five times and so takes over 5 seconds whatever the machine does.

Publishes, preview frames and monitor queries all happen inside `tick`, on the engine thread, and their events are in the queue before `finish_tick` answers. So "no publish followed" needs no waiting: run two or three `finish_a_tick` calls and look at what is queued. `clouds.rs` already calls `finish_a_tick` right before most of its waits. A helper such as `Harness::events_after_ticks(n)` would replace `publish_within(.., QUIET)`, `drained_frame`, and the sleeps in `cover.rs`, `display_change.rs` and `hold.rs:203`. That is about 32 of the 40 seconds, counting the mask cases, which need the change described next.

It also makes the checks stricter. `drained_frame` sleeps and then looks (`harness.rs:323-331`), so on a loaded machine a wrong frame that takes longer than the sleep goes unseen. The two mask cases (`clouds.rs:576-613`) have the same hole: they start watching while the day and night packs may still be landing, so on a slow machine the publish could be held by those rather than by the mask. They should wait until the memory report shows the day and the night floor and no mask, and then look over a few ticks.

What has to stay on wall time is work of other threads that must not happen: the four fetch watches, `cube.rs:363` and `clouds_variant.rs:355`.

How much this saves in a full run is inference. A sleeping case keeps its seat, so with two seats it could be up to half of the 32 s, and with one seat, as on macOS, all of it.

### T2. Bounds that a loaded machine can break

- `clouds.rs:546-568` allows 15 s counted from before the engine starts. Engine starts wait for each other on one mutex (`harness.rs:33-41`), so with eight seats part of that time goes to other cases. Count from after `Harness::start`, or fix O1.
- `clouds.rs:504-537` and `:850-896` must finish within the same real 15 s. The first contains a 1 s wait, a decode and an upload.
- `readiness.rs:868` allows an export 10 s, where every other wait in the target allows 60 s.
- The cloud cases without a mock clock (`clouds.rs:809,1064,1128,1155`) run `CLOUD_WAIT` on the real clock. `UNHELD` at 30 s leaves room, so this is a remark and not a problem.

I saw none of these fail. `docs/testing.md` records the failures that led to `finish_tick`, and those causes are fixed.

### T3. Fixture packs built again and again

`packs.rs` builds the year of Earth packs once per target directory. Of the 22 readiness cases, six start from it. Fifteen pass an empty `prepare` and let the transcoder decode and compress the mask, the month and the night again. Most cases in `tiles.rs` do too. Even the cases that use the shared packs lay out 84 face files and copy 14 packs each, and `ensure_year` then hashes every source once more (`src/assets/tiles/build.rs:271-276`).

An engine only reads a pack that is current, so these cases could point `cube_textures` and `cache_dir` at the shared directories directly and copy nothing. Exceptions: the cases that damage packs, those whose premise is a pack not built yet (`readiness.rs:416`), and those that watch the cache directory. Effort M. The saving is not measured: time one readiness case with and without `build_every_pack` before doing this.

### T4. A test of the assets rather than of the engine

`the_real_day_packs_store_the_sea_ice_and_flag_the_open_water` (`textures.rs:571`) starts no engine. It decodes and cuts 72 real faces on 12 threads while holding one seat, and takes about 10 s with warm packs according to `docs/testing.md`. It can only change its answer when the faces or the cutter change, and it skips where the LFS objects are missing. Mark it `#[ignore]` and run it after a rebake, or move it to the texture pipeline. `the_real_packs_carry_the_default_ocean_colors` (`textures.rs:639`) is cheap once the packs exist and guards a default that changes in the code, so it should stay.

### T5. Soak

In good shape. One engine, 48 steps, about 3 s, exact checks. Its waits poll real progress and none is fixed. Small leftovers: `GPU_SERIAL` (`tests/soak.rs:43`) guards the only test in the file and does nothing, and the comments name wgpu 28 (lines 271 and 305) while the workspace is on 30, though `docs/testing.md` says the counters behave the same there.

### T6. Duplicated helpers

- The Earth geometry is written out in `tests/engine/tiles.rs:23`, `tests/engine/cube.rs:385`, `tests/golden.rs:68`, `tests/soak.rs:78` and `tests/render_pipeline.rs:5437`, with the same six values each time. Put one constant beside `write_earth_fixture`.
- `missing(&TileReport)` is in `readiness.rs:115`, `months.rs:93` and `loading.rs:249`. It could be a method of `TileReport`.
- `MARCH_10` and `SEPTEMBER_5` are in `cube.rs:72` and `clouds.rs:991`.
- The loop that builds every fixture pack is in `cube.rs:515`, `clouds.rs:580` and `months.rs:171`, although `packs::ensure_year` does it.
- `Plain`, `Watching`, `Surface` and `Covering` each repeat a struct, a `Deref` and the `Arc` clones for the config.

The rest is sound. The turns and group locks are a clean design, the lock order is asserted, and the cases test behavior. I found no case in the modules I read in full that should be deleted.

### macOS

macOS runs one seat because nobody has tried more (`turns.rs:44-46`). `SUNLIT_EARTH_TEST_ENGINES=2` in one manual CI run would settle it. Note that lifting the exception alone may change nothing on a runner with three threads, since the seat count is half the threads.

## Not verified

- No timing was measured. The per-start cost comes from `tests/engine/main.rs:8`, the seat table from `docs/testing.md`, and the engine and sleep counts from reading.
- The hosted runners' thread counts, and so their seats, are assumed.
- Whether pack building is a visible share of a readiness case (T3), and whether the repeated residency computation (O5) costs anything.
- Whether `tests/engine/eclipse.rs`, `ocean.rs`, `moon.rs`, `panorama.rs`, `stars.rs` and `sun.rs` hold redundant cases. I looked at their engine use and waits, and not at every assertion.
- The effect of an `opt-level` for the workspace crates in test builds, which the previous review suggested trying. The root `Cargo.toml` sets one for dependencies only, and I found no measurement of it in `docs/`.

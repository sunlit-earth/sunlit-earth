# Review: `sunlit-core` assets, update, image_file, files, test_support

Tree cf0518a. Paths are under `crates/sunlit-core/src/` unless said otherwise. Read only; nothing was compiled or run.

## Summary

The area is in good shape. No production function exceeds 100 lines (longest: `decode_header` 84, `poll_once` 80), no production file exceeds 800 lines, and the three files over 1000 lines are long because of their test modules. Ranked:

1. Move the large test modules out: `assets/tiles/build.rs` (974 of 1682 lines are tests), `assets/cloud_fetcher.rs` (797 of 1356), `assets/tiles/transcoder.rs` (638 of 1267). S each.
2. Three edges make `assets` part of a module cycle (to `renderer`, `memory`, `config`), and `update` depends on `engine` only for `Clock`. All four are cheap to cut and are prerequisites for any crate split. S to M.
3. Bug, low severity: a cloud cache sidecar whose JPEG is missing or unreadable yields no clouds until upstream publishes again (`assets/cloud_fetcher.rs:355, 421-447, 451`). S.
4. Cloud updater unit tests read `SUNLIT_EARTH_CLOUD_URL` from the process environment (`cloud_fetcher.rs:134, 343`), so a developer who has it set gets different results. S.
5. Write-to-temporary-then-rename exists in five shapes despite `files.rs` being its home, and `write_toml` still uses a fixed temporary name that the module's own doc argues against (`files.rs:88`). M.
6. Small leftovers from 2026-09-04: two poison policies (now also inside `transcoder.rs`), `no_limits()` (now in two places), no invariant stated on `DecodedImage`. S.

Status of the 2026-09-04 findings: fixed are C1 (visibility, `no_notify` is `cfg(test)`), C7, D1, D2 and D3 (through `files.rs` and `image_file.rs`; `texture_cache.rs` is gone), E6 (`ScratchDir`), and the stars count pin in F4 (`stars.rs:181` now asserts a floor). Still open are B1 (split of `cloud_fetcher.rs`), C2, E2, E4, E5, and partly E3 (tiles now test a corrupt face at `transcoder.rs:1088`; `texture_loader` still tests only a missing file).

## Long files

| File | Total | Production | Tests | `#[test]` count |
|---|---|---|---|---|
| `assets/tiles/build.rs` | 1682 | 708 | 974 | 21 |
| `assets/cloud_fetcher.rs` | 1356 | 559 | 797 | 32 |
| `assets/tiles/transcoder.rs` | 1267 | 629 | 638 | 22 |

The early `#[cfg(test)]` items in `cloud_fetcher.rs` are `no_notify` (35-39) and `RetryBackoff::delay` (65-68), and `build.rs:673-674` is a test hook call. None of them changes the split materially.

### `assets/tiles/build.rs`

Move the tests first (S). That alone takes the file to 710 lines, which is acceptable.

The production code has three concerns, if a further split is wanted (S to M):

- `tiles/build/key.rs` (about 140 lines): what goes into a pack's key. `Versions`, `CURRENT`, `DECODER_VERSIONS`, `SourceHash`, `hash_file`, `Sources`, `whole`, `sources`, `hashes`, `key_text`, `expected_key` (lines 113-248). `expected_key` stays re-exported through `build`; `Versions`, `CURRENT`, `sources`, `hashes`, `key_text` become `pub(super)`.
- `tiles/build/jobs.rs` (about 280 lines): what a pack holds. The ocean constants (47-60), `Job` (298-317), `decode_face`, `decode_cube`, `chain`, `ocean_color`, `ocean_tolerance`, `prepare` (319-450), `face_key`, `surface_jobs`, `tile_origin`, `Blob`, `tile_planes`, `blob_of` (514-661). `Job`, `Blob`, `prepare`, `decode_cube`, `blob_of` become `pub(super)`.
- `tiles/build.rs` keeps `Unfinished` (23-45), `BuildError`, `Ensured`, `BuildReport` (62-111), `ensure_pack`, `ensure_as` (250-296), `check` (357-363, `pub(super)`), `build` (452-512), `BATCH`, `write_pack` (594-597, 663-706).

The tests would then follow: key and lockfile tests (925-1030 and 1545-1682) with `key`, ocean tests (1265-1544) with `jobs`, the round trip and atomicity tests stay with `build`.

### `assets/cloud_fetcher.rs`

Move the tests to `assets/cloud_fetcher/tests.rs` (S). The remaining 560 lines do not need splitting. If one is wanted anyway, the clean seam is `cloud_fetcher/variant.rs` (lines 89-92 and 103-161: env names, `cloud_variant`, URL and poll interval resolution) and `cloud_fetcher/cache.rs` (94-101, 168-214, 298-324: `CacheMeta`, load, save, discard, `cache_stem`, `cache_paths`), with `cloud_url` and `poll_interval` re-exported because `sunlit-app/src/startup.rs:105, 127` uses them. Delete `cache_dir()` (163-166) on the way, see Other findings.

### `assets/tiles/transcoder.rs`

Keep the 629 production lines whole. It is one state machine (status, controls, worker) and reads well. Move the tests to `assets/tiles/transcoder/tests.rs` (S).

## Inline tests

Worth moving (test module over about 300 lines): the three above, plus `assets/texture_loader.rs` (359 production, 358 test) and `update/checker.rs` (250, 336). The rest are under 300 lines and can stay. If the project adopts "every test module is a sibling file" as a rule, all of them move mechanically.

What stands in the way:

- `include_bytes!` and `include_str!` are relative to the file, so a module moved into a subdirectory needs one more `../`: `update/checker.rs:263`, `update/feed.rs:191`, `update/state.rs:132`, `assets/stars.rs:122`. `update/mod.rs:130` moves to `update/tests.rs` at the same depth and needs no change.
- `build.rs:673-674` calls `tests::after_create`; it keeps resolving with `#[cfg(test)] mod tests;`, and `pub(super)` still fits.
- `assets/tiles/cut.rs:149` is `pub(crate) mod tests` because `build`'s tests use `smooth_cube`; keep the visibility on the `mod tests;` line.
- The source scanning test in `user_state.rs` walks all of `src` and `tests`, and its allow list names no file in this area, so moves do not affect it.
- `build.rs:1634-1682` reads `Cargo.lock` through `CARGO_MANIFEST_DIR`, not a relative path, so it is unaffected.
- Private access keeps working from a child module.

## Dependencies

Production `use`s and paths, verified by grep. Test-only edges are left out.

`assets` uses: `files` (cloud_fetcher.rs:174, build.rs:278, 487, 497, transcoder.rs:543), `geometry::cube` (cut.rs:12), `thread_priority` (transcoder.rs:52), `env_override` (cloud_fetcher.rs:134, 160, 343), `user_state` (cloud_fetcher.rs:165), `config` (cloud_fetcher.rs:22), `memory` (cloud_fetcher.rs:503), `renderer` (tiles/mod.rs:115).

`assets` is used by: `engine`, `renderer`, `memory`, `memory_report`, `update`, the app (`cloud_fetcher`, `cloud_source`, `cube_layout`, `texture_loader`), and integration tests.

Cycles and how to break each:

1. `assets` and `renderer`, directly. `Geometry::check` reads `crate::renderer::tiles::MAX_TILED_LEVELS` (tiles/mod.rs:115). The value is a property of the page table encoding (`renderer/tiles.rs:50`). Fix: define the maximum in `assets::tiles` (or a leaf module) and have `renderer::tiles` assert at compile time that its bit layout can hold it. S.
2. `assets` to `memory` to `renderer` to `assets`. The one call is `crate::memory::log_memory_usage` (cloud_fetcher.rs:503); `memory/mod.rs:91-100` imports `assets::tiles::Geometry` and `renderer` budgets for its VRAM estimate. Fix: split process memory readings (leaf) from the estimate, or drop the log call from the fetcher and let the engine log it. S.
3. `assets` to `config` to `renderer` to `assets`. `cloud_fetcher.rs:22` imports `TEXTURE_RESOLUTIONS` and `DEFAULT_TEXTURE_RESOLUTION`; `config/mod.rs:756` calls `crate::renderer::resolve_sample_count`. Fix: move the two constants to a leaf module (or into `assets`) and re-export from `config`. S.

`update` uses `engine::clock` (update/mod.rs:29, checker.rs:19), `assets::cloud_fetcher::cache_dir` (update/mod.rs:76), `files`, `env_override`. Nothing in the engine uses `update`. Fix: move `engine/clock.rs` to a top level `clock` module and call `user_state::cache_dir()` directly. S. After that `update` is a leaf over `clock`, `files`, `user_state`, `ureq`, `semver` and `time`, and could be its own crate.

`image_file` uses `files` only, plus `png` and `image`; `engine/protocol.rs` converts its error. `files`, `thread_priority` and `test_support` are leaves.

For a crate split: with cycles 1 to 3 cut, `assets` can sit in a crate below renderer and engine, together with `files`, `geometry`, `thread_priority`, `env_override` and `user_state`. It carries the heavier codec and hashing dependencies (`jxl-oxide`, `dds`, `image`, `sha2`, `rayon`, `ureq`). Inference, not measured: the compile time gain from splitting it out is mostly incremental (an edit in engine or renderer would not recompile assets), since those third party crates are already compiled once. `test_support.rs` is already shared into three crates through `#[path]` (`lib.rs:23`, `sunlit-app/src/lib.rs:38`, several test targets), so a split would be a good moment to make it a small dev dependency crate; `earth_fixture_dir` (test_support.rs:96) resolves against the including crate's manifest directory and would have to change then.

## Other findings

### Bug: sidecar without a readable image (low severity, verified by reading)

`CloudUpdater::new` loads the sidecar whether or not the JPEG is there (cloud_fetcher.rs:355), as does `set_resolution` (402). `post_cached` returns false for a missing file (422-424) or a decode failure (437-440) without touching `cached_meta`. `poll_once` then sends the stored ETag (451), and `HttpCloudSource` answers `Ok(None)` on a 304 (cloud_source.rs:172-180). Result: no cloud layer until upstream publishes a new image. The write path already guards this (`discard_cache_meta`, 516-520); a later loss or truncation of the file does not. `update/state.rs:58-70` handles the same case by dropping the ETag. Fix: in both places, ignore the ETag when the image is absent, and clear `cached_meta` when `post_cached` fails to decode. S. Reaching it needs external deletion, disk damage or a power loss, since `save_cache_image` (194) is a plain `fs::write`; how likely that is I cannot say.

### Atomic writes (M)

Five shapes: `files::write_toml` (files.rs:70-99), `update/state.rs:112-125`, `config/mod.rs:709-719`, `image_file.rs:99-156`, and the `Unfinished` drop guard in `tiles/build.rs:23-45`. They differ in real ways: `write_toml` uses `with_extension("toml~")`, a fixed name that two processes share, while the doc at files.rs:21-28 says why that is wrong; it also leaves the temporary file behind when the rename fails (96-98); only the build guard cleans up on a panic. Proposal: `files::write_atomically(path, suffix, impl FnOnce(&mut File) -> io::Result<()>)` with the drop guard, used by all but possibly `image_file` (which has its cancel check between write and rename). `save_cache_image` could use it too and would stop being able to leave a truncated JPEG.

### Duplication (S)

- `tiles/build.rs:319-341` `decode_face` and `texture_loader.rs:168-185` `decode` repeat open, `no_limits`, decode. A shared `open_unlimited(path) -> Result<DynamicImage, String>` in `texture_loader` also gives the limit one place to live.
- `texture_loader.rs` has `downsample_2x` and `downsample_2x_channels`, the same box filter twice, the second delegating to the first for four channels. Possibly kept for speed; not verified.
- Two user agent strings: `cloud_source.rs:115` sends name and version, `update/source.rs:46-53` also OS and architecture. Inference: deliberate or not, one function would make the choice visible.

### Dead or needless (S)

- `CacheMeta::last_modified` (cloud_fetcher.rs:98, 512) and `CloudImage::last_modified` (cloud_source.rs:14) are written and never read outside tests.
- `cloud_fetcher::cache_dir` (163-166) only forwards to `user_state::cache_dir`; its callers are `update/mod.rs:76` and `sunlit-app/src/startup.rs:128`.
- `BuildGate` (transcoder.rs:140-195) is a test seam that its own doc says the app never uses, yet it is public, carried through `engine/handle.rs:101`, and polls with a 10 ms `wait_timeout` (188). It works and the engine tests need it; noted so that it is a conscious choice.

### Drift in error handling (S)

- Poisoned locks: `mailbox.rs` uses `expect` (the `slot_count`, `post` and `take_all` methods), `cloud_source.rs` uses `into_inner`, and `transcoder.rs` does both (`BuildGate::lock` 164-169 recovers, `Shared::lock` 286-290 and `build_all` 560-563 panic).
- Thread spawn failure: `update/mod.rs:110-112` warns and carries on, `transcoder.rs:356` and `engine/cloud_worker.rs` panic.
- `no_limits()` (texture_loader.rs:172, build.rs:322): a corrupt or hostile file in a user supplied textures directory can ask for any allocation. A generous `Limits::max_alloc` would turn that into an error. Whether `jxl-oxide` checks dimensions first is unverified.
- `downsample_2x` underflows on a zero width source (`sw - 1`); no caller can produce one.
- `DecodedImage` has public fields and nothing states `pixels.len() == width * height * channels.count()`, which `orient` and both downsamplers assume.

## Tests

No network beyond loopback (`update/source.rs:108-133`), no real clock in the checker (a `MockClock` drives it), and fixtures are tiny generated files. This is a well built suite.

- Hermeticity (S): `CloudUpdater::new` and `set_resolution` read `SUNLIT_EARTH_CLOUD_URL`. With it set, the retarget and per variant cache tests (cloud_fetcher.rs:1134 onward) would see one URL and the `override` cache entry. Inject the override as a constructor field or resolver.
- Wall clock: `transcoder.rs:1232` sleeps 50 ms three times to show a build stays held, and `1245` asserts a drop takes under 5 s. The margins are wide; flakiness is unlikely.
- `transcoder.rs:1188` `a_drop_at_any_point_of_a_build_leaves_whole_packs_or_none` runs three identical rounds and does not control where the drop lands. The deterministic cases at 1142 and `build.rs:1188, 1209` cover the guarantee; one round would do.
- `transcoder.rs:695` `the_pool_leaves_two_cores_and_takes_at_most_four` only asserts the range of a `clamp`.
- `texture_loader.rs:506` `flip_matches_the_image_crates_own` guarded two spellings of the flip; the cloud path now calls `orient`, so only one spelling is left. Delete unless the golden history still matters.
- Duplicated helpers (S): the `Setup` structs at `build.rs:730-771` and `transcoder.rs:709-747` both lay out the cube fixture and name a cache directory. A shared `tiles` test module would hold one.
- Cost (inference, not measured): the 22 transcoder tests are the likely expensive ones in this area, because most build all 14 packs, several twice, with BC7 encoding in a debug build. The fixture faces are 16 texels, so each build should still be small. If timings show otherwise, the month ranking and preemption cases could run over a prebuilt cache with only the pack under test removed.

## Not verified

- Any run time or compile time figure.
- Whether `jxl-oxide` bounds allocations from a declared header.
- `assets/cloud_haze.rs`, `cube_layout.rs`, `cube_names.rs`, `tiles/codec.rs`, `cut.rs` and `pack.rs` production code was skimmed or not read line by line (all under 460 production lines); `update/feed.rs` tests were not read.
- Leftover `.tmp` files after a process is killed mid export: `image_file.rs` does not sweep them, and the sweep in `wallpaper/mod.rs:916` was not read.

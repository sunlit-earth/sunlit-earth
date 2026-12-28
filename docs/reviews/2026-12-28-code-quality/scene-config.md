# Review: scene, params, config, user_state, lib.rs

Tree cf0518a. Paths are relative to `crates/sunlit-core/src/` unless stated. Nothing was compiled or run.

## Summary

The area is in good shape. Most of what the 2026-09-04 review asked for here has landed: the digest is generated from one macro list, `sun_occlusion.rs` was split into `sky_lens.rs`, `limb_extinction.rs` and `disk_occlusion.rs`, `transit_fraction` is gone, the `sky.rs` FFI helpers exist, the wrong frame comment in `sun.rs` is fixed, the moon sweeps read only the moon, window geometry left `config` proper, and `place_sun` is now about 92 lines (`scene/sun_occlusion.rs:371-462`). What remains, ranked:

| # | Finding | Effort |
|---|---|---|
| 1 | `AppConfig` mirrors `SceneParams` field for field. Embedding `SceneParams` with `#[serde(flatten)]` cuts the parameter checklist from 14 edits to 11, removes about 160 lines of bridge code and one module cycle | M |
| 2 | A config file that fails to parse is replaced by defaults on the next window close, with no backup (`config/window_geometry.rs:17-23`, `config/mod.rs:644-689`) | S |
| 3 | Two hand-written literals of every `AppConfig` field make a new parameter cost two more test edits (`config/mod.rs:883-980`, `1136-1233`); one test is redundant | S |
| 4 | Module cycles `config -> display -> params -> config`, `scene -> display -> params -> scene`, and `config -> renderer / display / wallpaper`. These block a leaf "scene" crate and each is small to cut | M |
| 5 | The user state source scan would silently skip a new crate, and fails if its own tests move to a sibling file (`user_state.rs:662`, `690`) | S |
| 6 | Move inline tests to sibling files: about 3,600 lines in seven files | S each |
| 7 | `scene/eclipse.rs` holds three separable subsystems in 745 production lines; worth splitting | M |

## Long files

| File | Total | Production | Tests | Verdict |
|---|---|---|---|---|
| `config/mod.rs` | 1728 | ~760 | ~968 | move tests; optional split of production |
| `scene/eclipse.rs` | 1344 | ~745 | ~599 | split |
| `params.rs` | 1261 | ~720 | ~541 | keep whole, move tests |
| `scene/sun_occlusion.rs` | 859 | ~464 (plus 14 test-only lines at 465-478) | ~379 | keep whole, move tests |
| `config/migrate.rs` | 814 | ~348 | ~466 | keep whole, move tests |
| `user_state.rs` | 733 | ~255 | ~478 | keep whole, move tests |
| `scene/camera.rs` | 724 | ~345 | ~379 | keep |
| `scene/sky.rs` | 655 | ~371 | ~284 | keep |
| `config/window_geometry.rs` | 606 | ~380 | ~226 | keep, see Dependencies |

`sun_occlusion.rs`: the early `#[cfg(test)]` items are two imports (lines 24-25, 30-31), `SunHorizonParams::GEOMETRIC` (95-103) and `angular_visible_fraction` (465-478). The module is one concern now (placing the Sun) and should stay whole. `angular_visible_fraction` is a test reference implementation: move it into the sibling test file, which removes both `cfg(test)` imports.

`scene/eclipse.rs` split, keeping every public path through `pub use` in `eclipse.rs` so no caller changes:

| New file | Items | Current lines |
|---|---|---|
| `eclipse.rs` | module doc, shared constants and `narrow`, `ShadowAxis`, `surface_point`, re-exports | 1-95 |
| `eclipse/light.rs` | `light_left`, `area_left`, `disks_seen_from`, `rings_left`, `LimbRings`, `limb_rings`, `ShadowLook`, `SOFT_START`, `MIN_REACH` (the half `sphere.wgsl` mirrors) | 96-235 |
| `eclipse/ground.rs` | `penumbra_reaches`, `Cone`, `distance_to_ellipse`, `clearances`, `shadow_center`, `followed_point`, `covered_at_center`, `darkest_light`, `AxisPoint`, `axis_point` | 236-427 |
| `eclipse/search.rs` | `EclipseKind`, `Contacts`, `Greatest`, `Eclipse`, `next_after`, `previous_before`, `nearest`, `on_earth_at`, `in_year`, `Found`, the library FFI, `contacts_around`, `bisect` | 428-743 |

Visibility: `narrow`, the f64 constants, `clearances`, `Cone` and `FOLLOW_SOFTENING` need at most `pub(super)`.

`config/mod.rs`: moving the tests alone brings it under 800 lines, and finding 1 shrinks `AppConfig` and its `Default` (214-590) further. If more is wanted: `config/model.rs` (`QualityTier`, `TimeZoneChoice`, `ExportFormat`, `AppConfig`, `Default`, `sanitize`; 17-590) and `config/persist.rs` (`ConfigFile`, `load*`, `back_up`, `save*`; 174-212 and 592-745). `AppConfig` fields are already `pub`; `sanitize` becomes `pub(super)`.

`params.rs` should stay whole. The macro, the struct and the two translations are one concern.

## Inline tests

A child module keeps private access, so these are mechanical: `params.rs` to `params/tests.rs`, `scene/eclipse.rs` to `scene/eclipse/tests.rs` (or split per the table above), `scene/sun_occlusion.rs`, `scene/camera.rs`, `scene/sky.rs`, `config/mod.rs` to `config/tests.rs`, `config/migrate.rs` to `config/migrate/tests.rs`, `config/window_geometry.rs`, `user_state.rs` to `user_state/tests.rs`. Smaller files can keep theirs.

Checks made:

- `include_str!("fixtures/v0.2.2.toml")` (`config/mod.rs:1335`) still resolves from `config/tests.rs`, which sits in the same directory.
- `user_state.rs` is the one real obstacle. `nothing_reaches_user_state_around_this_module` skips the token scan for exactly `name == "sunlit-core/src/user_state.rs"` (`user_state.rs:690`). Its test module contains the forbidden tokens (`TOKENS`, `ALLOWED`), so moving it to `user_state/tests.rs` fails the test until that line also accepts the new path. S.
- The `digest_mutations` function generated by `scene_digest!` (`params.rs:531`) is private and `cfg(test)`, and a child module sees it.
- No other test in this area reads Rust source by path (grep for `include_str`, `read_to_string`, `CARGO_MANIFEST_DIR`).

## Dependencies

Production edges out of the area:

| From | To | Cause |
|---|---|---|
| `params` | `config` | `AppConfig` import, `from_config`, `write_to_config`, `Default` (`params.rs:11`, `173-177`, `181-341`) |
| `params` | `scene`, `color` | `params.rs:10-15` |
| `scene::sky_lens` | `display::layout` | `SKY_FOV_MIN`, `SKY_FOV_MAX` (`scene/sky_lens.rs:18`) |
| `config` | `display::layout` | `DisplayMode` (`config/mod.rs:8`), `Rect` (`config/window_geometry.rs:12`) |
| `config` | `renderer` | `resolve_sample_count` (`config/mod.rs:756`) |
| `config` | `display`, `wallpaper` | `display::monitors()` and `wallpaper::ensure_dpi_awareness()` (`config/window_geometry.rs:278`, `306`) |
| `config` | `files`, `user_state` | `write_toml`, `unfinished`, `config_file` |
| `user_state` | crate root | `env_override` only (`user_state.rs`, `Sources::user`) |

Back edges: `display/layout.rs:31` imports `OutputParams` and `SceneParams`; `display/mod.rs:190` calls `wallpaper::enumerate_monitors`; `wallpaper/linux.rs:16` and `wallpaper/macos.rs:30` import `engine::wallpaper_sink::WallpaperJob`; the engine and renderer import `config`, `params` and `scene`.

So `config`, `display`, `wallpaper`, `engine` and `renderer` are one strongly connected group today, and `params` and `scene` are pulled into it through `display`. Cuts, each small:

1. Move `SKY_FOV_MIN` and `SKY_FOV_MAX` into `scene/sky_lens.rs` and import them in `display/layout.rs:331-332`. S.
2. Invert `params -> config` (finding 1 under Other findings). `display::layout` still imports `params`, which is fine once nothing below imports `config`. M.
3. Move `find_sample_count_index`, `find_texture_resolution_index`, `texture_resolution_at` and `slint_index` (`config/mod.rs:135-172`, `747-758`) to the app. They are combo box helpers with callers only in `sunlit-app/src/ui_callbacks.rs:628, 776, 778, 1329`. This removes `config -> renderer`. S.
4. Move `window_geometry` out of `config`. Its only callers are `sunlit-app/src/app.rs:639` and `menu.rs:94`, and the app already depends on `windows-sys`. It needs `load_config`, `save_config`, `display::layout::Rect`, `display::monitors` and `ensure_dpi_awareness` to be reachable. This removes `config -> wallpaper`. M.

After those four, `scene`, `params`, `color`, `display::layout`, `config` and `user_state` form an acyclic lower layer with no wgpu in it (dependencies `glam`, `astronomy-engine-bindings`, `time`, `serde`, `toml`, `dirs`), and could become one or two crates. `sunlit-core` can re-export the modules so app and test paths do not change. Costs to plan for:

- `display::layout` has to go with `params`: `OutputParams::framed` is `pub(crate)` (`params.rs:421`) so that only `OutputFraming::applied_to` builds one, and splitting the two would lose that guarantee.
- About 25 `pub(crate)` items in `params.rs` and `scene/` that the renderer and engine use (`ParamsDigest`, `digest`, `quantize_direction`, the shell radii, `effective_*`, `held_camera`, lens constants) become `pub`, which stops `dead_code` from reporting them.
- `test_support::ScratchDir` is `cfg(test)` inside core and used by these tests, so it needs a small dev-only crate. `env_override` and `files` move down with the leaf.
- The source scan lists crates by name (`user_state.rs:662`: `sunlit-core`, `sunlit-app`, `sunlit-ui`). A new crate is not scanned and nothing fails. Change it to read the `crates/` directory before any split.

Inference, not measured: this layer is roughly 6,000 production lines of plain Rust, so extracting it alone is unlikely to change clean build times much, and it does not shorten the rebuild after a renderer or engine edit. Its value is enforced layering.

## Other findings

### 1. The fourteen edits can be eleven (M)

The count in CLAUDE.md and `docs/rendering.md:138` is accurate for production code. Five of the fourteen are pure transcription between two structs with the same field names: the `AppConfig` field, its default, the `SceneParams` field, `from_config` and `write_to_config`. `AppConfig` should hold the scene instead:

```rust
pub struct AppConfig {
    #[serde(flatten)]
    pub scene: SceneParams,
    pub texture_resolution: u32,
    // the other settings that are not shader parameters
}
```

- `SceneParams` and `CameraParams` derive `Serialize` and `Deserialize` with `#[serde(default)]`; its `Default` holds the literals now in `config/mod.rs:487-590`.
- File keys stay as they are with `rename` on `tilt_deg`, `yaw_deg`, `pitch_deg`, `fov_deg` (to `tilt`, `yaw`, `pitch`, `camera_fov`) and `time` (to `scene_time`), and `flatten` on `camera`. `config/migrate.rs` works on the TOML table and does not change.
- `from_config` and `write_to_config` (`params.rs:179-341`) disappear, with three tests about the bridge (`params.rs:758-791`; the first is tautological today, since `SceneParams::default` is `from_config(AppConfig::default())`).
- Churn is small: a grep finds about 15 accesses of scene fields on a config value outside `params.rs` and `config/` (`ui_callbacks.rs`, `tests/slint_ui.rs`), plus those in the config tests.
- The `params -> config` edge inverts, which is cut 2 above.

The remaining eleven: two in `main.slint`, two in `ui_callbacks.rs` (`scene_settings`, `read_params_from_window`), three in `params.rs` (field, default, `scene_digest!` line), one in `uniform_block!`, one in `write_uniforms`, two in `sphere.wgsl`. I would stop there. Generating the WGSL struct or the pass-through lines of `write_uniforms` from the macro would save one edit each and cost readability; the existing name and offset tests already catch drift. Verify first that `toml` integers still deserialize into `f32` fields through `flatten` (I expect so, but did not run it), and note that parse errors may lose their line numbers for flattened keys.

Test edits not counted in the fourteen: the two config literals (finding 3) and `default_test_uniforms` in `crates/sunlit-core/tests/render_pipeline.rs:702`, which lists every field although `Uniforms` derives `Zeroable` and could end in `..bytemuck::Zeroable::zeroed()`. S.

### 2. A typo in config.toml loses every setting (S)

`load` returns `None` on a parse or type error and every caller substitutes the defaults (`config/mod.rs:634-674`). `save_window_geometry` loads that way and saves (`config/window_geometry.rs:17-23`), and it runs on window close (`sunlit-app/src/menu.rs:94`). So a hand edit with one bad value (`config/mod.rs` has a test showing that one malformed color resets the whole file) is overwritten with defaults by opening and closing the window. The comment at `config/mod.rs:676-678` says the file "is left for the next save to replace", so this is known, but the migration path already backs a file up (`back_up`, 704-724) and the failure path does not. Copying the file to `config.toml.bad` in `load`'s error arm, or in `load_and_upgrade`, is a few lines. Verified by reading; not reproduced.

### 3. Smaller items

- `sanitize` (`config/mod.rs:463-480`) clamps `camera_fov` and `sun_flare`, but `f32::clamp` passes NaN through and TOML can express `nan`. Low; only a hand edit produces it. S.
- The longitude and latitude to world vector formula is written in production at `scene/camera.rs:293-295` and `scene/eclipse.rs:390`. One `fn` would give the frame convention a single home. S.
- `lib.rs` is fine at 39 lines.
- Error handling in this area is consistent (log and fall back in config, `Option` in eclipse). No production panic found other than the intended ones in `user_state`.
- No dead code found in what I read. `scene/sun.rs` is mostly `cfg(test)` reference code by design and its module doc says so.

## Tests

Good: no wall clock sleeps, no fixed temp directories (all use `ScratchDir`), and no live state in these files except `validated_geometry_accepts_on_screen`, which now skips without a monitor (`config/window_geometry.rs:440`).

Redundant or low value:

- `serde_round_trip_non_default` (`config/mod.rs:880-984`) is covered by `save_and_load_round_trip` (1123-1238), which round trips the same kind of all-fields literal through the real file path. Delete the former. About 100 lines and one forced edit per parameter. S.
- `serde_round_trip` (863) and `default_window_geometry_is_none` (871) add little beside `a_field_a_file_leaves_out_arrives_at_its_default` (823) and the save and load test. `load_partial_file_fills_defaults` (1275) repeats 823 through the file path.
- `the_default_time_is_live` (1074) and `low_tier_disables_msaa` (1596) pin defaults.
- `default_params_match_default_config` (`params.rs:758`) cannot fail.

Possibly expensive (inference, unmeasured):

- `every_search_finds_an_eclipse_at_the_same_peak` (`scene/eclipse.rs:1182`) walks more than 400 eclipses of two centuries and restarts the library search five times for each, two library searches per result because of `canonical`. Probably the heaviest test in the area. A stride over the list would keep its point.
- `a_squashed_disk_against_the_limb_is_a_round_one_against_a_moved_limb` (`scene/sun_occlusion.rs`, grid at line 627) runs 3.2 million inner iterations. Its doc comment says the sampling density is needed for the tolerance, so the cheap gain is only computing the unit disk mask once.

## Not verified

- No timing for any test or build; every cost statement above is from reading.
- The serde `flatten` proposal was not compiled.
- `scene/month.rs`, `datetime.rs`, `scene_time.rs`, `moon.rs`, `sky_lens.rs`, `limb_extinction.rs`, `disk_occlusion.rs` and the test halves of `camera.rs` and `migrate.rs` were skimmed or not read; they are all under 400 production lines.
- The `cfg(windows)` body of `window_geometry.rs` was not reviewed again.

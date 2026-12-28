# Renderer, geometry, shaders and the GPU tests

Tree: cf0518a. Paths are relative to `crates/sunlit-core/` unless they start with `docs/`. Everything was read, nothing was run. Statements about run time or compile time are inference unless a source is named.

## Summary

The production code in this area is in good shape. Nearly every finding of the 2026-09-04 notes was fixed: the pipelines are built once from a table (`src/renderer/gpu_setup.rs:416-597`), preview and export share `draw_scene` (`src/renderer/render_pass.rs:482`), the uniform block is declared once by a macro and checked against the WGSL (`src/renderer/uniforms.rs:14-49`), device loss returns an error (`render_pass.rs:758-819`), and sizing and slots have their own files. I found one small production bug and no panic reachable from user input. What is left is mostly the size of `tests/render_pipeline.rs` and the shader, and test code that copies production setup.

Ranked by value to the maintainer:

1. `tests/render_pipeline.rs` is 5870 lines and 52 tests, the largest file in the area by a factor of three. Turn it into a directory target like `tests/engine/`. Effort M, mechanical.
2. That file rebuilds the renderer's bind group layout, dummy textures, bind group, sampler, pipelines and shell blend states by hand, so a change to the production versions is not seen there. Export the production ones and delete the copies. Effort M.
3. The GPU uniform readback test (`tests/render_pipeline.rs:905-1367`, about 460 lines) can be replaced by reading the field offsets from naga, which is already a dev-dependency. This also removes one place to edit for every new shader parameter. Effort S.
4. Merge `render_pipeline`, `shading` and `bc7` into one test binary. Keep `engine`, `golden` and `soak` apart. This removes two links of a binary that contains wgpu. Effort S to M, after item 1.
5. Move the test modules of `residency.rs` (1121 lines) and `tiles.rs` (374 lines) to sibling files. Effort S each.
6. Four module cycles run through `renderer`. Three hang on a single constant or function and are each an S fix, worth doing whether or not the crate is split.
7. Split `shaders/sphere.wgsl` (1547 lines). The comment that says declaration order matters is wrong. Effort M.
8. Bug: a blank `WGPU_ADAPTER_NAME` selects the first adapter enumerated instead of the best one. Effort S.

## Long files

| File | Total | Production | Tests | Verdict |
|---|---|---|---|---|
| `tests/render_pipeline.rs` | 5870 | | 52 tests | split into a directory target |
| `src/renderer/residency.rs` | 1986 | 864 | 1122, 25 tests | move the tests, keep the production part whole |
| `shaders/sphere.wgsl` | 1547 | 1547 | | split by section |
| `tests/golden.rs` | 1463 | | 29 tests | keep whole, or move one block |
| `src/renderer/tiles.rs` | 1363 | 988 | 375, 12 tests | move the tests, split CPU from GPU |
| `src/renderer/mod.rs` | 988 | 956 | 32 | keep; group its fields |
| `src/renderer/render_pass.rs` | 886 | 820 | 66 | keep |
| `src/renderer/gpu_setup.rs` | 871 | 809 | 62 | optional split of the pipelines |

### tests/render_pipeline.rs

Proposed `tests/render_pipeline/main.rs` plus modules. Cargo finds `tests/<name>/main.rs` by itself, so the target name and the commands in the docs stay the same. Helpers become `pub(crate)`, as in `tests/engine/harness.rs`.

| New file | Current lines | Content |
|---|---|---|
| `context.rs` | 19-819 | `RenderContext`, bind groups, cubes, `render_with`, `default_test_uniforms`, pixel helpers |
| `basics.rs` | 825-903 | the three first cases |
| (delete) | 905-1367 | the uniform readback, see Tests |
| `shared_rules.rs` | 1369-1758 | the shader against the CPU for the lens, the limb and the eclipse |
| `panorama.rs` | 1760-1971 | the reconstruction round trip |
| `water.rs` | 1973-2364, 2816-2977 | glint, Fresnel shift, sea ice by day and night |
| `ocean_color.rs` | 2365-2815 | the chosen ocean colors |
| `shells.rs` | 2979-3265, 3485-3636 | the shell pipelines and the even modes |
| `clouds.rs` | 3266-3484 | land and ocean settings, haze removal |
| `color.rs` | 3637-3841 | gamma, saturation, independence |
| `cube.rs` | 3842-4719 | faces, warped direction, poles, seams |
| `tiles.rs` | 4720-5870 | tile levels, page table halves, pack tiles |

`avg_luminance_non_clear` (1978), `looking_along` (3858), `middle_pixel` (3880) and `close` (3886) are used across sections and belong in `context.rs`. The two `include_str!("../shaders/...")` at 47-48 need one more `../`.

### src/renderer/residency.rs

Production is one algorithm (which tiles a camera wants) in the order types, tile shapes, lens, descent, ranking. The longest function is `mark` at 71 lines (745-815). Leave it in one file and move only the tests.

### src/renderer/tiles.rs

Two concerns that meet at one struct:

- CPU bookkeeping, no wgpu: `PageEntry` and its bit constants (40-102), `TileId` (104-109), `TileLayers` (170-258), `CellLevels` (260-331), `PageSurface` and `PageTable` (333-547). About 370 lines. All 12 unit tests cover only this part.
- GPU resources: `TileUpload`, `TileTexels`, `decode_tile` (111-168), `OceanCells`, `SurfaceTiles`, `rgba_levels`, `create_array` (549-986).

Move the first group and the tests to `renderer/page_table.rs` and re-export its names from `tiles` so that `engine/tile_loader.rs:43` and the tests keep their paths. No visibility changes are needed: `SurfaceTiles` uses only public methods of the moved types.

### shaders/sphere.wgsl

The comment at 1474-1475 says the Milky Way section sits after the Sun "because `sky_lens_direction` has to be declared before it is called". That is not so: `fs_rayleigh` calls it at 997 and it is declared at 1224, in the shader that ships. Module scope declarations in WGSL can come in any order, so the file can be cut anywhere.

`sphere_shader_source` (`gpu_setup.rs:616-622`) already concatenates two files. Proposed files, in the current line ranges: `uniforms.wgsl` (1-157), `sky_lens.wgsl` (167-232, 1160-1173, 1222-1238, 1344-1354), `stars.wgsl` (159-166, 234-321), `moon.wgsl` (323-370), `earth.wgsl` (372-651), `eclipse.wgsl` (677-774), `shells.wgsl` (653-675, 776-787, 945-1092), `clouds.wgsl` (789-882), `limb.wgsl` (884-943), `sun.wgsl` (the rest of 1094-1467), `milky_way.wgsl` (1469-1547).

Three things read the shader by path and must follow: `gpu_setup.rs:619-620`, `uniforms.rs:217`, and `tests/render_pipeline.rs:47-48`. Do it together with a public `renderer::shader_source()` so that the concatenation exists once. The cost is that naga's error line numbers refer to the concatenated text, as they already do with `blend.wgsl` in front.

### Files that should stay

`tests/golden.rs` is one policy and its cases. If it grows further, the eclipse comparisons (1056-1305), which use no reference image, are the natural piece to move. `src/renderer/mod.rs` is one struct and 33 thin `pub(crate)` methods; see Other findings for its fields. In `gpu_setup.rs`, lines 398-696 (`Pipelines`, `SPECS`, `create_pipeline`) would make a clean `pipelines.rs`, worth doing only if finding 2 is taken up, because the tests would then import it.

## Inline tests

A child module keeps access to private items, so none of these moves needs a visibility change. There is a build argument for the move as well as a readability one: an out-of-line `#[cfg(test)] mod tests;` is not read when the library is built without tests, so editing it should not mark the library, the app and every integration target as stale, while editing an inline test module does. This is inference from how rustc records source files; it was not measured here.

| File | Move | Obstacle |
|---|---|---|
| `renderer/residency.rs:865-1986` | yes, `renderer/residency/tests.rs` | none; uses private `SHIPPED.levels`, `Lens`, `Shape` |
| `renderer/tiles.rs:989-1363` | yes, with the split above | none |
| `renderer/surface.rs:591-753` | worthwhile, 163 lines of 753 | none |
| `wgpu_init.rs:286-448` | worthwhile, 163 lines of 448 | none |
| `renderer/uniforms.rs:213-316` | leave | `include_str!` at 217 is relative to the file |
| everything else in the area | leave | under 115 lines each |

`user_state.rs:659-713` scans every `.rs` file under `src` and `tests` recursively, so new files are covered. Its `ALLOWED` list matches by file name, and it names no file of this area, so none of these moves touches it.

## Dependencies

The renderer uses `assets` (`mailbox`, `texture_loader`, `tiles`, `stars`, and `cloud_fetcher` for one type alias), `params`, `scene`, `geometry`, `color`, `memory` and `memory_report`. It is used by `engine`, and by the cycles below. `geometry` and `color` use nothing else in the crate. `wgpu_init` uses nothing else either and is used by `engine` and by the app (`app.rs:351`).

| Cycle | Cause | Fix | Effort |
|---|---|---|---|
| `assets` and `renderer` | `assets/tiles/mod.rs:115` reads `renderer::tiles::MAX_TILED_LEVELS` | define the constant in `assets::tiles`, and assert at compile time in the renderer that it fits the entry's step bits (`renderer/tiles.rs:40-50`) | S |
| `config` and `renderer`, through `params` | `config/mod.rs:756` calls `renderer::resolve_sample_count`; `params.rs:11` imports `AppConfig`, and the renderer uses `params` | move `renderer/sizing.rs` out of the renderer. It is pure and touches no wgpu type (166 lines) | S |
| `memory` and `renderer` | `memory/mod.rs:96` and `:100` read `finest_level` and `CPU_TILE_LAYER_BUDGET`; the renderer calls `memory::log_memory_usage` (`mod.rs:875`, `textures.rs:66`, `gpu_setup.rs:349` and others) | pass the array's layer count and the finest level in, or move the budget estimate at `memory/mod.rs:91-108` next to the renderer | S |
| `scene` and `display` | `scene/sky_lens.rs:18` imports `SKY_FOV_MIN` and `SKY_FOV_MAX` from `display::layout`, which imports `params` (`display/layout.rs:31`), which imports `scene` | define the two constants in `scene::sky_lens` | S |

Two more edges matter for a split. `renderer/mod.rs:32` imports `NotifyFn` from `assets::cloud_fetcher`, so the renderer depends on the download code for a type alias; it belongs in `assets::mailbox`. `params.rs` depends on `config` for `from_config` and `write_to_config`, so any crate that holds `SceneParams` also holds the config, unless those two functions move to `config`.

On a renderer crate: after the four fixes, `renderer`, `geometry` and `wgpu_init` can sit above a crate with `scene`, `params`, `color` and the asset formats, and below the engine. The price is that the 33 `pub(crate)` methods of `Renderer`, with `RendererConfig`, `RenderOutcome`, `SurfaceLayer`, `SurfaceFormats`, `WgpuContext`, `wgpu_init::init` and `TextureMailbox::take_all`, become public, which undoes a narrowing the last review asked for. The gain would be that an edit to the engine, the display code or the wallpaper code does not recompile the renderer. Whether that is worth it depends on the compile measurements being taken elsewhere. I would do the four fixes first and decide after.

## Other findings

**Bug: a blank `WGPU_ADAPTER_NAME` changes the adapter.** `wgpu_init.rs:270-277` takes the variable as it is and picks the first adapter whose name contains it. Every string contains the empty string, so a blank value selects whichever adapter wgpu lists first, which can be an integrated GPU or the CPU, and skips the ranking at 281-283. The project's rule for its own variables is that blank means unset. Filter out a blank value. Effort S.

**The renderer's fields are still flat.** `Renderer` has 39 fields (`renderer/mod.rs:91-167`); the last review counted 47 and suggested grouping. Two groups would pay now. `Targets` (render texture, depth, the two MSAA views, width, height, sample count) would replace the four-part tuple of `create_render_textures` (`gpu_setup.rs:703-714`), which is unpacked at `gpu_setup.rs:344`, `gpu_setup.rs:802` and `mod.rs:858`. `Placeholders` (the four dummy views) would shorten the bind group helpers at `mod.rs:629-702`. Effort S to M, low urgency.

**Two leftovers in the target setup.** `PREVIEW_USAGE` still carries `TEXTURE_BINDING` with a comment that calls it an open question (`gpu_setup.rs:15-22`). The render texture is used in exactly two places, as an attachment (`render_pass.rs:526`) and as a copy source (`mod.rs:811`), so the flag can go. In `export_image_with`, a cleared `last_resolved` after a resolution change is reported as "No frame rendered yet" (`mod.rs:855`) although one was; I did not check whether the engine can export in that window.

**Duplicated shader code.** `fs_nightglow_orange` and `fs_nightglow_green` (`sphere.wgsl:1032-1058` and `1067-1092`) differ in the color, the time-of-night term and the side of the balance. `fs_sun_disk` repeats the body of `limb_hue_km` at 1401. Both were in the last review. The first is a clean helper; the second needs the transmission for the amplitude as well, so it should take a function from transmission to hue. Verify with a golden run. Effort S.

**Long functions.** `create_renderer` (`gpu_setup.rs:110-396`, 287 lines) and `write_uniforms` (`render_pass.rs:154-339`, 186 lines). Both are linear and both say why in an `#[expect]`. In the first, the bind group layout (175-211) and the placeholders (213-255) are separable and are what the tests would import. In the second, the struct literal is most of the length. `PageTable::check` (`tiles.rs:473-546`) is deeply nested and would read better with the per-entry match as its own function.

**Panics.** The remaining `expect` calls in production assert invariants established a few lines earlier, for example `renderer/mod.rs:619`, `776`, `777` and `tiles.rs:823`. I found none that input can reach.

**Small drift.** Files that still open without a `//!` doc: `frame.rs`, `gpu_setup.rs`, `render_pass.rs`, `textures.rs`, `texture_routing.rs`, `geometry/sphere.rs`, `wgpu_init.rs`. Plan and research references remain in comments at `surface.rs:150` and `:210`, `tiles.rs:31` and `:37`, `wgpu_init.rs:176`.

## Tests

### Should the test binaries be merged?

The brief counts five targets beside the engine one: `render_pipeline`, `shading`, `bc7`, `golden`, `soak`. My answer is to merge the first three and keep the rest.

| Target | Verdict | Reason |
|---|---|---|
| `soak` | keep apart | its leak checks read process-wide counters, `decoded_pixels` and `downloads` (`tests/soak.rs:27-29`), and any other test decoding a texture in the process would break them |
| `engine` | keep apart | it turns debug labels off for the whole process before the first instance (`tests/engine/harness.rs:32-38`) and runs up to eight engines |
| `golden` | keep apart | `golden.yml` runs it by name to regenerate references, and it holds a software engine for the whole run |
| `render_pipeline`, `shading`, `bc7` | merge into one `gpu` target | each is a device, a mutex and short cases with no process-wide state |

The merge costs no run time from serialization: cargo runs targets one after the other and each of the three already serializes on its own mutex. It should save two links of a binary that contains wgpu and the core library, which is inference until measured.

One rule has to hold. The three files open four devices between them (`render_pipeline` one, `shading` a primary and a software one, `bc7` one). In one process, three separate mutexes would let one file open a device while another draws. `docs/testing.md:63` records a failure from two threads asking for an adapter at once, and `:99` a crash in the Vulkan loader when devices open while others record labels. So the merged target needs one lock that every case holds from start to end, not one per file. Update `docs/testing.md:32`, the command list in `CLAUDE.md` and the comment in `.cargo/config.toml`, which already omits `bc7`.

### Copies of production setup

`tests/render_pipeline.rs` defines its own versions of:

- the bind group layout (112-175), against `gpu_setup.rs:175-211`
- the placeholder tile array and page table (257-298), against `gpu_setup.rs:58-103`
- the bind group (480-531), against `textures.rs:287-339`
- the globe pipeline (194-233) and the shell pipelines with their blend states (2998-3084), against `SPECS` and `create_pipeline` (`gpu_setup.rs:485-696`)
- the flat sampler (102-110), without the 16x anisotropy production sets at `gpu_setup.rs:169`

The doc comment at 2989 says each shell has "the blend production gives it", but it is a second statement of it. If the Rayleigh blend changed in `SPECS`, these cases would go on testing the old one, and only the goldens would notice. Making the layout, `create_bind_group`, the placeholders and `Pipelines` public, as `uniforms`, `tiles` and `surface_sampler_descriptor` already are for the same reason, removes roughly 250 lines and makes the target test the real pipelines.

### The uniform readback

`uniform_buffer_field_offsets_match_wgsl` with its probe and tables (905-1367) writes 115 values and reads them back through a compute shader. Since it was written, `uniforms.rs` gained two unit tests that compare names, types and offsets field by field. They compute the WGSL offsets with a hand-written layout rule (`uniforms.rs:220-230`), which is the one thing the GPU test still adds. naga computes the same offsets when it parses the shader and stores them on each struct member, and `gpu_setup.rs:840` already parses the shader in a unit test. Reading the offsets from naga would let the readback, the layout rule and the parser at `uniforms.rs:242-263` all go.

This also shortens adding a shader parameter. `CLAUDE.md` counts fourteen edits in seven files, but the two full `Uniforms` literals in this file (703-811 and 1202-1301) have to name every field too, so it is sixteen in eight. Without the readback one literal is left, and the padding fields in it can come from `..bytemuck::Zeroable::zeroed()`, which the struct already derives.

### Cases that do not check what they say

- `day_side_brighter_than_night_side` (845) looks only at the lit center and compares it with 50. It never reads the night side.
- `cloud_pipeline_renders_with_alpha` (3191) counts visible pixels and says nothing about alpha. `under_the_umbra_the_clouds_keep_their_opacity_and_darken` (3212) covers opacity.
- `sphere_renders_visible_pixels` (826) asks for more than 100 pixels, which most of the other cases imply.

Fix the first, delete the other two.

### Wrong or stale comments in tests

- `render_pipeline.rs:311` says the clear color matches production. It is (0.02, 0.02, 0.05); production is (0.005, 0.005, 0.01) at `render_pass.rs:385-390`.
- `golden.rs:246-251` and `:1441-1442` say three cases compare a window. Four do (669, 701, 747, 788).
- `golden.rs:1456` has a run of spaces inside the failure message where a line continuation was lost.
- `engine/main.rs:9` speaks of seven pipelines; there are ten.

### Cost and flakiness

There are no sleeps in `render_pipeline`, `shading` or `bc7`. The one wait in `golden` polls every 20 ms with a 60 s limit (303-315) and is sound. I see no source of flakiness here beyond the device rules above.

Avoidable work, none of it measured: `render_shell` builds a new pipeline on every call (3110), and `the_even_modes_light_every_shell_the_same_on_both_hemispheres` calls it 20 times for four distinct pipelines. The full shader is compiled again for each probe: uniform readback, shared rules, panorama, twice for the cube probe (4382, 4441) and once for the tile probe. Caching the pipelines and the cube probe in the context is easy once the file is split.

The heaviest unit test by operation count is `every_pixel_gets_the_level_its_footprint_asks_for` (`residency.rs:1127`), which casts three rays for each of 14,400 pixels over 64 cameras and two adapter kinds. It is the only thing that proves the descent's bounds, so keep it; a wider stride is the lever if it shows up in timings.

Duplicated helpers: the map and poll readback exists in `common/mod.rs:99-132` and again in `shading.rs:178-234`; device creation in `common/mod.rs:47-90` and in `bc7.rs:142-175`, the latter on purpose with the app's limits; the luminance weights are written out four times in `render_pipeline.rs` (686, 1996, 2556, 2844) and again in `golden.rs`, `shading.rs`, `engine/textures.rs` and `engine/tiles.rs`. `common::GPU` (`common/mod.rs:94`) has no user; the last review reported it already.

## Not verified

- No cargo command was run. The build and run time statements above are reasoning, and no test timings for the current tree were available for these targets.
- That naga's member offsets are reachable the way described: I know the API but did not compile a test against it.
- `render_pipeline.rs` was read in parts: 1-900, most of 905-1615, 2975-3210, the pack tile case and its helpers, and the rest by its item list and by search. The line ranges in the split table come from that list. A helper shared across two proposed files may have been missed.
- `tests/engine/` was only read where it bears on the merge question.
- The shader was reviewed for structure and duplication. Its physics and color constants were not checked.

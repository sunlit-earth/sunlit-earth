# Platform area: display, desktop, wallpaper, cover

Tree: cf0518a. Read only, nothing compiled or run. Paths are relative to `crates/sunlit-core/src` unless they start with a crate name.

## Summary

The area is in good shape: decisions are pure functions that are tested on every OS, the only `expect` in production code is in `display/layout.rs:71`, and no function is much over 100 lines. About 8,200 of its 12,663 lines are production code (estimated from where each file's test module starts). It is a good candidate for its own crate, with a short list of prerequisites.

Ranked findings:

1. Bug: the wallpaper generation sweep can delete a file a screen still shows (`wallpaper/mod.rs:357`, `:403`). Effort S to M.
2. A platform crate is feasible. The blockers are the job types in `engine/wallpaper_sink.rs`, four small core utilities, and the framing math that lives inside `display/layout.rs`. Effort L.
3. `display` and `wallpaper` depend on each other, and the Windows monitor enumeration exists twice. Moving it to `display/windows.rs` fixes both. Effort M.
4. Split `display/layout.rs` into monitor geometry (platform) and framing (core). Effort M.
5. Move the four large test modules to sibling files. Effort S.
6. Per-OS file layout follows several conventions. Effort M.
7. Setter programs and `xrandr` run with no timeout. Effort S.

## Bug: the sweep removes generations that are still on screen

`Publication::commit` keeps the new generation and one previous one (`GENERATIONS_KEPT` is 2 off macOS). `previous` is the last committed generation (`wallpaper/mod.rs:361-364`), not the last one a setter actually applied, and `sweep_generations` breaks out of its keep loop as soon as `previous` is in the list (`:413-422`). Nothing tracks which screen references which generation, although the doc at `:335-336` says the sweep removes "the generations no screen holds any more" and `:345` says everything removed is "referenced by nothing the desktop currently holds".

Two paths break that, both verified by reading `commit`, the sweep and the callers:

- One screen mode on a session with several screens. Publish A in "every screen" mode writes a file per screen. Publish B in "one screen" mode paints only the anchor and keeps A. Publish C removes A while the other screens still point into it (Windows: `wallpaper/windows.rs:305-319`; KDE, XFCE and Deepin: `wallpaper/linux.rs:49-78`). The test `a_screen_left_alone_keeps_the_generation_it_still_references` (`wallpaper/mod.rs:844`) stops after B, so it passes.
- A setter that fails. Every platform commits before running the setter (`windows.rs:289,299,319`, `linux.rs:69,83,100`, `macos.rs:88`). After A succeeds and B's setter fails, C's commit removes A, which is what the desktop shows. The portal path reaches this easily: `write_placement` commits (`linux.rs:196`) before `portal::publish` refuses because a dialog is still pending (`wallpaper/linux/portal.rs:136`), so two automatic publishes with an unanswered dialog sweep the shown file.

What a desktop does with a deleted file (blank screen after logon, Plasma falling back) is inference and was not tried. Suggested fix: split "commit" into "record" and "sweep", sweep only after the setter succeeded, and keep every generation that a skipped screen was last painted from (a small per monitor map in `PUBLISHED`, or simply keep all generations while the mode is "one screen" and the session has several screens, up to a cap). Add the three publish variant of the existing test.

## Dependencies

### What the four modules need from the rest of sunlit-core

| Needed | Used at | How to satisfy it in a separate crate |
|---|---|---|
| `engine::wallpaper_sink::{WallpaperJob, JobImages, Frame}` | `wallpaper/mod.rs:301,305`, `linux.rs:16`, `linux/root_pixmap.rs:8`, `macos.rs:30`, `windows.rs:279` | Move to `wallpaper/job.rs`. `WallpaperSink`, `SystemWallpaper`, `CountingSink` (`wallpaper_sink.rs:137-315`) can move with them; `engine` re-exports |
| `memory::log_memory_usage` | only through `SystemWallpaper::publish` (`wallpaper_sink.rs:254`), if the sink moves | Drop it there and log at the engine's call site |
| `user_state::{data_dir, cache_dir, require}` | `wallpaper/mod.rs:52`, `cover/linux/kwin.rs:104`, `wallpaper_sink.rs:252` | Small base crate (below) |
| `env_override` | `desktop/probe.rs:51`, `display/mod.rs:221`, `display/watch.rs:132` | Base crate |
| `image_file::write_png` (which needs `files::unfinished`) | `wallpaper/mod.rs:285`; `engine/publish.rs:622` and the app also use it | Base crate |
| `test_support::ScratchDir` | `wallpaper/mod.rs:486` (tests) | Include by `#[path]` as the integration tests already do |
| `params::{SceneParams, OutputParams}` | `display/layout.rs:31` (framing only) | Keep framing in core |
| `scene::camera`, `scene::sky_lens` | `display/layout.rs:857-858,984` (tests only) | Those tests stay with framing |

So the shape is `sunlit-base` (`env_override`, `user_state`, `files`, `image_file`; deps `dirs`, `image`, `png`, `toml`, `serde`, `tracing`), then `sunlit-platform` on top of it, then `sunlit-core` on top of both. The alternative without a base crate is to pass the data and cache directories in and to inject the PNG writer, but `require` and the claim flag have to be shared anyway.

### What the rest needs from the four modules

- engine: `display::Monitor` (`handle.rs:71`, `mod.rs:189,194`, `protocol.rs:216`), `layout::{DisplayMode, Rect, crop, bounds_of, resolve_anchor, render_groups}` (`publish.rs:20-21,378,400`, `mod.rs:1503`), the framing functions (`mod.rs:432,768,1126-1128,1278`, `publish.rs:402,423,597`), `cover::{Cover, CoverProbe, Coverage}` (`engine/cover.rs:16`, `handle.rs:62`, `protocol.rs:220`), `wallpaper::{check_supported, set_wallpaper_job}` (`wallpaper_sink.rs:212,253`).
- config: `DisplayMode` (`config/mod.rs:8`), `Rect` and `overlap_area` (`config/window_geometry.rs:12,96`), `display::monitors` (`:306`), `wallpaper::ensure_dpi_awareness` (`:278,593`). `overlap_area` is `pub(crate)` (`layout.rs`, `impl Rect`) and would become `pub`.
- scene: `layout::{SKY_FOV_MIN, SKY_FOV_MAX}` (`scene/sky_lens.rs:18`). These belong to framing and stay in core.
- sunlit-app and the e2e harness: `display`, `display::layout`, `cover::system_probe`, `desktop::{choose_current, detect_current, Backend, Invocation, Placement, Reach, Mechanism, names_a_file_under}`, `wallpaper::published_wallpaper_files`. A `pub use sunlit_platform::{cover, desktop, display, wallpaper}` in core keeps every path.

`pub(crate)` items that would need to become `pub`: `Rect::overlap_area`, `Rect::relative_to`, `DisplayMode::from_name`, `ensure_dpi_awareness`, and `check_supported` and `set_wallpaper_job` if the sink stays in core.

### Cycles and how to break them

- display and wallpaper: `display::monitors` on Windows calls `wallpaper::enumerate_monitors` (`display/mod.rs:190`), and wallpaper uses `Monitor`, `DisplayMode` and `display::macos`. Break it by moving `enumerate_monitors`, `ensure_dpi_awareness`, `adopt_device_paths`, `assign_device_paths`, `display_label`, `wide_to_string` (`wallpaper/windows.rs:47-242`) to `display/windows.rs`. `adopt_device_paths` needs `IDesktopWallpaper`, so `windows/shell.rs` moves to a shared private module. `cover/windows.rs:29` and `window_geometry.rs:278` then call `display` too. The previous review flagged this and it is still open.
- desktop and wallpaper: `LiveSession::wallpaper_dir` calls `wallpaper::wallpaper_dir` (`desktop/probe.rs:100`) while `wallpaper/linux.rs` drives `desktop`. Break it by having the probe call `user_state::data_dir` or by passing the directory into `LiveSession::new`. As a side effect the current call creates the directory while only asking a question.
- wallpaper and engine: the job types, as above.
- display and params/scene: `layout.rs` needs `SceneParams`, `params.rs:797` and `sky_lens.rs` need `layout`. Splitting framing out breaks it.
- Inside the group, `cover` uses `desktop::probe::{wayland_globals, name_has_owner}` (`cover/linux/probe.rs:126,133`) and `display::macos::active_displays` (`cover/macos.rs:26`). One way only, fine within one crate.

### External dependencies that would leave sunlit-core

Leave entirely: `x11rb`, `zbus`, `wayland-client`, `wayland-protocols-wlr`, `winreg`, `windows` (only `wallpaper/windows/shell.rs` uses it), `objc2`, `objc2-app-kit`, `objc2-foundation`, `objc2-core-foundation`, `objc2-core-graphics`, `objc2-color-sync`, `dispatch2`. `dirs` leaves too if `user_state` goes to the base crate.

Stay: `windows-sys` (`memory`, `thread_priority`, `config/window_geometry`; the platform crate needs it as well, and core's feature list can shrink, probably by `Dwm` and `Shell`), `rustix` (`thread_priority`, and `wallpaper/linux/swaybg.rs` in the platform crate), `libc` and `mach2`.

Compile time (inference, not measured): a clean build compiles the same dependencies either way. The gain is that editing renderer, scene or engine code no longer recompiles these 8,200 lines, and `cargo test -p sunlit-platform` would run about 175 tests of this area without building `wgpu` or `naga`. Editing platform code still rebuilds core and the app. The maintainer should weigh it against measurements of where the time goes.

Things a move would silently break:

- The user state source scan walks a fixed crate list (`user_state.rs:662`) and has an allowance for `sunlit-core/src/wallpaper/windows.rs` (`:469`). A new crate not added to the list is not scanned.
- Log targets change from `sunlit_core::cover` to `sunlit_platform::cover`; `sunlit-app/tests/e2e.rs:1413` sets `RUST_LOG=sunlit_core::cover=debug`.
- `docs/architecture.md`, `docs/testing.md` and `CLAUDE.md` name these paths. `xtask/src/commands/dist.rs:383` uses the glob `sunlit-*`, so a `sunlit-` prefixed name needs no change there.

## Long files

| File | Total | Production | Tests |
|---|---|---|---|
| `display/layout.rs` | 1362 | 582 | 780 |
| `desktop/choose.rs` | 1317 | 676 | 641 (fake 153) |
| `desktop/mod.rs` | 1125 | 796 | 329 |
| `wallpaper/mod.rs` | 920 | 464 | 456 |
| `display/watch.rs` | 722 | 598 | 124 |

`display/layout.rs` holds four concerns. Proposed, with line ranges approximate to the doc comments:

- `display/layout/mode.rs`: `DisplayMode` and its serde impls, about 33-123.
- `display/layout/geometry.rs`: `Rect`, `bounds_of`, clamps, `Anchor`, `resolve_anchor` (124-245), `RenderGroup`, `render_groups`, `crop` (487-582). `layout/mod.rs` re-exports, so paths do not change.
- Core side, for example `scene/framing.rs` or `framing.rs`: module doc 1-26 and `Framing` through `canvas_framing` (246-486), importing `Rect` from the platform side. `OutputParams::framed` (`params.rs:421`) stays `pub(crate)` this way, which keeps the guarantee that every render went through framing. If framing moved with the platform crate that guarantee would be lost.
- Tests follow: canvas and anchor tests (to about 783), framing (784-1143), groups and crop (1144-1329), mode (1330 on).

`desktop/mod.rs`: keep `Invocation`, `Placement` and the constants in `mod.rs`; move `Kind`, `Mechanism`, `Reach`, `Backend` and its impl with `file_uri` (64-480) to `backend.rs`; move `Gate`, `Row`, `ROWS`, the backend constants, `DESKTOP_WINDOW_OWNERS`, `COMPOSITING_SHELLS` (482-783) to `table.rs`. Constants become `pub(super)` or stay `pub(crate)`; `Backend.kind` needs `pub(super)` for the table to construct it.

`desktop/choose.rs`: once the tests are out it is 676 lines and can stay whole. If wanted, `ladder`, `portal_applies`, `wayland_rungs`, `x11_rungs` (181-455) form a clean `ladder.rs`.

`wallpaper/mod.rs`: 464 production lines, fine after the tests move. The generation store (lines 25-463) is all of the production code, so a `wallpaper/store.rs` would only be worthwhile together with the sink and job types moving into `wallpaper/`.

`display/watch.rs`: three inline OS modules of 170, 130 and 235 lines. Split for consistency (see below), not for length.

`cover/mod.rs` (475, tests already external) should stay whole.

## Inline tests

Move, each through `#[cfg(test)] mod tests;` like `cover/mod.rs:476`: `display/layout.rs:583`, `desktop/choose.rs:677-1317` (`fake` to `choose/fake.rs`, `tests` to `choose/tests.rs`), `wallpaper/mod.rs:465`, `desktop/mod.rs:804`, and if wanted `display/mod.rs:246` (230 lines) and `display/macos.rs:237`. Private access keeps working. `desktop/kde.rs:77`, `setters.rs:66` and `xfce.rs:158` import `crate::desktop::tests::{commands, two_screens}`, which still resolves. No test reads these files by path except the user state scan, which reads every `.rs` file and is indifferent to the move. The other test modules are under 150 lines and can stay.

## Per-OS file conventions

Not consistent. What exists today:

- `wallpaper`: `linux.rs` plus `linux/`, `windows.rs` plus `windows/shell.rs`, `macos.rs`. The closest to a clean shape. Linux files hold pure logic at the top and a `#[cfg(target_os = "linux")] mod live` inside.
- `cover`: `windows.rs`, `macos.rs`, `linux/mod.rs` with one file per route, all OS decision logic in the shared `cover/mod.rs`.
- `display`: `macos.rs` is a file, Windows lives in `wallpaper/windows.rs`, Linux `xrandr` is inline in `mod.rs` (with `monitors` written four times at `:183-207` and `outputs` three times at `:216-244`).
- `display/watch.rs`: inline `mod x11`, `mod core_graphics`, `mod win32`.
- Compiling Linux logic on other hosts is done three ways: `cfg(any(target_os = "linux", test))` (`wallpaper/mod.rs:18`), `cfg_attr(not(linux), allow(dead_code))` (`desktop/mod.rs:22`, `cover/linux/mod.rs:10`), and pure functions in the parent (`cover/mod.rs`).

Recommendation: one rule, written in `docs/platforms.md`. OS code goes in `windows.rs`, `macos.rs`, `linux.rs` or `linux/`, named by OS and not by API; the parent holds types and pure decisions and re-exports. Concretely `display/{windows,linux,macos}.rs` and `display/watch/{windows,linux,macos}.rs`. For cross host testing prefer the `cfg_attr` dead code form, which also works for `cargo clippy` in test and non test builds alike.

## Other findings

- External commands without a timeout: `display::outputs` (`display/mod.rs:222-225`) and the setter runner (`wallpaper/linux.rs:111-115`) call `Command::output()`. They run on the engine thread when publishing (the sink is called from the engine). A hung `xrandr`, `gsettings` or `xfconf-query` would stall the engine; that such a hang happens is inference. `portal.rs` and `macos.rs` already bound their waits. S.
- Duplication: `EnumDisplayMonitors` plus `GetMonitorInfoW` plus `wide_to_string` in both `cover/windows.rs:61-130` and `wallpaper/windows.rs:79-226` (share the raw enumeration, not `monitors()`, since the latter also opens COM). `newest_generation` and `newest_generation_other_than` (`wallpaper/mod.rs:188`, `:384`) differ by one filter. Three rectangle shapes (`layout::Rect`, `cover::Rect`, and `Screen` next to `Monitor`) with two overlap functions; the edges form suits cover's math, so leave it unless the crate work touches it. `APP_ID` is declared in `desktop/mod.rs:750` and again in `sunlit-app/src/app.rs:34`; the portal identity depends on them matching. S.
- Dead code: `display::macos::outputs` (`display/macos.rs:225`) is reached only through `display::outputs`, whose callers are the Linux path, the e2e harness cases that need `xrandr`, and a macOS unit test. S.
- Stale docs: `display/mod.rs:211` says `outputs` returns `None` on every platform but Linux, but macOS returns a list. The module docs of `display/mod.rs` and `wallpaper/mod.rs` describe the pre macOS split. S.
- Public surface: `pub mod linux` (`cover/mod.rs:18`) has no user outside the crate. Most of `cover/mod.rs`'s per-OS fact types and `desktop::{choose, Session, PortalFacts, X11Facts}` likewise. This matters after a crate split, when `pub` stops the dead code lint from seeing them.
- Carried over from the previous review and still open: `DisplayMode::index` ends in `expect` (`layout.rs:71`); error capitalization is mixed (`wallpaper/mod.rs:55,255` and `windows.rs:399-422` are sentence case, the rest lowercase, and these reach the status line).
- Minor, by reading: `set_wallpaper` strips four code units from a `\\?\` path (`wallpaper/windows.rs:430-440`). For a network data directory `canonicalize` yields `\\?\UNC\server\share`, which would become `UNC\server\share`. Only reachable with a redirected or overridden data folder. S.
- Over-long functions: none worth a change. The longest are `portal::publish` (`wallpaper/linux/portal.rs:135`, about 100), `wayland_rungs` (`desktop/choose.rs:291`), the Windows `set_wallpaper_job` (`windows.rs:278`), `paint` (`macos.rs:175`), the X11 cover `query` (`cover/linux/x11.rs:88`).

Settled from the previous review: the `wallpaper` and `desktop` splits, `display/mod.rs`, the shared Arc dedupe write loop (`write_job`), the shared PNG writer, poison handling on `PUBLISHED`.

## Tests

Good overall: the choice ladder, the cover decisions and the layout math are fast pure tests. No sleeps in this area's tests.

- Environment dependent tests ask the live session: `a_linux_refusal_says_what_was_tried` (`wallpaper/linux.rs`, D-Bus, X11, portal introspection), the macOS support check (`macos.rs:414`), the Windows enumeration (`windows.rs`) and `a_platform_with_no_query_answers_that_it_cannot_ask` (`display/mod.rs`). Cost and hang risk depend on the host; the first and last assert very little.
- `display/watch.rs:631` gives the Linux watcher 1 s to stop, while the Windows twin gives 5 s (`:717`). On a loaded machine the 1 s bound could flake (inference).
- `overlap_is_half_open_on_the_far_edges` in `display/mod.rs` tests `layout::Rect` through `Output`; move it to the geometry tests.
- The `Monitor` builder is repeated in `layout.rs`, `wallpaper_sink.rs`, `wallpaper/mod.rs`, `wallpaper/windows.rs` tests. One test helper in the platform crate would serve all.

## Not verified

- No build, test or timing was run. Compile time effects and test durations are inference.
- The visible effect of a deleted wallpaper file on each desktop, and whether any desktop or the portal keeps its own copy.
- `cover/linux/*` and `display/macos.rs` were skimmed, not reviewed line by line, as were `desktop/xfce.rs`, `wallpaper/linux/root_pixmap.rs` and most of `wallpaper/macos.rs`.
- Which `windows-sys` features core could drop was not checked item by item.

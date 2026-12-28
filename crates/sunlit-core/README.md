# sunlit-core

The headless heart of Sunlit Earth: the engine thread, the wgpu renderer, the scene model, and the configuration. No Slint, no window, no event loop. The main window is one optional client of this crate, not its owner, which is what makes every test below possible without a desktop.

What it asks of the operating system, the displays, the wallpaper, the user's folders, is in [sunlit-platform](../sunlit-platform/), whose modules it re-exports for the app.

The engine owns the GPU device and drives everything through injected boundaries: a `Clock` (so the soak test simulates two days in seconds), a `CloudSource` (so tests serve fixtures instead of hitting the network), and a `WallpaperSink` (so nothing touches the real desktop unless asked). Clients talk to it with `EngineCommand` and hear back through `EngineEvent`.

Layout: `src/engine/` is the thread and its schedule, `src/renderer/` the wgpu pipeline and offscreen render, `src/scene/` camera and sun position, `src/assets/` texture loading and the cloud pipeline, `shaders/` the WGSL. `src/params.rs` holds `SceneParams`, the single description of what to draw.

## Tests

```bash
cargo unit                 # unit tests and the logic targets, of every crate
cargo test --test engine   # real engine, real GPU, headless
cargo test --test soak     # mock clock, two simulated days
cargo test --test golden   # golden images, per-adapter references
```

The golden images are drawn on the software adapter where the platform has one (WARP, lavapipe). The other GPU tests assert invariants rather than exact pixels. See [docs/testing.md](../../docs/testing.md) for the full testing conventions and [docs/architecture.md](../../docs/architecture.md) for the architecture.

# sunlit-platform

What Sunlit Earth asks of the operating system and of the user's files. It knows nothing of the scene, the renderer or the engine, so it builds and is tested without a graphics stack.

- `src/display/`: the monitors and their layout, and the watcher that says when the layout moved.
- `src/wallpaper/`: the job a publish hands over, the sink that takes it, the setter of each system, and the files a publish leaves behind.
- `src/desktop/`: the Linux desktops and how each of them takes a wallpaper.
- `src/cover/`: whether another application covers the desktop.
- `src/user_state.rs`: where the user's files are, which only the app's `main` may ask for.
- `src/files.rs`, `src/image_file.rs`: putting a file in place whole, and writing a PNG or JPEG.
- `src/notify.rs`: the callback a background producer wakes its consumer with. `env_override` reads the `SUNLIT_EARTH_*` variables that carry a value.

[sunlit-core](../sunlit-core/) builds on this crate and re-exports the modules the app uses, so the app reaches them as `sunlit_core::display` and so on. In the core itself they are named `sunlit_platform::...`. Log lines from here carry the target `sunlit_platform::...`, which is what a `RUST_LOG` filter has to name.

Code for one system goes in `windows.rs`, `macos.rs`, and `linux.rs` or `linux/`. The module above holds the types and the decisions, which every system compiles and tests.

## Tests

```bash
cargo test -p sunlit-platform    # compiles neither wgpu nor naga
cargo unit                       # these and the unit tests of every other crate
```

See [docs/platforms.md](../../docs/platforms.md) for what each system does, and "User state" in [docs/testing.md](../../docs/testing.md) for how tests are kept away from the user's files.

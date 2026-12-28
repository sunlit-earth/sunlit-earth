# xtask review notes, 2026-12-28

Area: `crates/xtask`, tree cf0518a. About 40,300 lines: roughly 24,400 production and 15,800 in inline test modules, 713 `#[test]` attributes. Read in full: the production part of the 13 files over 1000 lines. The rest was skimmed or searched. Nothing was compiled or run. The 2026-09-04 review did not cover xtask beyond two remarks (the `e2e.rs` "well under a minute" comment and the e2e budget exceeding the job timeout), and both are fixed (`commands/e2e.rs:40-55`).

All paths below are relative to `crates/xtask/src`.

## Summary

Overall the crate is in good shape: processes go through one `Runner` trait, decisions are pure functions, errors are consistently `Result<_, String>` with actionable messages, and I found no panicking path of note in production code. The debt is size, a session layer that lives inside a CLI command file, and a lot of prose.

Ranked:

1. Bug: a failed e2e suite build swallows the compiler errors on the native and builder guest paths. S.
2. Bug: `--allow-expired-image` does not reach the builder guest that compiles the suite, so `e2e` on a Linux host for the Windows guest refuses anyway. S.
3. Move all large inline test modules into sibling files. No obstacle found. Takes about 15,000 lines out of the source files and alone brings most long files to or near 1000. M, mechanical.
4. Extract the VM session layer out of `commands/vm.rs` and the shared build and release items out of `commands/dist.rs`. This removes the `guest` to `commands` and `dist` to `bundle` cycles and fixes the two largest files. M to L.
5. Do not split xtask into more crates. It is not in the product's dependency graph. The one cheap compile win is that the workspace builds `resvg`/`usvg` twice (0.49 for Slint, 0.50 for xtask). S.
6. Decide whether `cargo xtask dist` still earns its size now that releases come from `release.yml`, at least its build cache. Maintainer decision, M to L to remove.
7. Smaller duplication, misattached doc comments, stale README. S each.

## Findings: bugs

### B1. Compiler diagnostics are lost when the suite build fails (S)

`build_args` asks for `--message-format=json` (`guest/artifacts.rs:173-184`), so rustc diagnostics go to stdout as JSON. `build_failure` (`guest/artifacts.rs:714-727`) exists to print them, and its doc says why. Only the WSL path calls it (`build_in_wsl`, about line 759). The native path captures stdout and returns only "building the e2e suite failed; the output above says why" (`guest/artifacts.rs:349-375`), with stderr alone inherited. The builder guest path redirects stdout to `cargo.json` (`guest_build_job`, line 432) and on a nonzero code says "its output is above" without reading that file (the `if code != 0` branch in `build_in_guest`, about line 612). Verified by reading; not reproduced by running. Fix: call `build_failure(&out.stdout, ..)` on the native path, and read `results/artifacts/cargo.json` through it on the guest path.

### B2. `--allow-expired-image` is ignored by the suite's builder guest (S)

`artifacts::build` takes no `allow_expired`. It calls `usable_builder`, which returns an error for any condition that `blocks_boot()`, `Expired` included (`guest/artifacts.rs:287-316`, `store/inventory.rs` `blocks_boot`), and `builder_session` boots with `false` hardcoded (`guest/artifacts.rs:545-552`). So on a Linux host, `e2e --target windows --allow-expired-image` fails at the build step, and `vm up windows --allow-expired-image` boots with no binaries (`commands/vm.rs:1504-1520`). `dist` passes the flag through correctly. The builder is a layer of the Windows image, so I infer the two normally expire together, which is exactly when the flag is used.

### B3. Minor inconsistencies worth fixing while there (S)

`store/windows_media.rs:818-832` `move_file` deletes a partial copy on failure; `commands/build_image.rs:756-772` `move_file` does not. One function should serve both.

`vm::boot` writes no state record until `create_from_golden` returns (`commands/vm.rs:650`). The Hyper-V create script is several statements (`provider/hyperv.rs:134-165`), so a failure after `New-VM` leaves a registered, powered-off VM that `vm status` cannot see. `build_hyperv.rs:589-601` handles the same window by writing the record first. The next boot's `destroy_script` cleans it up, so the impact is small.

### B4. Stale or misattached text (S)

- `crates/xtask/README.md` lists `vm destroy <t> [--purge]`, which does not exist (the commands are `vm down` and `vm purge`, `main.rs`). It also calls `commands/` "one thin module per subcommand", as does `commands/mod.rs:1-5`; `commands/` holds most of the crate's logic.
- Two doc blocks are glued onto the wrong item: `guest/artifacts.rs:480-487` (the `build_in_guest` doc sits on `write_worktree_archive`), `guest/artifacts.rs:662-673` (the `leave_stopped` doc sits on `left_stopped_line`), and `provider/qemu.rs` just above line 761 (the `fill_in_address` doc sits on `insist_line`).
- `commands/bundle.rs`, doc of `bundle_name` (about line 358): "this repository has no tags". Releases are tagged.
- `commands/dist.rs:380-383` and the `build_job` doc name `sunlit-core` and `sunlit-earth` as the two workspace crates; `sunlit-ui` exists too. The `sunlit-*` glob covers it, so behavior is fine.

## Long files

Production and test lines, with the proposed action. Test modules are all at the end of their file.

| File | Production | Tests | Action |
|---|---|---|---|
| `commands/vm.rs` | 1877 | 1330 | split |
| `commands/dist.rs` | 2111 | 1004 | split |
| `commands/bundle.rs` | 1451 | 834 | split |
| `provider/qemu.rs` | 998 | 1120 | tests out, optional split |
| `provider/hyperv.rs` | 1159 | 674 | tests out, split |
| `commands/build_hyperv.rs` | 1091 | 640 | tests out, keep whole |
| `commands/teardown.rs` | 687 | 709 | tests out, keep whole |
| `guest/artifacts.rs` | 922 | 452 | tests out, split |
| `store/windows_media.rs` | 832 | 442 | tests out, keep whole |
| `host/facts.rs` | 782 | 408 | tests out, keep whole |
| `commands/bake_licenses.rs` | 595 | 579 | tests out, keep whole |
| `commands/doctor.rs` | 608 | 564 | tests out, keep whole |
| `commands/build_image.rs` | 773 | 304 | tests out, keep whole |

### `commands/vm.rs` (M)

Six concerns: the session layer used by five other modules, boot request validation, xrandr and xinput screen placement, closing prose, stop/start, and the CLI verbs.

- `session/mod.rs`: 23-319 (timeouts, `Session`, run state cleanup, readiness lines, `after_failure`, help texts, `keep_command`), 320-467 (`check_image`, `check_no_other_vm`, `write_state`, `load_state`), 624-793 (`boot`, `adopt`, `resume` and its failure texts), 1134-1209 (`may_clear`, `clear_stale_state`), 1574-1629 (`hand_over`, `record_kept`).
- `session/request.rs`: 469-622 (`desktop_for`, `login_for`, `BootRequest`, `MAX_SCREENS`, `screens_for`).
- `session/screens.rs`: 921-1132 (`Screen`, the two shell commands, parsers, reports, `place_screens`).
- `session/explain.rs`: 1211-1480 (`Staging`, `Prepared`, `lifecycle_explainer`, the builder, console and guest notes).
- `commands/vm.rs` keeps 795-919 (stop, start and their lines) and 1482-1872 (up, ssh, view, status, down, purge, smoke): about 550 lines.

Visibility: `place_screens`, `record_kept` and the private help functions need `pub(super)`; the rest is already `pub` inside a binary crate.

### `commands/dist.rs` (M)

- `release/record.rs`: 1025-1144 (`BuildInfo`, `BundleInfo`, `Builder`, `HostedInfo`, `BuilderInfo`), `GitFacts` and `git_facts` (192-240), `dist_dir`.
- `release/verify.rs`: the smoke constants (134-159), `exe_name` (184), `render_difference`, `grid_refusal`, `png_size` (810-872), `read_render` (2004-2024). `bundle` uses all of these, which is half of the `dist`/`bundle` cycle.
- `commands/dist/build_job.rs`: 255-709 (source archive, toolchain probe, cache constants, `CacheJob`, `build_job`).
- `commands/dist/verify_job.rs`: 711-808 and 1822-2002.
- `commands/dist/linkage.rs`: 160-181 and 874-1023.
- `commands/dist/cache_plan.rs`: 1459-1625 (`cache_facts`, `plan_cache`, `pull_cache`).
- `commands/dist/mod.rs` keeps options, `keeps_guest`, `run`, `one_target`, `build_in_builder`, `publish`: about 700 lines.

Long functions: `build_job` 455-709 (254 lines, two unrelated scripts in one `match`, split into `linux_build_job` and `windows_build_job`), `build_in_builder` 1634-1809, `one_target` 1200-1370, `verify_in_desktop` 1833-1993.

### `commands/bundle.rs` (M)

- `release/platform.rs`: 46-206 (`Platform`, `Arch`, binary header parsing).
- `commands/bundle/layout.rs`: 208-600 (names, `Package`, `Format`, `Item`, `layout`, `app_layout`, version).
- `commands/bundle/archive.rs`: 602-900 and 1150-1248 (assemble, write, read back, walk, verify, codesign and ditto, unpack).
- `commands/bundle/mod.rs`: 902-1148 and 1250-1451 (summary, the `bundle` command, verification, record).

`installer.rs` and `manifests.rs` import the naming half, so `layout.rs` items stay `pub(crate)`.

### Providers

`provider/hyperv.rs` (M): `hyperv/console.rs` (36-132 and 166-294), `hyperv/vmconnect.rs` (346-509), `hyperv/dhcp.rs` (624-707), `hyperv/scripts.rs` (134-164, 296-344, 511-622), `hyperv/mod.rs` keeps 709-1159. `build_hyperv` imports several of the scripts, so they stay `pub`.

`provider/qemu.rs` (S after tests): 998 lines of production is borderline. If split, `qemu/launch.rs` takes 187-548 (device choices, `Launch`) with the `template_agreement` tests, and `qemu/ports.rs` takes 23-118 and 761-813.

### Others

`guest/artifacts.rs` (S): `guest/textures.rs` takes 37-171; `guest/build.rs` takes 173-829 (builder matrix, WSL and builder guest builds); `guest/artifacts.rs` keeps `HostArtifacts`, `GuestPaths`, `stage`.

`build_hyperv.rs`, `teardown.rs`, `windows_media.rs`, `facts.rs`, `doctor.rs`, `bake_licenses.rs`, `build_image.rs` each hold one concern and should stay whole once tests are out.

## Inline tests

Move every `mod tests` above roughly 200 lines to `<name>/tests.rs` through `#[cfg(test)] mod tests;`. That covers all files in the table plus `guest/handover.rs` (473 lines), `store/inventory.rs` (406), `runner.rs` (379), `commands/e2e.rs` (375), `guest/job.rs` (369), `commands/status.rs` (348), `commands/setup.rs` (329).

No obstacle found: child modules keep private access, I found no test that reads an xtask source file by path, and `main.rs`'s usage line test reads `CLAUDE.md` and `docs/vm-setup.md`. Extra modules to move the same way: `qemu.rs:1949` `template_agreement`, `runner.rs:540-697` `fake` (to `runner/fake.rs`) and `windows_boundary_tests` (line 895), `cargo_json.rs` `diagnostic_tests`. `qmp.rs` and `inventory.rs` also have a second `cfg(test)` item. M in total, no behavior change.

Cross-crate hazard for the rest of the review: `guest/artifacts.rs:1244-1270` reads `crates/sunlit-app/src/startup.rs` as text and looks for `fn resolve_textures(`, and `guest/artifacts.rs:330-335` and `bake_stars.rs:290-295` use fixture paths in `sunlit-app` and `sunlit-core`. Moving `resolve_textures` during an app refactor fails this xtask test.

## Dependencies

### On other workspace crates

None in `Cargo.toml`. The coupling that replaces it: `cube_names.rs` compiled in by `#[path]` (`guest/artifacts.rs:90`), `TEXTURE_FILES` duplicated from the app and pinned by the source-reading test above, the blank-is-unset rule duplicated (`util.rs:74-83`), and the star record format written here and read by core, pinned by a committed fixture. This is cheap and worth keeping: depending on `sunlit-core` would put wgpu and the renderer in front of every `cargo xtask`, including the release runners.

### Internal cycles

- `guest` to `commands`: `guest/artifacts.rs:16` (`vm::Session`), 415 (`dist::GUEST_TARGET_DIR`), 416 (`build_layer::LIBCLANG_DIR`), 494 (`dist::archive_path`), 530-551 (`vm::load_state`, `adopt`, `resume`, `boot`), 586-609 (`dist::toolchain_probe`, `TOOLCHAIN_MARKER`, `missing_toolchain`, `guest_archive`, `BUILD_TIMEOUT`), 692 (`vm::write_state`); `guest/handover.rs:24` (`e2e::WINDOWS_SLINT_BACKEND`). And `commands/vm.rs` calls back into `guest::artifacts` and `guest::handover`.
- `provider` to `commands`: `provider/qemu.rs:715` (`build_image::accelerator_for`).
- `dist` and `bundle`: `dist.rs:30` against `bundle.rs:29-32`.
- `provider` and `guest`: `provider/mod.rs:19` and `qemu.rs:10` use `guest::ssh`, and `guest` uses `Provider`. `ssh.rs` is transport and could sit at the top level.

Breaking them: the `session/` module above (placed beside `provider`, not under `commands`); a `guest/builder.rs` for the builder guest constants, probe and archive path; `accelerator_for` into `provider`; `WINDOWS_SLINT_BACKEND` into `guest`; a `release/` module for record, platform and render comparison. M to L, all moves.

### Third-party dependencies used by one part only

| Crate | Only user |
|---|---|
| `resvg`, `ico`, `icns` | `bake_icon` |
| `csv` | `bake_stars` |
| `zip`, `tar`, `flate2` | `bundle` |
| `sha2` | `manifests` |
| `crc32fast` | `store/hash` |
| `dirs` | `store` |
| `image` | `bake_icon`, and `dist::render_difference` |
| `windows-sys` | `teardown::confirm` |

### Should it be split into crates?

No. `cargo app` and the release build never compile xtask, so a split cannot speed the app's build. Its dependencies matter in two places: a plain `cargo build`, `cargo test` or `clippy` at the root, and the release runners, where `docs/testing.md:214` records 46 to 74 s (137 s on Intel macOS) for the bundle step including the xtask compile and both verification renders. A split into VM, release and bake crates would add manifests and shared-type plumbing for a small part of that, and `bundle` needs constants from `bake_icon` and `bake_licenses` anyway (`bundle.rs:33`).

The cheap item: `Cargo.lock` holds `resvg` 0.49 (Slint's three `i-slint-*` crates) and 0.50 (xtask alone), with `usvg` doubled the same way. Setting the workspace to `resvg = "0.49"` compiles each once. Verified in the lockfile; the time saved is inference and unmeasured, and the icon bake comparison test would show whether output changes. S.

## Other findings

### More elaborate than a development tool needs

These are judgments, not defects.

- `dist`'s build cache: `store/cache.rs`, `plan_cache` and `pull_cache`, the restore and pack clauses that make up much of `build_job`, the fingerprint deletion that keeps a warm build honest, `--no-cache`, and `purge --cache`. `docs/releasing.md` does not mention xtask at all, and `docs/testing.md:201` says `dist` built release artifacts only until `release.yml` took over. If `dist` is now occasional, dropping the cache removes several hundred lines of the most intricate shell in the crate; dropping `dist` entirely would remove more, at the cost of the local clean-VM linkage and runs-elsewhere check. M.
- Console comfort: `vmconnect` settings XML generation and cleanup (`hyperv.rs:346-509`), resolution fitting (36-132), and the multi-screen placement and pointer mapping (`vm.rs:921-1132`). Keep unless unused.
- Prose: about 6,000 of 24,400 production lines are comments (25%). 82 comment lines cite plan decisions, departures or deviations, and about 30 more narrate history ("used to", "this walked into"), against the user's comment rule. Doc comments such as `qemu.rs:208-247` and `285-320` are measurement logs that belong in `docs/vm-internals.md`. M, a pass per module, best done while splitting.
- Long user-facing strings with tests that assert on their wording: 830 `contains("` lines in test modules, 139 in `vm.rs`. Each rewording of a help text is a test edit. Keep assertions for command names the text tells a person to type, drop those on phrasing. M.

### Duplication (S each)

- `run_script` three times: `build_hyperv.rs:410`, `hyperv.rs:724`, `windows_media.rs:755`.
- `shell_quote` twice, identical: `guest/artifacts.rs:235`, `commands/setup.rs:474`.
- `move_file` twice (B3), `file_name` twice (`dist.rs:2071`, `artifacts.rs:811`), `exe_name` twice (`dist.rs:184`, `bundle.rs:592`).
- Read a render and check its PNG size twice: `dist.rs:2009` and the `read` closure in `bundle.rs` `render_comparison` (about line 1355).

### Long functions

Besides those in `dist.rs`: `main` (`main.rs:286`, the size is its match arms), `teardown::plan` (`teardown.rs:284-430`), `watch_install` (`build_hyperv.rs:732-860`).

## Tests

No runtime concern found. The 2026-09-04 review measured 604 xtask unit tests in 2.2 s; there are now 713 attributes, not re-measured. Polling loops take injected durations in the tests I looked at (`Duration::ZERO` or milliseconds for `watch_install`, `init_plugins`, `wait_ssh`, `job`).

- Fixed temporary directory names without the process id, for example `teardown.rs:1381`, `bundle.rs:1519-1520`, `cache.rs:424`, `dist.rs:2612`, `qmp.rs:483`, and about 20 more. `installer.rs:835` and `manifests.rs:470` add the pid. The project uses `.worktrees/`, so two `cargo test` runs at once would share and delete each other's directories. Inferred flakiness, not observed. A shared `scratch(name)` helper would fix it and remove the repetition. S.
- Store fixtures are rebuilt per file (`fn store()` in `build_image.rs`, `setup.rs`, `teardown.rs`). One test support module would do. S.
- Tests that spawn processes: the script syntax checks (`powershell`, `bash`) and `the_committed_bake_matches_a_fresh_one` in `bake_licenses`, which runs `cargo metadata` and three `cargo tree`. I expect these to dominate the crate's test time (inference). They are worth keeping.

## Not verified

- Nothing was compiled or run; B1 and B2 come from reading.
- Not read in full: `installer.rs`, `manifests.rs`, `setup.rs`, `status.rs`, `e2e.rs`, `build_layer.rs`, `build_watch.rs`, `runner.rs`, `guest/handover.rs`, `guest/job.rs`, `guest/ssh.rs`, `store/inventory.rs`, `store/state.rs`, `store/cache.rs`, `store/manifest.rs`, the bakes for icon and stars. There may be findings there.
- Test modules were sampled, not audited for redundancy.
- Line ranges for the splits are from item start lines, so doc comments at the edges need care when cutting.
- Whether `dist` is still used in practice.

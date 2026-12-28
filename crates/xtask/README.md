# xtask

Developer tooling, invoked as `cargo xtask` through the alias in `.cargo/config.toml`. Not part of the shipped application. Its main job is running the desktop e2e suite in local virtual machines, so the suite stops taking over the developer's desktop: host preparation, golden image builds with Packer, and the VM lifecycle over Hyper-V and QEMU. It also builds and packages releases (`dist`, `bundle`, `installer`, `manifests`), regenerates committed assets (`bake`) and clears old build artifacts (`sweep`).

```bash
cargo xtask vm doctor              # can this host run the VM suite? read-only
cargo xtask vm setup               # the one command that changes the host
cargo xtask vm build-image <t>     # golden image via Packer
cargo xtask e2e --target <t>       # the suite: host, windows, or linux
cargo xtask vm status              # what exists and what it costs on disk
cargo xtask vm down <t>            # end the guest, keep the image
cargo xtask vm purge <t>           # delete the image as well
```

`docs/vm-setup.md` is the human guide; `docs/plans/2026-08-19-phase3-vm-orchestration-plan.md` is the design.

The sources are grouped by domain: `commands/` (the subcommands), `session/` (a guest from boot to hand-over), `release/` (what `dist` and `bundle` share), `host/` (what this machine offers), `store/` (the image store, manifests, and expiry), `provider/` (the hypervisor boundary and the target matrix), `guest/` (artifacts, job scripts, and ssh plumbing). Three rules shape all of it: every process interaction goes through `runner::Runner`, nothing below `commands/` imports from it, and every decision is a pure function over data, so `cargo test --bin xtask` exercises the logic against fabricated hosts with no hypervisor, no elevation, and no VM.

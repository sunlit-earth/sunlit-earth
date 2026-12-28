//! The source archive a release build is made from, and the job that builds it
//! inside the builder guest.

use std::path::Path;

use crate::commands::bundle::layout::exe_name;
use crate::guest::builder::{GUEST_TARGET_DIR, LIBCLANG_DIR};
use crate::guest::toolchain::Toolchain;
use crate::provider::target::Target;
use crate::runner::{Cmd, Runner};

/// The source archive: the committed tree without the texture assets.
///
/// `textures/**` is Git LFS, so an archive of it carries pointer files rather
/// than images, and nothing in the build reads them: what `include_bytes!` pulls
/// in is the star catalog, the icon rasters and the shaders, all of which are in
/// here. `--prefix=src/` is what makes the extraction one directory rather than
/// a tree loose in the guest root.
pub fn archive_args(output: &Path) -> Vec<String> {
    vec![
        "archive".to_owned(),
        "--format=tar".to_owned(),
        format!("--output={}", output.display()),
        "--prefix=src/".to_owned(),
        "HEAD".to_owned(),
        ":!textures".to_owned(),
    ]
}

/// Write the archive, and answer how large it is.
pub fn write_archive(runner: &dyn Runner, repo: &Path, output: &Path) -> Result<u64, String> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let _ = std::fs::remove_file(output);
    let cmd = Cmd::new("git").args(archive_args(output)).cwd(repo);
    let out = runner
        .capture(&cmd)
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.success() {
        return Err(format!("git archive failed: {}", out.stderr.trim()));
    }
    std::fs::metadata(output)
        .map(|meta| meta.len())
        .map_err(|e| format!("git archive wrote no {}: {e}", output.display()))
}

/// The build job.
///
/// Every path is absolute and nothing depends on `PATH`, which is the rule the
/// guest job scripts already follow: the job runs from a scheduled task on
/// Windows and a detached session on Linux, and neither inherits a shell anybody
/// configured. `rustup toolchain install` runs explicitly rather than relying on
/// rustup installing a missing toolchain by itself, which 1.28.0 removed and
/// 1.28.1 restored behind a variable; it is a no-op when the image already
/// carries the channel.
///
/// The last two steps are what make the release claims checkable on the host:
/// the toolchain that built it, and the binary's own imports as the builder's
/// tools report them.
pub fn build_job(target: Target, pinned: &Toolchain) -> String {
    let channel = &pinned.channel;
    match target {
        Target::Linux => {
            let root = crate::provider::GUEST_ROOT_LINUX;
            let exe = exe_name(target.into());
            format!(
                "#!/usr/bin/env bash\n\
                 set -euo pipefail\n\
                 root={root}\n\
                 export CARGO_NET_RETRY=5\n\
                 export CARGO_TERM_COLOR=never\n\
                 export CARGO_TARGET_DIR=\"$root/{GUEST_TARGET_DIR}\"\n\
                 cargo=\"$HOME/.cargo/bin/cargo\"\n\
                 rustc=\"$HOME/.cargo/bin/rustc\"\n\
                 rustup=\"$HOME/.cargo/bin/rustup\"\n\
                 \"$rustup\" toolchain install {channel} --profile minimal\n\
                 rm -rf \"$root/src\"\n\
                 tar -xmf \"$root/src.tar\" -C \"$root\"\n\
                 cd \"$root/src\"\n\
                 \"$cargo\" \"+{channel}\" build --release --locked -p sunlit-earth\n\
                 exe=\"$CARGO_TARGET_DIR/release/{exe}\"\n\
                 cp \"$exe\" \"$SUNLIT_E2E_ARTIFACTS/{exe}\"\n\
                 {{\n  \
                   \"$rustc\" \"+{channel}\" -vV\n  \
                   \"$cargo\" \"+{channel}\" -V\n\
                 }} > \"$SUNLIT_E2E_ARTIFACTS/toolchain.txt\"\n\
                 {{\n  \
                   echo '== readelf -d'\n  \
                   readelf -d \"$exe\"\n  \
                   echo '== objdump -T'\n  \
                   objdump -T \"$exe\"\n\
                 }} > \"$SUNLIT_E2E_ARTIFACTS/deps.txt\"\n\
                 ls -l \"$SUNLIT_E2E_ARTIFACTS\"\n"
            )
        }
        Target::Windows => {
            let root = crate::provider::GUEST_ROOT_WINDOWS;
            let exe = exe_name(target.into());
            let libclang = LIBCLANG_DIR;
            format!(
                "@echo off\r\n\
                 set ROOT={root}\r\n\
                 set CARGO_NET_RETRY=5\r\n\
                 set CARGO_TERM_COLOR=never\r\n\
                 set LIBCLANG_PATH={libclang}\r\n\
                 set CARGO_TARGET_DIR=%ROOT%\\{GUEST_TARGET_DIR}\r\n\
                 set CARGO=%USERPROFILE%\\.cargo\\bin\\cargo.exe\r\n\
                 set RUSTC=%USERPROFILE%\\.cargo\\bin\\rustc.exe\r\n\
                 set RUSTUP=%USERPROFILE%\\.cargo\\bin\\rustup.exe\r\n\
                 \"%RUSTUP%\" toolchain install {channel} --profile minimal || exit /b 1\r\n\
                 if exist \"%ROOT%\\src\" rmdir /s /q \"%ROOT%\\src\"\r\n\
                 tar.exe -xmf \"%ROOT%\\src.tar\" -C \"%ROOT%\" || exit /b 1\r\n\
                 cd /d \"%ROOT%\\src\" || exit /b 1\r\n\
                 \"%CARGO%\" +{channel} build --release --locked -p sunlit-earth || exit /b 1\r\n\
                 set EXE=%CARGO_TARGET_DIR%\\release\\{exe}\r\n\
                 copy /y \"%EXE%\" \"%SUNLIT_E2E_ARTIFACTS%\\{exe}\" || exit /b 1\r\n\
                 \"%RUSTC%\" +{channel} -vV > \"%SUNLIT_E2E_ARTIFACTS%\\toolchain.txt\"\r\n\
                 \"%CARGO%\" +{channel} -V >> \"%SUNLIT_E2E_ARTIFACTS%\\toolchain.txt\"\r\n\
                 set VSWHERE=%ProgramFiles(x86)%\\Microsoft Visual Studio\\Installer\\vswhere.exe\r\n\
                 set DUMPBIN=\r\n\
                 for /f \"usebackq delims=\" %%i in (`\"%VSWHERE%\" -latest -products * \
                 -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 \
                 -find **\\Hostx64\\x64\\dumpbin.exe`) do set DUMPBIN=%%i\r\n\
                 if not defined DUMPBIN echo no dumpbin found & exit /b 1\r\n\
                 \"%DUMPBIN%\" /dependents \"%SUNLIT_E2E_ARTIFACTS%\\{exe}\" \
                 > \"%SUNLIT_E2E_ARTIFACTS%\\deps.txt\" || exit /b 1\r\n\
                 dir \"%SUNLIT_E2E_ARTIFACTS%\"\r\n\
                 exit /b 0\r\n"
            )
        }
    }
}

#[cfg(test)]
mod tests;

//! The one place the real runner is exercised against a real process.
//!
//! Every Windows host fact arrives through `powershell -Command -`, and the
//! failure mode this pins is silent: a script that dies on its first
//! statement produces no output and exit code 0, which reads as an empty
//! document rather than as an error.

use super::{RealRunner, Runner, powershell};

#[test]
fn a_powershell_script_on_stdin_produces_output_here() {
    let out = RealRunner
        .capture(&powershell("Write-Output 'xtask-probe-ok'"))
        .expect("powershell.exe runs");
    assert!(
        out.stdout.contains("xtask-probe-ok"),
        "code={:?} stdout={:?} stderr={:?}",
        out.code,
        out.stdout,
        out.stderr
    );
}

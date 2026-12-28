//! The `SIGNAL:` lines on stdout, which the e2e suite and IPC clients wait for.

use std::io::Write;

pub(crate) fn signal(name: &str) {
    let msg = format!("SIGNAL:{name}\n");
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(msg.as_bytes());
    let _ = lock.flush();
}

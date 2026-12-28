//! Reaching a guest: the OpenSSH client, driven as a process.
//!
//! Both providers use the same client and the same options, so the argument
//! lists live here rather than in either of them. They are built by pure
//! functions, which is the only way to check them without a running VM.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::runner::{Cmd, CommandOutput, Runner};
use crate::store::state::RunState;

/// How often to retry while waiting.
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Where a guest is and how to authenticate to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    pub user: String,
    pub host: String,
    pub port: u16,
    pub key: PathBuf,
}

impl SshTarget {
    pub fn from_state(state: &RunState, key: impl Into<PathBuf>) -> Self {
        Self {
            user: state.ssh_user.clone(),
            host: state.ssh_host.clone(),
            port: state.ssh_port,
            key: key.into(),
        }
    }

    pub fn destination(&self) -> String {
        format!("{}@{}", self.user, self.host)
    }
}

/// Where the host keys these connections collect are kept: beside the key pair
/// the guests trust, inside the image store.
///
/// Not the null device, which cannot be named portably from here. `NUL` is the
/// null device to Windows' own OpenSSH client and an ordinary file name to the
/// MSYS2 build that ships with Git for Windows, which is what `ssh` resolves to
/// on a Windows host as often as not; that client took
/// `UserKnownHostsFile=NUL` literally and left a file called `NUL` in whatever
/// directory the xtask was run from, which is the repository root, and one that
/// `cmd` cannot delete without the `\\?\` prefix. `/dev/null` has the mirror
/// problem on the other client.
///
/// A real file in the store is a path both clients understand, and it keeps the
/// property the option is there for: the developer's own `~/.ssh/known_hosts` is
/// never written to.
///
/// `UserKnownHostsFile=none`, which reads as the obvious way to want none of
/// this, is not an option either: OpenSSH needs somewhere to record the key of a
/// host it has not seen, and with no user file to record it in the connection
/// fails outright. Measured on OpenSSH 9.6p1 against a running guest, with
/// `StrictHostKeyChecking=no` set: `Host key verification failed.`, after
/// loading the two global files and finding neither.
///
/// `ssh` does read it, which is worth being clear about.
/// `StrictHostKeyChecking=no` accepts a key it has never seen without asking,
/// and says nothing about a key it has seen *change*: that still prints the
/// remote-host-identification-changed warning, on every connection, while
/// public-key authentication carries on working. A guest's host keys are
/// generated during the image build and live on the golden disk, so every
/// throwaway overlay of one image answers with the same key. What that key is
/// not is stable: the Linux image ships without host keys and generates a set on
/// every first boot, a rebuild changes the Windows image's, and under QEMU both
/// guests answer on the same loopback port, so an entry either one leaves is
/// wrong for the next guest at that address. So [`forget_host_keys`] empties the
/// file, and every boot of a guest calls it: the entries come back on the next
/// connection for free, and a file that starts every boot empty has nothing in
/// it to warn about.
pub fn known_hosts(key: &Path) -> PathBuf {
    key.with_file_name("known_hosts")
}

/// Forget every host key these connections have collected.
///
/// The file is the xtask's own and holds nothing but these guests, so clearing
/// all of it rather than one entry is deliberate: it is one file, the entries
/// come back on the next connection, and the alternative is parsing a
/// known-hosts file to find the entries for an address that two images share.
///
/// A missing file is the ordinary case and not a problem to report. Anything
/// else is, because the noise it leaves behind is exactly what this removes.
pub fn forget_host_keys(store: &crate::store::Store) {
    let path = known_hosts(&store.ssh_key());
    if let Err(e) = std::fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        println!("warning: cannot clear {} ({e})", path.display());
    }
}

/// The known-hosts path as the option value `ssh` parses.
///
/// `UserKnownHostsFile` takes a whitespace-separated list of files, so a store
/// under a directory with a space in its name would otherwise arrive as two
/// paths, neither of them real. `ssh` accepts a double-quoted argument for
/// exactly this, and the quotes are added only when they are needed so that the
/// ordinary case is the plain path it looks like.
pub fn known_hosts_option(key: &Path) -> String {
    let path = known_hosts(key);
    let path = path.to_string_lossy();
    if path.contains(' ') {
        format!("UserKnownHostsFile=\"{path}\"")
    } else {
        format!("UserKnownHostsFile={path}")
    }
}

/// The options every connection uses.
///
/// Host-key checking is off and the known-hosts file is one of the xtask's own
/// because every run boots a fresh overlay whose host keys are generated on
/// first boot: the same address legitimately has a different key every time, so
/// a known-hosts entry would be a guaranteed false alarm rather than a
/// protection. The guest is reachable only from this host's loopback.
pub fn common_options(key: &Path) -> Vec<String> {
    vec![
        "-o".to_owned(),
        "StrictHostKeyChecking=no".to_owned(),
        "-o".to_owned(),
        known_hosts_option(key),
        // Never fall back to a password or a passphrase prompt: a hung
        // orchestrator waiting on invisible input is the worst failure here.
        "-o".to_owned(),
        "BatchMode=yes".to_owned(),
        "-o".to_owned(),
        "IdentitiesOnly=yes".to_owned(),
        "-o".to_owned(),
        "ConnectTimeout=10".to_owned(),
        "-o".to_owned(),
        "LogLevel=ERROR".to_owned(),
        "-i".to_owned(),
        key.to_string_lossy().into_owned(),
    ]
}

/// `ssh [options] -p port user@host [command]`.
pub fn ssh_command(target: &SshTarget, remote: Option<&str>) -> Cmd {
    let mut args = common_options(&target.key);
    args.push("-p".to_owned());
    args.push(target.port.to_string());
    args.push(target.destination());
    if let Some(command) = remote {
        args.push(command.to_owned());
    }
    Cmd::new("ssh").args(args)
}

/// Normalize a remote path for `scp`.
///
/// The remote half of an `scp` argument is handled by a shell on the far side,
/// and on a Windows guest that shell is `cmd.exe`. Backslashes survive some
/// paths through it and not others. Windows accepts forward slashes in a path
/// everywhere it accepts backslashes, and a Linux guest path has no
/// backslashes to convert, so this is safe in both directions and removes the
/// question. Paths that go into a command the guest runs keep their native
/// separators; only the `scp` argument is converted.
pub fn scp_remote_path(remote: &str) -> String {
    remote.replace('\\', "/")
}

/// `scp [options] -P port <local> user@host:<remote>`.
///
/// `scp` spells the port `-P` where `ssh` spells it `-p`, which is the kind of
/// detail a unit test is for.
pub fn scp_to_command(target: &SshTarget, local: &Path, remote: &str) -> Cmd {
    let mut args = common_options(&target.key);
    args.push("-P".to_owned());
    args.push(target.port.to_string());
    args.push("-r".to_owned());
    args.push(local.to_string_lossy().into_owned());
    args.push(format!(
        "{}:{}",
        target.destination(),
        scp_remote_path(remote)
    ));
    Cmd::new("scp").args(args)
}

/// `scp [options] -P port user@host:<remote> <local>`.
pub fn scp_from_command(target: &SshTarget, remote: &str, local: &Path) -> Cmd {
    let mut args = common_options(&target.key);
    args.push("-P".to_owned());
    args.push(target.port.to_string());
    args.push("-r".to_owned());
    args.push(format!(
        "{}:{}",
        target.destination(),
        scp_remote_path(remote)
    ));
    args.push(local.to_string_lossy().into_owned());
    Cmd::new("scp").args(args)
}

/// Run one command in the guest.
pub fn exec(
    runner: &dyn Runner,
    target: &SshTarget,
    command: &str,
) -> Result<CommandOutput, String> {
    runner
        .capture(&ssh_command(target, Some(command)))
        .map_err(|e| format!("cannot run ssh: {e}"))
}

/// What the readiness probe asks the guest to say back.
pub const READY_MARKER: &str = "sunlit-e2e-ssh-ready";

/// One readiness probe: can the guest run a command right now?
///
/// A real command rather than a port check: an SSH server that accepts
/// connections before the account is usable is a real state, and a successful
/// `echo` is the first moment the guest can actually do anything.
///
/// The error carries the reason so a caller that gives up can say what the last
/// attempt looked like, which is the difference between "refused" and "timed
/// out" and between either of those and a rejected key.
pub fn probe_ready(runner: &dyn Runner, target: &SshTarget) -> Result<(), String> {
    match exec(runner, target, &format!("echo {READY_MARKER}")) {
        Ok(out) if out.stdout.contains(READY_MARKER) => Ok(()),
        Ok(out) => Err(format!("exit {:?}: {}", out.code, out.stderr.trim())),
        Err(e) => Err(e),
    }
}

/// Block until the guest answers, or give up.
///
/// `dead` is consulted after every failed probe, and a `Some` from it ends the
/// wait at once: a guest whose process has already exited turns the rest of
/// the timeout into dead time, and its reason is better told the moment it is
/// known. Asked only after a failure, so a guest that answers is never
/// second-guessed by a stale process table.
pub fn wait_ready(
    runner: &dyn Runner,
    target: &SshTarget,
    timeout: Duration,
    poll: Duration,
    dead: &dyn Fn() -> Option<String>,
) -> Result<Duration, String> {
    let start = Instant::now();
    let mut last;
    loop {
        match probe_ready(runner, target) {
            Ok(()) => return Ok(start.elapsed()),
            Err(e) => last = e,
        }
        if let Some(reason) = dead() {
            return Err(format!("the guest is not coming up: {reason}"));
        }
        if start.elapsed() >= timeout {
            return Err(format!(
                "the guest did not answer on {}:{} within {:.0}s; last attempt: {last}",
                target.host,
                target.port,
                timeout.as_secs_f64()
            ));
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests;

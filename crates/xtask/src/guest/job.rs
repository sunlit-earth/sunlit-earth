//! The job protocol, host side.
//!
//! Plan decision 6: the orchestrator drops a job into the guest, fires the
//! runner that the golden image already carries, and polls for `exit_code.txt`.
//! The file appearing is the end of the run; its contents are the result.
//!
//! Firing and waiting are separate on purpose. On Windows the job has to run in
//! the console session, which means a scheduled task rather than the SSH
//! session, so there is no process for SSH to wait on. Doing the same on Linux
//! keeps one protocol instead of two, and it means a dropped connection during
//! a twenty-minute suite costs nothing.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::provider::Provider;
use crate::provider::target::Target;
use crate::store::state::RunState;

/// How often to ask the guest whether the job has finished.
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// The job script's name inside the guest.
pub fn job_file(target: Target) -> &'static str {
    match target {
        Target::Windows => "job.cmd",
        Target::Linux => "job.sh",
    }
}

/// Where the job script is copied to.
pub fn job_destination(target: Target) -> String {
    match target {
        Target::Windows => format!(r"{}\job.cmd", crate::provider::GUEST_ROOT_WINDOWS),
        Target::Linux => format!("{}/job.sh", crate::provider::GUEST_ROOT_LINUX),
    }
}

/// The command that starts the job and returns immediately.
///
/// On Windows this is the pre-registered scheduled task from the golden image,
/// which is the only way to reach the interactive desktop: a process started
/// over SSH lands in a non-interactive session where no window can appear. On
/// Linux the runner is detached from the SSH session so that closing the
/// connection does not take the job with it.
pub fn launch_command(target: Target) -> &'static str {
    match target {
        Target::Windows => r"schtasks /run /tn sunlit-e2e-job",
        Target::Linux => {
            "nohup setsid /usr/local/bin/sunlit-e2e-run-job </dev/null >/dev/null 2>&1 & echo started"
        }
    }
}

/// The command that reads the exit-code file, printing nothing if it is absent.
pub fn exit_code_command(target: Target) -> String {
    match target {
        Target::Windows => {
            // The Windows OpenSSH default shell is cmd.exe, and the golden
            // image leaves it that way.
            format!(
                r"if exist {0}\results\exit_code.txt type {0}\results\exit_code.txt",
                crate::provider::GUEST_ROOT_WINDOWS
            )
        }
        Target::Linux => format!(
            "cat {}/results/exit_code.txt 2>/dev/null || true",
            crate::provider::GUEST_ROOT_LINUX
        ),
    }
}

/// The command that reports whether the desktop session exists yet.
pub fn session_ready_command(target: Target) -> String {
    match target {
        Target::Windows => format!(
            r"if exist {}\ready echo SUNLIT_SESSION_READY",
            crate::provider::GUEST_ROOT_WINDOWS
        ),
        Target::Linux => format!(
            "test -f {}/ready && echo SUNLIT_SESSION_READY || true",
            crate::provider::GUEST_ROOT_LINUX
        ),
    }
}

/// The marker the session-ready probe looks for.
pub const SESSION_READY_MARKER: &str = "SUNLIT_SESSION_READY";

/// The command that prints the whole of the job's output so far.
///
/// `type` on Windows and `cat` on Linux, both of which read a file the job's own
/// shell still holds open for writing. A job worth watching is one that runs for
/// tens of minutes with nothing else to say for itself, which is what a release
/// build is; the e2e suite finishes in under a minute and its log is printed
/// once at the end.
pub fn output_log_command(target: Target) -> String {
    match target {
        Target::Windows => format!(
            r"if exist {0}\results\output.log type {0}\results\output.log",
            crate::provider::GUEST_ROOT_WINDOWS
        ),
        Target::Linux => format!(
            "cat {}/results/output.log 2>/dev/null || true",
            crate::provider::GUEST_ROOT_LINUX
        ),
    }
}

/// How much of the job's log has been printed already.
///
/// The guest is asked for the whole log every poll and this decides what of it
/// is new, because there is no `tail -c +N` that works the same in `cmd.exe`.
/// Tracked in characters rather than lines so that a line the guest is still
/// writing is not printed twice.
#[derive(Debug, Clone, Default)]
pub struct OutputTail {
    printed: usize,
}

impl OutputTail {
    pub fn new() -> Self {
        Self::default()
    }

    /// The part of `log` that has not been printed yet, and nothing when there
    /// is none.
    ///
    /// A log that is shorter than what was already printed is a guest that
    /// started the job again, which the runner does by removing the results
    /// directory first. That reads as a fresh log rather than as nothing new.
    ///
    /// The log arrives decoded from whatever bytes the guest had written when
    /// the poll read the file, so a multi-byte character caught half-written
    /// comes back as one three-byte replacement character and turns into itself
    /// a poll later. That moves every byte after it, which is why an index into
    /// the previous decode is not trusted here: what the last poll ended in is
    /// held back rather than printed, and clamping to a character boundary keeps
    /// a stale index from landing inside a character and panicking.
    pub fn absorb<'a>(&mut self, log: &'a str) -> Option<&'a str> {
        if log.len() < self.printed {
            self.printed = 0;
        }
        while self.printed > 0 && !log.is_char_boundary(self.printed) {
            self.printed -= 1;
        }
        let fresh = &log[self.printed..];
        // A trailing replacement character is a character the guest is still
        // writing, so it waits for the poll that has the whole of it.
        let fresh = fresh.trim_end_matches(char::REPLACEMENT_CHARACTER);
        if fresh.is_empty() {
            return None;
        }
        self.printed += fresh.len();
        Some(fresh)
    }
}

/// Read an exit-code file's contents.
///
/// Absent or still empty reads as "not finished"; anything else has to parse,
/// because a file with garbage in it is a broken guest rather than a pass.
pub fn parse_exit_code(text: &str) -> Result<Option<i32>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .parse::<i32>()
        .map(Some)
        .map_err(|_| format!("the guest wrote an unreadable exit code: {trimmed:?}"))
}

/// Wait for the desktop session to exist.
pub fn wait_for_session(
    provider: &dyn Provider,
    state: &RunState,
    target: Target,
    timeout: Duration,
) -> Result<Duration, String> {
    let command = session_ready_command(target);
    let start = Instant::now();
    loop {
        if let Ok(out) = provider.exec(state, &command)
            && out.stdout.contains(SESSION_READY_MARKER)
        {
            return Ok(start.elapsed());
        }
        // A probe that did not answer has two causes: a session still coming
        // up, or a guest that died on the way. Only the provider can tell them
        // apart, and the second has no session coming, so waiting it out would
        // be dead time with the reason sitting unread in the VM's log.
        if let Some(reason) = provider.defunct(state) {
            return Err(format!(
                "the guest stopped before its desktop session appeared: {reason}"
            ));
        }
        if start.elapsed() >= timeout {
            let cause = if target == Target::Windows && password_expired(provider, state) {
                format!(
                    " The account `{}` has an expired password, which stops an autologon: \
                     see Troubleshooting in docs/vm-setup.md.",
                    state.ssh_user
                )
            } else {
                String::new()
            };
            return Err(format!(
                "no desktop session in the guest after {:.0}s; the autologon did not \
                 complete. `cargo xtask vm view {target}` shows what it is doing.{cause}",
                timeout.as_secs_f64()
            ));
        }
        std::thread::sleep(POLL_INTERVAL.min(timeout.saturating_sub(start.elapsed())));
    }
}

/// The marker the password probe prints for an account that has expired.
const PASSWORD_EXPIRED_MARKER: &str = "SUNLIT_PASSWORD_EXPIRED";

/// The script that says whether the guest's account has outlived its password.
///
/// Asked of the account rather than of the policy, and by comparing dates, so
/// the answer does not depend on the guest's language.
fn password_expiry_script(user: &str) -> String {
    format!(
        "$expires = (Get-LocalUser -Name {}).PasswordExpires\n\
         if ($expires -and $expires -lt (Get-Date)) {{ Write-Output '{PASSWORD_EXPIRED_MARKER}' }}\n",
        crate::runner::ps_quote(user)
    )
}

/// Whether a Windows guest that never reached its desktop has an expired password.
fn password_expired(provider: &dyn Provider, state: &RunState) -> bool {
    let command =
        crate::guest::handover::powershell_command(&password_expiry_script(&state.ssh_user));
    provider
        .exec(state, &command)
        .is_ok_and(|out| out.stdout.contains(PASSWORD_EXPIRED_MARKER))
}

/// Drop a job into the guest, start it, and wait for its exit code.
pub fn run(
    provider: &dyn Provider,
    state: &RunState,
    target: Target,
    script: &str,
    local_scratch: &Path,
    timeout: Duration,
) -> Result<i32, String> {
    run_watching(
        provider,
        state,
        target,
        script,
        local_scratch,
        timeout,
        None,
    )
}

/// The same, printing the job's output as it arrives when a tail is given.
#[allow(clippy::too_many_arguments)]
pub fn run_watching(
    provider: &dyn Provider,
    state: &RunState,
    target: Target,
    script: &str,
    local_scratch: &Path,
    timeout: Duration,
    tail: Option<&mut OutputTail>,
) -> Result<i32, String> {
    std::fs::create_dir_all(local_scratch)
        .map_err(|e| format!("cannot create {}: {e}", local_scratch.display()))?;
    let local = local_scratch.join(job_file(target));
    // Written verbatim. The line endings belong to whoever built the script,
    // because they are part of what the guest's shell will accept: `cmd.exe`
    // wants CRLF and `sh` wants LF, and rewriting them here would silently
    // undo a choice made where the difference is understood.
    std::fs::write(&local, script).map_err(|e| format!("cannot write the job script: {e}"))?;

    provider.copy_in(state, &local, &job_destination(target))?;

    let out = provider.exec(state, launch_command(target))?;
    if !out.success() {
        return Err(format!(
            "the guest would not start the job: exit {:?}: {}",
            out.code,
            out.stderr.trim()
        ));
    }

    wait_for_exit_code(provider, state, target, timeout, tail)
}

/// Print what the job has written since it was last asked.
///
/// A log that could not be read is not an error: the job is what this is
/// watching, and one unanswered read of its log is the connection rather than
/// the run.
fn print_fresh_output(
    provider: &dyn Provider,
    state: &RunState,
    log_command: &str,
    tail: Option<&mut OutputTail>,
) {
    if let Some(tail) = tail
        && let Ok(out) = provider.exec(state, log_command)
        && let Some(fresh) = tail.absorb(&out.stdout)
    {
        print!("{fresh}");
    }
}

/// Poll until `exit_code.txt` appears, printing what the job wrote since the
/// last poll when a tail is given.
pub fn wait_for_exit_code(
    provider: &dyn Provider,
    state: &RunState,
    target: Target,
    timeout: Duration,
    mut tail: Option<&mut OutputTail>,
) -> Result<i32, String> {
    let command = exit_code_command(target);
    let log_command = output_log_command(target);
    let start = Instant::now();
    loop {
        print_fresh_output(provider, state, &log_command, tail.as_deref_mut());
        match provider.exec(state, &command) {
            Ok(out) => {
                if let Some(code) = parse_exit_code(&out.stdout)? {
                    // The read above and this answer are two round trips, so a
                    // job that finished between them wrote its last lines after
                    // the log was read. One more read has them, and the runner
                    // writes the exit code once the job's output is closed, so
                    // there is nothing after these.
                    print_fresh_output(provider, state, &log_command, tail.as_deref_mut());
                    return Ok(code);
                }
            }
            Err(e) => {
                // A single failed poll is not a failed run: the guest may be
                // busy enough to drop a connection.
                if start.elapsed() >= timeout {
                    return Err(e);
                }
            }
        }
        // No exit code yet also has two causes: a job still running, or a
        // guest that died and took the job with it. The second has no exit
        // code coming, so the rest of the timeout would be dead time.
        if let Some(reason) = provider.defunct(state) {
            return Err(format!(
                "the guest stopped while the job was running: {reason}"
            ));
        }
        if start.elapsed() >= timeout {
            return Err(format!(
                "the job did not finish within {:.0}s. It may still be running: \
                 `cargo xtask vm ssh {target}` gets you in, and the results \
                 directory holds whatever it wrote.",
                timeout.as_secs_f64()
            ));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests;

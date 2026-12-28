//! The one boundary between this crate and the outside world.
//!
//! Plan decision 9 keeps the xtask thin: it drives `powershell.exe`, `qemu`,
//! `packer`, `ssh`, and `cargo` as processes rather than linking libraries for
//! any of them. Everything that touches a process goes through [`Runner`], so
//! the logic above it, which is where the decisions live, is testable against
//! fabricated command output instead of a hypervisor.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What a finished process produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// `None` when the process was terminated by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    /// Test constructors: production code only ever receives these from a
    /// process.
    #[cfg(test)]
    pub fn ok(stdout: impl Into<String>) -> Self {
        Self {
            code: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    #[cfg(test)]
    pub fn failed(code: i32, stderr: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }

    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// Trimmed stdout, which is what every parser in here wants.
    pub fn trimmed(&self) -> &str {
        self.stdout.trim()
    }
}

/// One process invocation.
#[derive(Debug, Clone, Default)]
pub struct Cmd {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// Variables the child must not see, whatever this process holds. `env`
    /// cannot express an absence, and the bundle's verification render needs
    /// one: it has to find its textures the way a user's machine does.
    pub unset: Vec<String>,
    pub stdin: Option<String>,
    /// The readable form of a command whose arguments are encoded, kept for
    /// logs and for the test double to match on. Never sent to the process.
    pub script: Option<String>,
    /// Whether the child's stderr goes to the terminal instead of being
    /// captured.
    ///
    /// For a command whose stdout is data and whose stderr is progress, which
    /// is exactly what `cargo --message-format=json` is. Without this, a cold
    /// guest build is several silent minutes.
    pub inherit_stderr: bool,
    /// Whether the child inherits this process's stdin.
    ///
    /// Off by default, and that is the important half: an orchestration step
    /// that blocks on invisible input is the worst failure mode here, which is
    /// also why every SSH invocation carries `BatchMode=yes`. The exception is
    /// a command whose whole purpose is to hand the terminal over, and there is
    /// one: `vm ssh`, which is a person at a shell in the guest.
    pub interactive: bool,
}

impl Cmd {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    #[must_use]
    pub fn unset(mut self, key: impl Into<String>) -> Self {
        self.unset.push(key.into());
        self
    }

    /// Data for the child's stdin, which the real runner pipes in.
    ///
    /// Only tests build one today. The field itself is production code: it is
    /// what carries a payload too large for a command line.
    #[cfg(test)]
    #[must_use]
    pub fn stdin(mut self, text: impl Into<String>) -> Self {
        self.stdin = Some(text.into());
        self
    }

    #[must_use]
    pub fn script(mut self, text: impl Into<String>) -> Self {
        self.script = Some(text.into());
        self
    }

    /// Hand this process's stdin to the child, for a session a person types
    /// into. Only `stream` honours it; `capture` has its own stdin rules.
    #[must_use]
    pub fn interactive(mut self) -> Self {
        self.interactive = true;
        self
    }

    /// Let the child's stderr reach the terminal while its stdout is captured.
    #[must_use]
    pub fn show_stderr(mut self) -> Self {
        self.inherit_stderr = true;
        self
    }

    /// A one-line rendering used for logs, error messages, and as the key the
    /// test double matches on.
    pub fn display(&self) -> String {
        let mut out = self.program.clone();
        for arg in &self.args {
            let _ = write!(out, " {arg}");
        }
        out
    }
}

/// Everything the orchestrator does to processes.
pub trait Runner {
    /// Run to completion, capturing stdout and stderr.
    fn capture(&self, cmd: &Cmd) -> io::Result<CommandOutput>;

    /// Run to completion with the child's output going straight to the
    /// terminal, for long jobs whose progress the user wants to watch.
    fn stream(&self, cmd: &Cmd) -> io::Result<i32>;

    /// Start a process and leave it running, returning its process id.
    fn spawn(&self, cmd: &Cmd, log: Option<&Path>) -> io::Result<u32>;

    /// Locate an executable on `PATH`.
    fn which(&self, program: &str) -> Option<PathBuf>;

    /// What the process with this id is, or `None` if there is no such
    /// process. Identity, not just liveness: process ids are reused, and
    /// everything downstream of this is about to kill something.
    fn process_identity(&self, pid: u32) -> Option<ProcessIdentity>;

    /// Ask a process to end, forcefully if need be. An error here means the
    /// process may still be running.
    fn terminate(&self, pid: u32) -> Result<(), String>;
}

/// The real implementation: `std::process`.
pub struct RealRunner;

impl RealRunner {
    fn build(cmd: &Cmd) -> Command {
        let mut command = Command::new(&cmd.program);
        command.args(&cmd.args);
        if let Some(dir) = &cmd.cwd {
            command.current_dir(dir);
        }
        for (key, value) in &cmd.env {
            command.env(key, value);
        }
        for key in &cmd.unset {
            command.env_remove(key);
        }
        command
    }
}

impl Runner for RealRunner {
    fn capture(&self, cmd: &Cmd) -> io::Result<CommandOutput> {
        let mut command = Self::build(cmd);
        command
            .stdin(if cmd.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(if cmd.inherit_stderr {
                Stdio::inherit()
            } else {
                Stdio::piped()
            });

        let mut child = command.spawn()?;
        if let Some(text) = &cmd.stdin {
            let mut pipe = child
                .stdin
                .take()
                .ok_or_else(|| io::Error::other("stdin was piped but is missing"))?;
            pipe.write_all(text.as_bytes())?;
            // Dropping the handle closes the pipe, which is what tells a reader
            // such as `powershell -Command -` that the script is complete.
            drop(pipe);
        }
        let output = child.wait_with_output()?;
        Ok(CommandOutput {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn stream(&self, cmd: &Cmd) -> io::Result<i32> {
        let mut command = Self::build(cmd);
        command
            .stdin(if cmd.interactive {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let status = command.status()?;
        Ok(status.code().unwrap_or(-1))
    }

    fn spawn(&self, cmd: &Cmd, log: Option<&Path>) -> io::Result<u32> {
        let mut command = Self::build(cmd);
        command.stdin(Stdio::null());
        match log {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut out = std::fs::File::create(path)?;
                // The first line of a VM log is the exact invocation that
                // produced it, which is the thing anyone debugging a guest that
                // will not boot asks for first.
                writeln!(out, "{}", cmd.display())?;
                let err = out.try_clone()?;
                command.stdout(Stdio::from(out)).stderr(Stdio::from(err));
            }
            None => {
                command.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        Ok(command.spawn()?.id())
    }

    fn which(&self, program: &str) -> Option<PathBuf> {
        find_on_path(
            program,
            std::env::var("PATH").ok().as_deref(),
            std::env::var("PATHEXT").ok().as_deref(),
            cfg!(windows),
            &|p| p.is_file(),
        )
    }

    fn process_identity(&self, pid: u32) -> Option<ProcessIdentity> {
        if cfg!(target_os = "linux") {
            // Two file reads, no subprocess. `comm` is truncated to 15
            // characters, which `image_matches` accounts for; `cmdline` is
            // NUL-separated and carries the arguments the VM was named with.
            let image = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .ok()?
                .trim()
                .to_owned();
            let command_line = std::fs::read(format!("/proc/{pid}/cmdline"))
                .ok()
                .map(|raw| String::from_utf8_lossy(&raw).replace(char::from(0), " "));
            return Some(ProcessIdentity {
                image,
                command_line,
            });
        }
        if cfg!(windows) {
            let cmd = Cmd::new("tasklist").args([
                "/FI".to_owned(),
                format!("PID eq {pid}"),
                "/NH".to_owned(),
                "/FO".to_owned(),
                "CSV".to_owned(),
            ]);
            return self
                .capture(&cmd)
                .ok()
                .and_then(|out| parse_tasklist_csv(&out.stdout, pid));
        }
        None
    }

    fn terminate(&self, pid: u32) -> Result<(), String> {
        let cmd = if cfg!(windows) {
            Cmd::new("taskkill").args([
                "/PID".to_owned(),
                pid.to_string(),
                "/T".into(),
                "/F".into(),
            ])
        } else {
            Cmd::new("kill").args(["-TERM".to_owned(), pid.to_string()])
        };
        let out = self
            .capture(&cmd)
            .map_err(|e| format!("cannot run {}: {e}", cmd.program))?;
        if out.success() {
            return Ok(());
        }
        // A kill that failed is the case that matters: the caller is about to
        // delete the file the process still has open.
        Err(format!(
            "{} exited {:?}: {}",
            cmd.program,
            out.code,
            if out.stderr.trim().is_empty() {
                out.stdout.trim()
            } else {
                out.stderr.trim()
            }
        ))
    }
}

/// What a process is, for deciding whether it is ours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    /// The executable name. Truncated to 15 characters on Linux, and carrying
    /// the `.exe` suffix on Windows.
    pub image: String,
    /// The full command line where it is cheap to get, which is Linux only.
    pub command_line: Option<String>,
}

/// Whether a process image is the one expected.
///
/// Handles the two ways the name arrives differently from how it was spelled:
/// Windows appends `.exe`, and Linux's `comm` is truncated to 15 characters,
/// so `qemu-system-x86_64` arrives as `qemu-system-x86`.
pub fn image_matches(found: &str, expected: &str) -> bool {
    let found = found.trim();
    let found = found.strip_suffix(".exe").unwrap_or(found);
    if found.eq_ignore_ascii_case(expected) {
        return true;
    }
    // A truncated name has to be a prefix, and a short one is not evidence.
    found.len() >= 15 && expected.len() > found.len() && expected.starts_with(found)
}

/// Read the image name out of `tasklist /NH /FO CSV`, which quotes every
/// field: `"qemu-system-x86_64.exe","4242","Console","1","1,234 K"`.
///
/// The CSV form is used rather than the default table because a process whose
/// name is longer than the column truncates in the table and a memory figure
/// with thousands separators makes whitespace splitting unreliable.
pub fn parse_tasklist_csv(stdout: &str, pid: u32) -> Option<ProcessIdentity> {
    let wanted = pid.to_string();
    for line in stdout.lines() {
        let fields: Vec<&str> = line.split("\",\"").collect();
        if fields.len() < 2 {
            continue;
        }
        let image = fields[0].trim_start_matches('"').trim();
        let found_pid = fields[1].trim_matches('"').trim();
        if found_pid == wanted && !image.is_empty() {
            return Some(ProcessIdentity {
                image: image.to_owned(),
                command_line: None,
            });
        }
    }
    None
}

/// Resolve `program` against a `PATH` string, applying Windows' `PATHEXT`.
///
/// Written as a pure function over the environment rather than shelling out to
/// `where.exe` or `which`, both so it is testable and so the answer does not
/// depend on which shell happens to be hosting the xtask.
pub fn find_on_path(
    program: &str,
    path_var: Option<&str>,
    pathext: Option<&str>,
    windows: bool,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let separator = if windows { ';' } else { ':' };
    let candidate = Path::new(program);
    if candidate.components().count() > 1 {
        // An explicit path is used as given.
        return exists(candidate).then(|| candidate.to_path_buf());
    }

    let extensions: Vec<String> = if windows {
        let raw = pathext.unwrap_or(".COM;.EXE;.BAT;.CMD");
        std::iter::once(String::new())
            .chain(
                raw.split(';')
                    .filter(|e| !e.trim().is_empty())
                    .map(str::to_ascii_lowercase),
            )
            .collect()
    } else {
        vec![String::new()]
    };

    for dir in path_var.unwrap_or_default().split(separator) {
        let dir = dir.trim().trim_matches('"');
        if dir.is_empty() {
            continue;
        }
        for ext in &extensions {
            let mut name = String::from(program);
            name.push_str(ext);
            let full = Path::new(dir).join(name);
            if exists(&full) {
                return Some(full);
            }
        }
    }
    None
}

/// Build a `powershell.exe` invocation that reads its script from stdin.
///
/// `-EncodedCommand` rather than `-Command` or a temporary script file. It
/// sidesteps every quoting problem a multi-line script would otherwise hit on
/// the command line, and it is the only one of the three that both leaves the
/// filesystem alone and parses the script as a script.
///
/// The two alternatives were tried first and both failed silently, which is
/// what earns this a paragraph. `-Command -` reads stdin the way a console
/// reads typing: a multi-line script came back with no output, no error, and
/// exit code 0, because a script read that way does not set an exit code when
/// it dies. The console encoding line is wrapped in a `try` for a related
/// reason: it throws when the process has no console attached, which is exactly
/// the case when the xtask was started by a tool rather than from a terminal.
///
/// The plaintext is kept on the command for logging and for the test double to
/// match on, since the arguments themselves are base64 by then.
pub fn powershell(script: &str) -> Cmd {
    let prelude = "try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch { }\n\
                   $ErrorActionPreference = 'Stop'\n";
    let full = format!("{prelude}{script}");
    Cmd::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encode_command(&full),
        ])
        .script(full)
}

/// Encode a script the way `-EncodedCommand` expects: UTF-16LE, then base64.
pub fn encode_command(script: &str) -> String {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&utf16)
}

/// Encode a script as `base64 -d` on the far side expects: UTF-8, then base64.
///
/// The Unix counterpart of [`encode_command`]. What both are for is a script that
/// has to cross a command line and a remote shell without a quote in it surviving
/// either one; the only difference is which encoding the decoder on the other end
/// assumes.
pub fn encode_text(script: &str) -> String {
    base64(script.as_bytes())
}

/// Standard base64 with padding. Four lines of table lookup, against pulling in
/// a dependency for it.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        for i in 0..4 {
            if i <= chunk.len() {
                let index = (triple >> (18 - 6 * i)) & 0x3f;
                out.push(char::from(TABLE[index as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Quote a value for interpolation into a single-quoted `PowerShell` string.
pub fn ps_quote(value: &(impl AsRef<OsStr> + ?Sized)) -> String {
    let text = Path::new(value).to_string_lossy().into_owned();
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
pub mod fake;

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
mod windows_boundary_tests;

//! A [`Runner`] that answers from a table instead of a machine.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use super::{Cmd, CommandOutput, ProcessIdentity, Runner};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct FakeRunner {
    responses: Vec<(String, CommandOutput)>,
    /// Answers that change under a wait, consulted before `responses`.
    sequences: RefCell<Vec<(String, VecDeque<CommandOutput>)>>,
    tools: HashMap<String, PathBuf>,
    /// Spawns to refuse, by a substring of the rendered command.
    spawn_failures: Vec<String>,
    /// Behind a `RefCell` because `terminate` removes from it: a process
    /// that was killed and is still reported as running would make the
    /// teardown path untestable, which is the path that deletes disks.
    processes: RefCell<HashMap<u32, ProcessIdentity>>,
    pub calls: RefCell<Vec<String>>,
    pub spawned: RefCell<Vec<String>>,
    pub terminated: RefCell<Vec<u32>>,
}

impl FakeRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answer any command whose rendering contains `key`.
    #[must_use]
    pub fn on(mut self, key: &str, output: CommandOutput) -> Self {
        self.responses.push((key.to_owned(), output));
        self
    }

    /// Answer the calls matching `key` with each of `outputs` in turn, the
    /// last one from then on.
    ///
    /// A guest changes while something waits on it, and a fixed table can
    /// only describe a guest that does not: a job finishing between two
    /// reads of one poll is a pair of answers rather than one.
    #[must_use]
    pub fn on_each(mut self, key: &str, outputs: impl IntoIterator<Item = CommandOutput>) -> Self {
        self.sequences
            .get_mut()
            .push((key.to_owned(), outputs.into_iter().collect()));
        self
    }

    /// Refuse to spawn any command whose rendering contains `key`.
    ///
    /// A spawn that fails halfway through a list is the case worth having:
    /// one viewer per screen means the first window is already up when the
    /// second one cannot be started.
    #[must_use]
    pub fn failing_to_spawn(mut self, key: &str) -> Self {
        self.spawn_failures.push(key.to_owned());
        self
    }

    /// Pretend `name` is on `PATH` at `path`.
    #[must_use]
    pub fn with_tool(mut self, name: &str, path: &str) -> Self {
        self.tools.insert(name.to_owned(), PathBuf::from(path));
        self
    }

    /// A running process with this id, image, and command line.
    #[must_use]
    pub fn with_process(self, pid: u32, image: &str, command_line: Option<&str>) -> Self {
        let identity = ProcessIdentity {
            image: image.to_owned(),
            command_line: command_line.map(str::to_owned),
        };
        self.processes.borrow_mut().insert(pid, identity);
        self
    }

    /// Every command the code under test issued, in order.
    pub fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl Runner for FakeRunner {
    fn capture(&self, cmd: &Cmd) -> io::Result<CommandOutput> {
        let rendered = cmd.display();
        // Matching covers the readable script too, because a `PowerShell`
        // command carries its script base64-encoded in an argument.
        let haystack = format!(
            "{rendered}\n{}\n{}",
            cmd.stdin.clone().unwrap_or_default(),
            cmd.script.clone().unwrap_or_default()
        );
        self.calls.borrow_mut().push(rendered.clone());
        for (key, outputs) in self.sequences.borrow_mut().iter_mut() {
            if haystack.contains(key.as_str())
                && let Some(next) = outputs.front().cloned()
            {
                if outputs.len() > 1 {
                    outputs.pop_front();
                }
                return Ok(next);
            }
        }
        for (key, output) in &self.responses {
            if haystack.contains(key.as_str()) {
                return Ok(output.clone());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no fake response registered for: {rendered}"),
        ))
    }

    fn stream(&self, cmd: &Cmd) -> io::Result<i32> {
        self.capture(cmd).map(|out| out.code.unwrap_or(-1))
    }

    fn spawn(&self, cmd: &Cmd, _log: Option<&Path>) -> io::Result<u32> {
        let rendered = cmd.display();
        if let Some(key) = self
            .spawn_failures
            .iter()
            .find(|key| rendered.contains(key.as_str()))
        {
            return Err(io::Error::other(format!("refused to spawn {key}")));
        }
        self.spawned.borrow_mut().push(rendered);
        Ok(4242)
    }

    fn which(&self, program: &str) -> Option<PathBuf> {
        self.tools.get(program).cloned()
    }

    fn process_identity(&self, pid: u32) -> Option<ProcessIdentity> {
        self.processes.borrow().get(&pid).cloned()
    }

    fn terminate(&self, pid: u32) -> Result<(), String> {
        self.terminated.borrow_mut().push(pid);
        self.processes.borrow_mut().remove(&pid);
        Ok(())
    }
}

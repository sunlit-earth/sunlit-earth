//! A store in a directory of its own and a provider that answers the two
//! questions a teardown asks, for the cases that write files and read them
//! back.

use crate::provider::target::{Image, ProviderKind};
use crate::store::Store;
use crate::store::state::{RunState, StartReason};
use crate::test_support::Scratch;

/// A store whose directory goes when it does.
pub struct ScratchStore {
    store: Store,
    _dir: Scratch,
}

impl std::ops::Deref for ScratchStore {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

pub fn store(name: &str) -> ScratchStore {
    let dir = Scratch::new(&format!("vm_{name}"));
    let store = Store::new(&dir);
    for image in Image::ALL {
        std::fs::create_dir_all(store.run_dir(image)).expect("the run directory");
    }
    ScratchStore { store, _dir: dir }
}

pub fn state(store: &Store, image: Image, reason: StartReason) -> RunState {
    RunState::new(image, ProviderKind::Qemu, store.overlay(image), reason, 0)
}

/// Everything a teardown consults is real; everything else is
/// unreachable, because nothing in these cases boots anything.
pub struct Fake;

impl crate::provider::Provider for Fake {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Qemu
    }
    fn create_from_golden(&self, _: Image, _: StartReason) -> Result<RunState, String> {
        unreachable!("these cases create nothing")
    }
    fn start(&self, _: &mut RunState) -> Result<(), String> {
        unreachable!("these cases start nothing")
    }
    fn destroy(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
        Ok(crate::provider::Stopped::WasNotRunning)
    }
    fn stop(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
        unreachable!("these cases stop nothing")
    }
    fn is_running(&self, _: &RunState) -> bool {
        false
    }
    fn defunct(&self, _: &RunState) -> Option<String> {
        None
    }
    fn view(&self, _: &RunState) -> Result<String, String> {
        unreachable!("these cases open no console")
    }
    fn ssh_target(&self, state: &RunState) -> crate::guest::ssh::SshTarget {
        crate::guest::ssh::SshTarget::from_state(state, std::path::Path::new("id_ed25519"))
    }
    fn runner(&self) -> &dyn crate::runner::Runner {
        unreachable!("these cases run nothing")
    }
}

/// A guest that says whether it is up and refuses to be destroyed, for
/// the cases whose whole point is that a failure kept the overlay: if
/// the path under test ever tears one down, the case dies here rather
/// than passing on a message that says otherwise.
pub struct Undestroyable(pub bool);

impl crate::provider::Provider for Undestroyable {
    fn kind(&self) -> ProviderKind {
        Fake.kind()
    }
    fn create_from_golden(&self, _: Image, _: StartReason) -> Result<RunState, String> {
        unreachable!("these cases create nothing")
    }
    fn start(&self, _: &mut RunState) -> Result<(), String> {
        unreachable!("these cases start nothing")
    }
    fn destroy(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
        unreachable!("a failed resume destroys nothing")
    }
    fn stop(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
        unreachable!("these cases stop nothing")
    }
    fn is_running(&self, _: &RunState) -> bool {
        self.0
    }
    fn defunct(&self, _: &RunState) -> Option<String> {
        None
    }
    fn view(&self, _: &RunState) -> Result<String, String> {
        unreachable!("these cases open no console")
    }
    fn ssh_target(&self, state: &RunState) -> crate::guest::ssh::SshTarget {
        Fake.ssh_target(state)
    }
    fn runner(&self) -> &dyn crate::runner::Runner {
        unreachable!("these cases run nothing")
    }
}

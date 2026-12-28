use std::collections::VecDeque;
use std::sync::Mutex;

use crossbeam_channel::{Sender, bounded};
use time::OffsetDateTime;

use super::*;
use crate::engine::clock::MockClock;
use crate::test_support::ScratchDir;

const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/update_feed_v1.json");
/// Below every version in the fixture, so the fixture offers its newest.
const OLD: &str = "0.5.0";
const START: OffsetDateTime = time::macros::datetime!(2027-02-01 12:00 UTC);

#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Result<Fetched, String>>>,
    asked: Mutex<Vec<Option<String>>>,
}

struct ScriptedSource(Arc<Script>);

impl UpdateSource for ScriptedSource {
    fn fetch(&self, known_etag: Option<&str>) -> Result<Fetched, String> {
        self.0
            .asked
            .lock()
            .unwrap()
            .push(known_etag.map(ToOwned::to_owned));
        self.0
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err("the script ran out".to_owned()))
    }
}

struct Rig {
    dir: ScratchDir,
    clock: Arc<MockClock>,
    script: Arc<Script>,
    events: Arc<Mutex<Vec<UpdateEvent>>>,
    sender: Sender<Request>,
    pending: Receiver<Request>,
}

impl Rig {
    fn new(name: &str) -> Self {
        let (sender, pending) = bounded(8);
        Self {
            dir: ScratchDir::new(name),
            clock: Arc::new(MockClock::new(START)),
            script: Arc::default(),
            events: Arc::default(),
            sender,
            pending,
        }
    }

    fn store(&self) -> Store {
        Store::new(Some(self.dir.path().to_owned()))
    }

    fn checker(&self, current: &str, scheduled: bool) -> Checker {
        let events = Arc::clone(&self.events);
        Checker::new(
            self.clock.clone(),
            Box::new(ScriptedSource(Arc::clone(&self.script))),
            self.store(),
            Version::parse(current).unwrap(),
            scheduled,
            Box::new(move |event| events.lock().unwrap().push(event)),
        )
    }

    fn answer(&self, answer: Result<Fetched, String>) {
        self.script.answers.lock().unwrap().push_back(answer);
    }

    fn answer_body(&self, body: &[u8], etag: &str) {
        self.answer(Ok(Fetched::Body {
            bytes: body.to_vec(),
            etag: Some(etag.to_owned()),
        }));
    }

    fn asked(&self) -> Vec<Option<String>> {
        self.script.asked.lock().unwrap().clone()
    }

    fn events(&self) -> Vec<UpdateEvent> {
        self.events.lock().unwrap().clone()
    }

    fn last_checked_ago(&self, ago: Duration) {
        let mut state = self.store().load().0;
        state.set_last_checked(START - ago);
        self.store().save_state(&state);
    }

    fn run_for(&self, checker: &mut Checker, span: Duration) {
        let end = self.clock.elapsed() + span;
        while self.clock.elapsed() < end {
            self.clock.advance(WAKE_INTERVAL);
            checker.tick(&self.pending);
        }
    }
}

fn offered(event: &UpdateEvent) -> Option<String> {
    match &event.status {
        UpdateStatus::Available(offer) => Some(offer.latest().version.to_string()),
        _ => None,
    }
}

#[test]
fn the_overrides_resolve() {
    assert_eq!(resolve_update_url(None), DEFAULT_UPDATE_URL);
    assert_eq!(
        resolve_update_url(Some("http://127.0.0.1:9/v1.json")),
        "http://127.0.0.1:9/v1.json"
    );
    assert!(resolve_scheduled(true, false));
    assert!(!resolve_scheduled(true, true));
    assert!(!resolve_scheduled(false, false));
}

#[test]
fn no_check_runs_before_the_startup_delay() {
    let rig = Rig::new("update_startup_delay");
    let mut checker = rig.checker(OLD, true);
    rig.answer_body(FIXTURE, "\"a\"");
    rig.clock
        .advance(STARTUP_DELAY.saturating_sub(Duration::from_secs(1)));
    checker.tick(&rig.pending);
    assert_eq!(rig.asked(), Vec::<Option<String>>::new());
    assert_eq!(checker.wait(), Duration::from_secs(1));

    rig.clock.advance(Duration::from_secs(1));
    checker.tick(&rig.pending);
    assert_eq!(rig.asked(), [None]);
    assert_eq!(offered(&rig.events()[0]).as_deref(), Some("0.7.0"));
    assert!(!rig.events()[0].manual);
}

#[test]
fn a_check_runs_after_the_delay_when_the_last_one_is_a_day_old_never_made_or_in_the_future() {
    for (name, ago) in [
        ("update_day_old", Some(CHECK_INTERVAL)),
        ("update_never", None),
        ("update_future", Some(Duration::ZERO)),
    ] {
        let rig = Rig::new(name);
        match ago {
            Some(Duration::ZERO) => {
                let mut state = UpdateState::default();
                state.set_last_checked(START + Duration::from_hours(5));
                rig.store().save_state(&state);
            }
            Some(ago) => rig.last_checked_ago(ago),
            None => {}
        }
        let mut checker = rig.checker(OLD, true);
        rig.answer_body(FIXTURE, "\"a\"");
        rig.run_for(&mut checker, STARTUP_DELAY);
        assert_eq!(rig.asked().len(), 1, "{name}");
    }
}

#[test]
fn no_check_runs_when_the_last_one_is_an_hour_old_and_the_next_runs_a_day_after_it() {
    let rig = Rig::new("update_hour_old");
    rig.last_checked_ago(Duration::from_hours(1));
    let mut checker = rig.checker(OLD, true);
    rig.answer_body(FIXTURE, "\"a\"");
    rig.answer(Ok(Fetched::Unchanged));

    rig.run_for(&mut checker, Duration::from_hours(22));
    assert_eq!(rig.asked(), Vec::<Option<String>>::new());
    rig.run_for(&mut checker, Duration::from_hours(1) + WAKE_INTERVAL);
    assert_eq!(rig.asked().len(), 1);

    rig.run_for(
        &mut checker,
        CHECK_INTERVAL.saturating_sub(2 * WAKE_INTERVAL),
    );
    assert_eq!(rig.asked().len(), 1);
    rig.run_for(&mut checker, 2 * WAKE_INTERVAL);
    assert_eq!(rig.asked(), [None, Some("\"a\"".to_owned())]);
}

#[test]
fn a_failure_says_nothing_tries_again_after_an_hour_and_leaves_the_kept_answer() {
    let rig = Rig::new("update_failure");
    rig.store().save_feed(FIXTURE);
    let mut checker = rig.checker(OLD, true);
    checker.start();
    assert_eq!(offered(&rig.events()[0]).as_deref(), Some("0.7.0"));

    rig.answer(Err("offline".to_owned()));
    rig.answer_body(FIXTURE, "\"a\"");
    rig.run_for(&mut checker, STARTUP_DELAY);
    assert_eq!(rig.asked().len(), 1);
    assert_eq!(rig.events().len(), 1);
    assert_eq!(
        checker.store.load_feed(),
        Some(feed::parse(FIXTURE).unwrap())
    );

    rig.run_for(&mut checker, RETRY_DELAY.saturating_sub(WAKE_INTERVAL));
    assert_eq!(rig.asked().len(), 1);
    rig.run_for(&mut checker, WAKE_INTERVAL);
    assert_eq!(rig.asked().len(), 2);
    assert_eq!(rig.events().len(), 2);
}

#[test]
fn a_304_reads_the_kept_body() {
    let rig = Rig::new("update_304");
    let mut checker = rig.checker(OLD, false);
    rig.answer_body(FIXTURE, "\"a\"");
    rig.answer(Ok(Fetched::Unchanged));
    checker.handle(Request::CheckNow, &rig.pending);
    checker.handle(Request::CheckNow, &rig.pending);

    assert_eq!(rig.asked(), [None, Some("\"a\"".to_owned())]);
    let events = rig.events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].status, events[1].status);
    assert!(events.iter().all(|event| event.manual));
}

#[test]
fn a_304_with_nothing_kept_fails_and_the_next_check_asks_unconditionally() {
    let rig = Rig::new("update_304_lost");
    let mut checker = rig.checker(OLD, false);
    rig.answer_body(FIXTURE, "\"a\"");
    rig.answer(Ok(Fetched::Unchanged));
    rig.answer_body(FIXTURE, "\"b\"");
    checker.handle(Request::CheckNow, &rig.pending);
    std::fs::remove_file(rig.dir.join("update_feed.json")).unwrap();
    checker.handle(Request::CheckNow, &rig.pending);
    checker.handle(Request::CheckNow, &rig.pending);

    assert_eq!(rig.asked(), [None, Some("\"a\"".to_owned()), None]);
    let events = rig.events();
    assert!(matches!(events[1].status, UpdateStatus::Failed(_)));
    assert!(offered(&events[2]).is_some());
}

#[test]
fn a_body_that_does_not_read_fails_and_keeps_the_previous_one() {
    let rig = Rig::new("update_bad_body");
    let mut checker = rig.checker(OLD, false);
    rig.answer_body(FIXTURE, "\"a\"");
    rig.answer_body(b"<html>maintenance</html>", "\"b\"");
    checker.handle(Request::CheckNow, &rig.pending);
    checker.handle(Request::CheckNow, &rig.pending);

    assert!(matches!(rig.events()[1].status, UpdateStatus::Failed(_)));
    let (state, kept) = rig.store().load();
    assert_eq!(state.etag.as_deref(), Some("\"a\""));
    assert_eq!(kept, Some(feed::parse(FIXTURE).unwrap()));
}

#[test]
fn check_now_checks_at_once_with_the_schedule_off_and_reports_a_failure() {
    let rig = Rig::new("update_manual");
    let mut checker = rig.checker(OLD, false);
    rig.answer(Err("no route to host".to_owned()));
    checker.handle(Request::CheckNow, &rig.pending);

    let events = rig.events();
    assert_eq!(rig.asked().len(), 1);
    assert!(events[0].manual);
    assert_eq!(
        events[0].status,
        UpdateStatus::Failed("no route to host".to_owned())
    );
}

#[test]
fn a_disabled_schedule_asks_nothing() {
    let rig = Rig::new("update_disabled");
    let mut checker = rig.checker(OLD, false);
    rig.run_for(&mut checker, Duration::from_hours(72));
    assert_eq!(rig.asked(), Vec::<Option<String>>::new());
    assert_eq!(rig.events(), Vec::new());
}

#[test]
fn the_running_version_is_up_to_date_against_the_same_kept_file() {
    let rig = Rig::new("update_after_update");
    rig.store().save_feed(FIXTURE);
    rig.checker("0.7.0", true).start();
    assert_eq!(rig.events()[0].status, UpdateStatus::UpToDate);
}

#[test]
fn a_check_now_sent_while_a_scheduled_check_runs_is_answered_by_it() {
    let rig = Rig::new("update_coalesce");
    let mut checker = rig.checker(OLD, true);
    rig.answer_body(FIXTURE, "\"a\"");
    rig.sender.try_send(Request::CheckNow).unwrap();
    rig.sender.try_send(Request::CheckNow).unwrap();
    rig.clock.advance(STARTUP_DELAY);
    checker.tick(&rig.pending);

    assert_eq!(rig.asked().len(), 1);
    let events = rig.events();
    assert_eq!(events.len(), 1);
    assert!(events[0].manual);
}

#[test]
fn a_dismissal_reaches_the_state_file_and_leaves_a_newer_offer_alone() {
    let rig = Rig::new("update_dismiss");
    let mut checker = rig.checker(OLD, false);
    checker.handle(Request::Dismiss("0.6.0".to_owned()), &rig.pending);

    let (state, _) = rig.store().load();
    assert_eq!(state.dismissed_version.as_deref(), Some("0.6.0"));

    let mut reopened = rig.checker(OLD, false);
    rig.answer_body(FIXTURE, "\"a\"");
    reopened.handle(Request::CheckNow, &rig.pending);
    let event = &rig.events()[0];
    assert_eq!(offered(event).as_deref(), Some("0.7.0"));
    assert_eq!(event.dismissed_version.as_deref(), Some("0.6.0"));
}

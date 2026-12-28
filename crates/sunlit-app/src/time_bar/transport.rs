//! What play runs, and what each use of the transport makes of it.

use sunlit_core::engine::excursion::{ExcursionCommand, ExcursionKind};

/// What play runs, at which rate, and whether the engine says it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transport {
    pub kind: ExcursionKind,
    /// Signed: multiples of real time, or days a second.
    pub rate: i32,
    pub running: bool,
}

/// One use of the transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The play button and Space.
    Toggle,
    /// K.
    Pause,
    /// A ruler's dot or a row of the speed list.
    Pick(i32),
    /// J, -1, and L, 1: from a pause start in their direction, then faster
    /// along it; against it slower, then stop.
    Shuttle(i32),
    /// R: the same speed the other way.
    Reverse,
    /// A radio label.
    Kind(ExcursionKind),
}

pub(super) fn default_rate(kind: ExcursionKind) -> i32 {
    i32::try_from(kind.default_rate()).unwrap_or(1)
}

impl Transport {
    fn direction(self) -> i32 {
        if self.rate < 0 { -1 } else { 1 }
    }

    /// Where the rate stands on its kind's ladder; a rate off the ladder
    /// counts as the slowest.
    fn index(self) -> usize {
        self.kind
            .ladder()
            .iter()
            .position(|&rate| rate == self.rate.unsigned_abs())
            .unwrap_or(0)
    }

    /// The rate at `index` of the ladder, held to its ends, in this
    /// direction.
    fn at(self, index: usize) -> i32 {
        let ladder = self.kind.ladder();
        let magnitude = ladder[index.min(ladder.len() - 1)];
        self.direction() * i32::try_from(magnitude).unwrap_or(i32::MAX)
    }

    fn with_rate(self, rate: i32) -> Self {
        Self { rate, ..self }
    }

    fn play(self) -> ExcursionCommand {
        ExcursionCommand::Play {
            rate: self.rate,
            kind: self.kind,
        }
    }

    /// The transport after `action`, and what to ask of the engine. Whether
    /// it runs stays the engine's to say.
    #[must_use]
    pub fn act(self, action: Action) -> (Self, Option<ExcursionCommand>) {
        match action {
            Action::Toggle if self.running => (self, Some(ExcursionCommand::Pause)),
            Action::Toggle => (self, Some(self.play())),
            Action::Pause => (self, self.running.then_some(ExcursionCommand::Pause)),
            Action::Pick(rate) => {
                let next = self.with_rate(rate);
                (next, Some(next.play()))
            }
            Action::Shuttle(direction) => {
                let direction = if direction < 0 { -1 } else { 1 };
                let next = if !self.running {
                    self.with_rate(direction * self.rate.abs())
                } else if direction == self.direction() {
                    self.with_rate(self.at(self.index() + 1))
                } else if self.index() == 0 {
                    return (self, Some(ExcursionCommand::Pause));
                } else {
                    self.with_rate(self.at(self.index() - 1))
                };
                (next, Some(next.play()))
            }
            Action::Reverse => {
                let next = self.with_rate(-self.rate);
                (
                    next,
                    if self.running {
                        Some(next.play())
                    } else {
                        None
                    },
                )
            }
            Action::Kind(kind) if kind == self.kind => (self, None),
            Action::Kind(kind) => {
                let next = Self {
                    kind,
                    rate: self.direction() * default_rate(kind),
                    ..self
                };
                (
                    next,
                    if self.running {
                        Some(next.play())
                    } else {
                        None
                    },
                )
            }
        }
    }

    /// Whether `action` changes what play runs, its speed, or whether it
    /// runs.
    #[must_use]
    pub fn changes(self, action: Action) -> bool {
        let (next, command) = self.act(action);
        next != self
            || match command {
                Some(ExcursionCommand::Pause) => self.running,
                Some(ExcursionCommand::Play { .. }) => !self.running,
                _ => false,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(rate: i32, running: bool) -> Transport {
        Transport {
            kind: ExcursionKind::Clock,
            rate,
            running,
        }
    }

    #[expect(clippy::unnecessary_wraps, reason = "what `act` answers")]
    fn play(rate: i32, kind: ExcursionKind) -> Option<ExcursionCommand> {
        Some(ExcursionCommand::Play { rate, kind })
    }

    #[test]
    fn play_toggles_and_pause_only_pauses_a_run() {
        let paused = clock(60, false);
        assert_eq!(paused.act(Action::Toggle).1, play(60, ExcursionKind::Clock));
        assert_eq!(paused.act(Action::Pause).1, None);
        let running = clock(60, true);
        assert_eq!(running.act(Action::Toggle).1, Some(ExcursionCommand::Pause));
        assert_eq!(running.act(Action::Pause).1, Some(ExcursionCommand::Pause));
    }

    /// J and L start in their direction from a pause, go faster along it up
    /// to the ladder's end, and against it slower and then stop.
    #[test]
    fn the_shuttle_starts_speeds_up_slows_down_and_stops() {
        let (next, command) = clock(60, false).act(Action::Shuttle(-1));
        assert_eq!((next.rate, command), (-60, play(-60, ExcursionKind::Clock)));

        let ladder = ExcursionKind::Clock.ladder();
        let fastest = i32::try_from(ladder[ladder.len() - 1]).expect("a rate");
        let (next, _) = clock(60, true).act(Action::Shuttle(1));
        assert_eq!(next.rate, 120);
        let (next, _) = clock(fastest, true).act(Action::Shuttle(1));
        assert_eq!(next.rate, fastest, "the fastest stays the fastest");

        let (next, _) = clock(60, true).act(Action::Shuttle(-1));
        assert_eq!(next.rate, 30);
        let slowest = i32::try_from(ladder[0]).expect("a rate");
        let (next, command) = clock(slowest, true).act(Action::Shuttle(-1));
        assert_eq!(
            (next.rate, command),
            (slowest, Some(ExcursionCommand::Pause))
        );
    }

    /// A shuttle step changes something everywhere but at the end of the
    /// ladder it goes along: starting, a faster or slower speed, and the
    /// stop below the slowest all count.
    #[test]
    fn only_the_shuttle_at_the_ladders_end_changes_nothing() {
        let ladder = ExcursionKind::Clock.ladder();
        let fastest = i32::try_from(ladder[ladder.len() - 1]).expect("a rate");
        let slowest = i32::try_from(ladder[0]).expect("a rate");
        assert!(clock(60, false).changes(Action::Shuttle(1)));
        assert!(clock(fastest, false).changes(Action::Shuttle(1)));
        assert!(clock(60, true).changes(Action::Shuttle(1)));
        assert!(clock(60, true).changes(Action::Shuttle(-1)));
        assert!(clock(slowest, true).changes(Action::Shuttle(-1)));
        assert!(!clock(fastest, true).changes(Action::Shuttle(1)));
        assert!(!clock(-fastest, true).changes(Action::Shuttle(-1)));
    }

    #[test]
    fn reverse_keeps_the_speed_and_tells_the_engine_only_while_running() {
        assert_eq!(
            clock(300, false).act(Action::Reverse),
            (clock(-300, false), None)
        );
        assert_eq!(
            clock(300, true).act(Action::Reverse),
            (clock(-300, true), play(-300, ExcursionKind::Clock))
        );
    }

    /// A radio label switches to the other kind's default rate in the same
    /// direction, and a run goes on in it.
    #[test]
    fn a_kind_switch_keeps_the_direction_at_the_kinds_default() {
        let date = default_rate(ExcursionKind::Date);
        let (next, command) = clock(-300, true).act(Action::Kind(ExcursionKind::Date));
        assert_eq!((next.kind, next.rate), (ExcursionKind::Date, -date));
        assert_eq!(command, play(-date, ExcursionKind::Date));
        assert_eq!(
            clock(60, false).act(Action::Kind(ExcursionKind::Date)).1,
            None
        );
        assert_eq!(
            clock(60, true).act(Action::Kind(ExcursionKind::Clock)).1,
            None
        );
    }
}

//! One automation on several resources at once.
//!
//! Each resource gets a run of its own, with its own record. This is the
//! order they go in: a few at a time, the others waiting for one to end,
//! and one that fails does not stop the rest. It starts nothing itself:
//! whoever runs them asks [`Batch::start_next`] what to start, and says how each
//! one [ended](Batch::finish).

use std::fmt;

/// How many runs of a batch go at the same time unless the settings say
/// otherwise. Each is a process, a terminal and a connection to the
/// cluster, and a run in the cluster is a pod or an exec the API server
/// carries.
pub const CONCURRENCY: usize = 4;

/// The most runs of a batch that the settings can let go at the same
/// time.
pub const MOST: usize = 16;

/// The choices the settings offer.
pub const CHOICES: [usize; 5] = [1, 2, 4, 8, 16];

/// What a number of runs at a time from the settings comes to: at least
/// one, [`MOST`] at most.
pub fn limit(wanted: usize) -> usize {
    wanted.clamp(1, MOST)
}

/// Where the run on one resource stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not started yet: others run.
    Waiting,
    Running,
    Succeeded,
    /// It ended badly, or could not start.
    Failed,
    /// The user stopped it, or gave it up before it started.
    Stopped,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Waiting => "Waiting",
            State::Running => "Running",
            State::Succeeded => "Succeeded",
            State::Failed => "Failed",
            State::Stopped => "Stopped",
        }
    }

    /// Whether nothing more will happen to it.
    pub fn is_over(self) -> bool {
        !matches!(self, State::Waiting | State::Running)
    }
}

/// The runs of one automation on several resources, by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    states: Vec<State>,
    limit: usize,
}

impl Batch {
    /// A batch of `count` runs, none started, of which `limit` (one at
    /// least) may go at the same time.
    pub fn new(count: usize, limit: usize) -> Self {
        Self { states: vec![State::Waiting; count], limit: limit.max(1) }
    }

    /// Let this many run at the same time from now on. Runs that go on
    /// are not stopped by a smaller number: no new one starts until
    /// there is room again.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.max(1);
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    pub fn state(&self, index: usize) -> Option<State> {
        self.states.get(index).copied()
    }

    fn count(&self, state: State) -> usize {
        self.states.iter().filter(|held| **held == state).count()
    }

    /// The next run to start, when one waits and there is room for it.
    /// It counts as running from now on: call this until it gives `None`.
    pub fn start_next(&mut self) -> Option<usize> {
        if self.count(State::Running) >= self.limit {
            return None;
        }
        let index = self.states.iter().position(|state| *state == State::Waiting)?;
        self.states[index] = State::Running;
        Some(index)
    }

    /// A run ended, well or badly; or it could not be started at all,
    /// which is a failure of that one alone. A run that was stopped stays
    /// stopped.
    pub fn finish(&mut self, index: usize, succeeded: bool) {
        if let Some(state @ (State::Waiting | State::Running)) = self.states.get_mut(index) {
            *state = if succeeded { State::Succeeded } else { State::Failed };
        }
    }

    /// The user stopped a run, or gave it up before it started.
    pub fn stop(&mut self, index: usize) {
        if let Some(state @ (State::Waiting | State::Running)) = self.states.get_mut(index) {
            *state = State::Stopped;
        }
    }

    /// Give up the runs that have not started. Those that run go on.
    pub fn stop_waiting(&mut self) {
        for state in &mut self.states {
            if *state == State::Waiting {
                *state = State::Stopped;
            }
        }
    }

    /// Whether every run is over.
    pub fn is_done(&self) -> bool {
        self.states.iter().all(|state| state.is_over())
    }

    pub fn summary(&self) -> Summary {
        Summary::of(self.states.iter().copied())
    }
}

/// How the runs of a batch stand, in numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    pub waiting: usize,
    pub running: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub stopped: usize,
}

impl Summary {
    pub fn of(states: impl IntoIterator<Item = State>) -> Self {
        let mut summary = Self::default();
        for state in states {
            match state {
                State::Waiting => summary.waiting += 1,
                State::Running => summary.running += 1,
                State::Succeeded => summary.succeeded += 1,
                State::Failed => summary.failed += 1,
                State::Stopped => summary.stopped += 1,
            }
        }
        summary
    }

    pub fn total(&self) -> usize {
        self.waiting + self.running + self.succeeded + self.failed + self.stopped
    }

    /// Whether every run is over.
    pub fn is_done(&self) -> bool {
        self.waiting + self.running == 0
    }

    /// Whether every run is over and ended well.
    pub fn succeeded(&self) -> bool {
        self.succeeded == self.total()
    }

    /// The batch as one state: running while any run is not over, then
    /// failed when any failed, stopped when any was stopped, else
    /// succeeded.
    pub fn state(&self) -> State {
        match self {
            Summary { running: 1.., .. } | Summary { waiting: 1.., .. } => State::Running,
            Summary { failed: 1.., .. } => State::Failed,
            Summary { stopped: 1.., .. } => State::Stopped,
            _ => State::Succeeded,
        }
    }
}

/// "3 succeeded, 1 failed, 2 running, 4 waiting": what there is none of
/// is left out, what went wrong is not.
impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts = [
            (self.succeeded, "succeeded"),
            (self.failed, "failed"),
            (self.stopped, "stopped"),
            (self.running, "running"),
            (self.waiting, "waiting"),
        ];
        let said: Vec<String> =
            parts.iter().filter(|(count, _)| *count > 0).map(|(count, word)| format!("{count} {word}")).collect();
        if said.is_empty() { f.write_str("nothing to run") } else { f.write_str(&said.join(", ")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Start whatever may start: the positions, in order.
    fn started(batch: &mut Batch) -> Vec<usize> {
        std::iter::from_fn(|| batch.start_next()).collect()
    }

    #[test]
    fn a_few_run_at_a_time_and_the_rest_wait_their_turn() {
        let mut batch = Batch::new(6, 2);
        assert_eq!(batch.summary().to_string(), "6 waiting");
        assert_eq!(started(&mut batch), [0, 1], "two at a time");
        assert_eq!(batch.start_next(), None, "asking again starts nothing more");
        assert_eq!(batch.summary().to_string(), "2 running, 4 waiting");

        // One ends: one starts, in order.
        batch.finish(1, true);
        assert_eq!(started(&mut batch), [2]);
        batch.finish(0, true);
        batch.finish(2, true);
        assert_eq!(started(&mut batch), [3, 4]);
        assert!(!batch.is_done());
        batch.finish(3, true);
        batch.finish(4, true);
        assert_eq!(started(&mut batch), [5]);
        batch.finish(5, true);
        assert_eq!(started(&mut batch), [] as [usize; 0]);
        assert!(batch.is_done() && batch.summary().succeeded());
        assert_eq!(batch.summary().to_string(), "6 succeeded");
        assert_eq!(batch.summary().state(), State::Succeeded);
    }

    #[test]
    fn one_that_fails_does_not_stop_the_others() {
        let mut batch = Batch::new(4, 2);
        // The second could not even be planned: it fails before it starts.
        batch.finish(1, false);
        assert_eq!(started(&mut batch), [0, 2], "the failed one takes no place");
        batch.finish(0, false);
        assert_eq!(started(&mut batch), [3], "a failure makes room like a success");
        assert_eq!(batch.summary().state(), State::Running, "not over while one runs");
        batch.finish(2, true);
        batch.finish(3, true);
        let summary = batch.summary();
        assert_eq!((summary.succeeded, summary.failed, summary.total()), (2, 2, 4));
        assert_eq!(summary.to_string(), "2 succeeded, 2 failed");
        assert!(summary.is_done() && !summary.succeeded());
        assert_eq!(summary.state(), State::Failed);
        assert_eq!(
            (0..4).map(|at| batch.state(at).unwrap()).collect::<Vec<_>>(),
            [State::Failed, State::Failed, State::Succeeded, State::Succeeded]
        );
    }

    #[test]
    fn stopping_ends_one_run_or_gives_up_those_that_wait() {
        let mut batch = Batch::new(5, 2);
        assert_eq!(started(&mut batch), [0, 1]);
        // One run is stopped: the next takes its place.
        batch.stop(0);
        assert_eq!(started(&mut batch), [2]);
        // Its record, read later, does not turn it into something else.
        batch.finish(0, false);
        assert_eq!(batch.state(0), Some(State::Stopped));
        // The rest is given up: what runs goes on to its end.
        batch.stop_waiting();
        assert_eq!(started(&mut batch), [] as [usize; 0]);
        assert_eq!(batch.summary().to_string(), "3 stopped, 2 running");
        batch.finish(1, true);
        batch.finish(2, true);
        assert!(batch.is_done());
        assert_eq!(batch.summary().to_string(), "2 succeeded, 3 stopped");
        assert_eq!(batch.summary().state(), State::Stopped);
        // Positions that do not exist are nobody's.
        batch.finish(9, true);
        batch.stop(9);
        assert_eq!(batch.state(9), None);
    }

    #[test]
    fn the_number_at_a_time_can_change_while_a_batch_runs() {
        let mut batch = Batch::new(8, 2);
        assert_eq!(started(&mut batch), [0, 1]);
        // More room: more start at once.
        batch.set_limit(4);
        assert_eq!(started(&mut batch), [2, 3]);
        // Less room: what runs goes on, and nothing starts until two of
        // the four have ended.
        batch.set_limit(1);
        assert_eq!(batch.limit(), 1);
        batch.finish(0, true);
        batch.finish(1, true);
        batch.finish(2, true);
        assert_eq!(started(&mut batch), [] as [usize; 0], "one still runs");
        batch.finish(3, true);
        assert_eq!(started(&mut batch), [4]);
        // What the settings hold is brought within what can be chosen.
        assert_eq!((limit(0), limit(3), limit(400)), (1, 3, MOST));
        assert!(CHOICES.contains(&CONCURRENCY) && CHOICES.iter().all(|choice| limit(*choice) == *choice));
    }

    #[test]
    fn a_batch_always_lets_one_run_and_an_empty_one_is_done() {
        let mut batch = Batch::new(2, 0);
        assert_eq!(started(&mut batch), [0], "a limit of none is a limit of one");
        let mut none = Batch::new(0, CONCURRENCY);
        assert!(none.is_empty() && none.is_done());
        assert_eq!(none.start_next(), None);
        assert_eq!(none.summary().to_string(), "nothing to run");
        // More room than runs: all start.
        let mut small = Batch::new(3, CONCURRENCY);
        assert_eq!(started(&mut small), [0, 1, 2]);
        assert_eq!(small.len(), 3);
    }
}

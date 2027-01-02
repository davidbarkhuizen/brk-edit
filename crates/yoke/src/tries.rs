//! When a request that failed is sent again.

use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use yoke_llm::{Again, Failure};

/// The first pause. It goes up from there.
pub const PAUSE: Duration = Duration::from_secs(2);

/// The pauses, each as so many of the first one. The last one stays.
const PAUSES: [u32; 6] = [1, 2, 4, 8, 15, 30];

/// So many tries in a row may break off. Each may cost money, and the reason
/// may be in the request.
const BROKEN: u32 = 5;

/// How the same request has failed since the last whole reply.
#[derive(Clone, Debug, Default)]
pub struct Tries {
    pub count: usize,
    broken: u32,
    since: Option<Instant>,
}

impl Tries {
    /// How long to wait before the next one, or why there is none.
    pub fn after(&mut self, failure: &Failure, first: Duration) -> Result<Duration, String> {
        let Again::Later(asked) = failure.again else {
            return Err(failure.why.clone());
        };
        self.since.get_or_insert_with(Instant::now);
        self.broken += u32::from(failure.broken);
        if self.broken >= BROKEN {
            return Err(format!("{}, {BROKEN} times in a row", failure.why));
        }
        let pause = first * PAUSES[self.count.min(PAUSES.len() - 1)];
        self.count += 1;
        Ok(asked.map_or(pause, |asked| asked.max(pause)))
    }

    /// How long it has not worked.
    pub fn time(&self) -> Duration {
        self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }
}

/// Does something after a pause, unless what this returns is dropped before.
pub fn later(pause: Duration, again: impl FnOnce() + Send + 'static) -> Sender<()> {
    let (wake, woken) = channel();
    thread::spawn(move || {
        if woken.recv_timeout(pause) == Err(RecvTimeoutError::Timeout) {
            again();
        }
    });
    wake
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(again: Again, broken: bool) -> Failure {
        let why = "gone".into();
        Failure { why, again, broken }
    }

    #[test]
    fn pauses_grow_and_have_no_end() {
        let mut tries = Tries::default();
        let passing = failure(Again::Later(None), false);
        let pauses = (0..500).map(|_| tries.after(&passing, PAUSE).unwrap().as_secs());
        let pauses: Vec<_> = pauses.collect();
        assert_eq!(pauses[..8], [2, 4, 8, 16, 30, 60, 60, 60]);
        assert!(pauses[8..].iter().all(|pause| *pause == 60));
        assert_eq!(tries.count, 500);
        // The server knows better, but not that less is enough.
        let asks = |seconds| failure(Again::Later(Some(Duration::from_secs(seconds))), false);
        let wait = |tries: &mut Tries, seconds| tries.after(&asks(seconds), PAUSE).unwrap();
        assert_eq!(wait(&mut tries, 5), Duration::from_secs(60));
        assert_eq!(wait(&mut tries, 600), Duration::from_secs(600));
        assert_eq!(
            tries.after(&failure(Again::Never, false), PAUSE),
            Err("gone".into())
        );
    }

    #[test]
    fn replies_that_break_off_are_not_asked_for_without_end() {
        let mut tries = Tries::default();
        let broken = failure(Again::Later(None), true);
        for _ in 1..BROKEN {
            assert!(tries.after(&broken, PAUSE).is_ok());
            // This costs nothing, and so does not count.
            let refused = failure(Again::Later(None), false);
            assert!(tries.after(&refused, PAUSE).is_ok());
        }
        let end = tries.after(&broken, PAUSE).unwrap_err();
        assert_eq!(end, "gone, 5 times in a row");
    }
}

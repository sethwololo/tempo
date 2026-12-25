//! Whether the card is there. A lost card does not come back within a run: what is left to do is to
//! say so once, with what is known, and to ask nothing of it any more.

use std::sync::atomic::{AtomicU8, Ordering};

/// How it stands with the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Health {
    Running,
    /// It is gone; whoever saw it first is about to say so.
    Lost,
    /// It is gone, and that was said.
    Reported,
}

/// [`Health`] for all threads. It goes one way only.
pub struct CardHealth(AtomicU8);

impl Default for CardHealth {
    fn default() -> Self {
        CardHealth(AtomicU8::new(Health::Running as u8))
    }
}

impl CardHealth {
    pub fn now(&self) -> Health {
        match self.0.load(Ordering::Acquire) {
            0 => Health::Running,
            1 => Health::Lost,
            _ => Health::Reported,
        }
    }

    pub fn runs(&self) -> bool {
        self.now() == Health::Running
    }

    /// The card is gone. True for the one caller who is to say so, and then calls
    /// [`Self::reported`].
    pub fn lost(&self) -> bool {
        self.goes(Health::Running, Health::Lost)
    }

    pub fn reported(&self) {
        self.goes(Health::Lost, Health::Reported);
    }

    fn goes(&self, from: Health, to: Health) -> bool {
        let (from, to) = (from as u8, to as u8);
        self.0
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_card_is_reported_once_and_stays_lost() {
        let health = CardHealth::default();
        health.reported();
        assert!(health.runs(), "nothing was lost yet");
        let first: Vec<bool> = std::thread::scope(|threads| {
            let all: Vec<_> = (0..8).map(|_| threads.spawn(|| health.lost())).collect();
            all.into_iter()
                .map(|t| t.join().expect("a thread"))
                .collect()
        });
        assert_eq!(first.iter().filter(|&&f| f).count(), 1);
        assert_eq!(health.now(), Health::Lost);
        health.reported();
        assert!(!health.lost());
        assert_eq!(health.now(), Health::Reported);
    }
}

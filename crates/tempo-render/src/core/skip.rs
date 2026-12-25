//! Work the card's side cannot do is left out and counted, and the frame goes on (docs/
//! architecture.md, principle 2).

/// Why a draw, a dispatch or a copy was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SkipReason {
    /// The engine set no program.
    NoProgram,
    /// Its pipeline is still being made.
    PipelineNotReady,
    /// The driver refused its pipeline.
    PipelineRefused,
    /// Its programs read from somewhere nobody said where it is.
    NoArgument,
    /// Its programs read more of a buffer by its address than the buffer has.
    ShortBuffer,
    /// It uses a texture or a buffer that is not there any more.
    ObjectGone,
    /// It asks for more memory of the frame than there is.
    NoFrameMemory,
    /// The card is lost: nothing is recorded any more.
    CardLost,
}

impl SkipReason {
    pub const ALL: [SkipReason; 8] = [
        SkipReason::NoProgram,
        SkipReason::PipelineNotReady,
        SkipReason::PipelineRefused,
        SkipReason::NoArgument,
        SkipReason::ShortBuffer,
        SkipReason::ObjectGone,
        SkipReason::NoFrameMemory,
        SkipReason::CardLost,
    ];

    pub const fn text(self) -> &'static str {
        match self {
            SkipReason::NoProgram => "no program set",
            SkipReason::PipelineNotReady => "its pipeline is still being made",
            SkipReason::PipelineRefused => "the driver refused its pipeline",
            SkipReason::NoArgument => "its programs read from nowhere",
            SkipReason::ShortBuffer => "a buffer ends before what is read of it",
            SkipReason::ObjectGone => "a texture or a buffer it uses is gone",
            SkipReason::NoFrameMemory => "the frame's memory is full",
            SkipReason::CardLost => "the card is lost",
        }
    }
}

/// How much was left out, by reason. Each recorder has its own and hands it in when its list
/// ends: a count all recorders share would be an exchange between processors at each draw
/// (docs/notes/locks-on-the-recording-path.md).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skips([u64; SkipReason::ALL.len()]);

impl Skips {
    pub fn count(&mut self, reason: SkipReason) {
        self.0[reason as usize] += 1;
    }

    pub fn of(&self, reason: SkipReason) -> u64 {
        self.0[reason as usize]
    }

    pub fn total(&self) -> u64 {
        self.0.iter().sum()
    }

    /// Takes in what another counted, and leaves it empty.
    pub fn take_in(&mut self, other: &mut Skips) {
        for (mine, theirs) in self.0.iter_mut().zip(&mut other.0) {
            *mine += std::mem::take(theirs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_is_handed_in_once() {
        let mut frame = Skips::default();
        let mut list = Skips::default();
        list.count(SkipReason::PipelineNotReady);
        list.count(SkipReason::PipelineNotReady);
        list.count(SkipReason::ObjectGone);
        frame.take_in(&mut list);
        frame.take_in(&mut list);
        assert_eq!(frame.of(SkipReason::PipelineNotReady), 2);
        assert_eq!(frame.total(), 3);
        assert_eq!(list, Skips::default());
    }
}

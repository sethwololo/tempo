//! The part of a context that is about its queue: the engine's open list, and the barriers that
//! wait for the next command.
//!
//! The places are from CoinTosser (GPL-3.0-or-later, `crates/hustler-pc/src/render/engine.rs`,
//! `recorder.rs`), for the build [`super::functions::BUILD`].

use super::calls::Engine;
use super::context::{Context, read};

/// Places in the block.
mod at {
    pub const LIST: usize = 0x48;
    /// Groups of barriers as the console's API takes them, their number, and the room that the
    /// barriers themselves take behind them.
    pub const GROUPS: usize = 0xA0;
    pub const GROUPS_COUNT: usize = 0x1_B1A0;
    pub const GROUPS_ROOM: usize = 0x1_B1B0;
}

/// A barrier of the engine's, as it stands in a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Barrier {
    Texture {
        /// The API's layouts, before and after.
        layouts: [u32; 2],
        /// The title's API object.
        object: usize,
        /// The API's range of parts.
        parts: [u32; 6],
    },
    /// Buffers, or all memory: what was written before is read next.
    Memory,
}

/// A context's block for its queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Block {
    address: usize,
    pub compute_queue: bool,
}

impl Block {
    /// How far into a context its block lies: a graphics context's, a compute queue's.
    const PLACE: [usize; 2] = [0x1_2780, 0x1_2300];

    pub fn of(context: Context, compute_queue: bool) -> Block {
        Block {
            address: context.address() + Self::PLACE[usize::from(compute_queue)],
            compute_queue,
        }
    }

    /// The context a block is of, by the address the engine's functions are given.
    ///
    /// # Safety
    /// As [`Context::new`], of the context the block at `address` is in.
    pub const unsafe fn context_of(address: usize, compute_queue: bool) -> Context {
        // SAFETY: the caller's.
        unsafe { Context::new(address - Self::PLACE[compute_queue as usize]) }
    }

    fn get<T: Copy>(self, place: usize) -> T {
        // SAFETY: inside the context this block is of, whose thread this is.
        unsafe { read(self.address + place) }
    }

    /// The API object of the engine's open list, 0 for none.
    pub fn list(self) -> usize {
        self.get(at::LIST)
    }

    /// The same, opened by the engine if none was.
    ///
    /// # Safety
    /// `engine` is that of the context's image.
    pub unsafe fn open_list(self, engine: &Engine) -> usize {
        if self.list() == 0 {
            // SAFETY: the caller's; there is no open list.
            unsafe { engine.take_list(self.address, self.compute_queue) };
        }
        self.list()
    }

    /// Takes the barriers that wait: the engine's own functions find none any more.
    pub fn take_barriers(self, mut each: impl FnMut(Barrier)) {
        const TEXTURES: u32 = 1;
        let groups = self.get::<u32>(at::GROUPS_COUNT) as usize;
        if groups == 0 {
            return;
        }
        for group in (0..groups).map(|i| at::GROUPS + 16 * i) {
            let [kind, count]: [u32; 2] = self.get(group);
            if kind != TEXTURES {
                each(Barrier::Memory);
                continue;
            }
            let records: usize = self.get(group + 8);
            for record in (0..count as usize).map(|i| records + 64 * i) {
                // SAFETY: a barrier of the engine's, in the group it has just written.
                each(unsafe {
                    Barrier::Texture {
                        layouts: read(record + 16),
                        object: read(record + 24),
                        parts: read(record + 32),
                    }
                });
            }
        }
        // SAFETY: as above; the engine's own functions leave these so when the groups are used.
        unsafe {
            ((self.address + at::GROUPS_COUNT) as *mut [u64; 2]).write_unaligned([0; 2]);
            ((self.address + at::GROUPS_ROOM) as *mut u64).write_unaligned(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::calls::tests::Stand;
    use super::super::context::tests::Made;
    use super::*;

    #[test]
    fn barriers_that_wait_are_taken_once() {
        let mut barriers = [[0u32; 16]; 2];
        for (i, b) in barriers.iter_mut().enumerate() {
            let i = i as u32;
            (b[4], b[5], b[6]) = (i, 3, 0x100 + i);
            b[8..14].copy_from_slice(&[i, 1, 0, 1, 0, 1]);
        }
        let groups = 0x1_2780 + at::GROUPS;
        let mut made = Made::new()
            .with(groups, [1u32, 2])
            .with(groups + 8, barriers.as_ptr() as usize)
            .with(groups + 16, [2u32, 1])
            .with(0x1_2780 + at::GROUPS_COUNT, 2u32);
        let block = Block::of(made.context(), false);
        let mut all = Vec::new();
        block.take_barriers(|b| all.push(b));
        let texture = |i: u32| Barrier::Texture {
            layouts: [i, 3],
            object: 0x100 + i as usize,
            parts: [i, 1, 0, 1, 0, 1],
        };
        assert_eq!(all, [texture(0), texture(1), Barrier::Memory]);
        block.take_barriers(|b| panic!("{b:?} is there still"));
    }

    #[test]
    fn a_block_is_known_from_its_context_and_the_other_way_round() {
        let mut made = Made::new().with(0x1_2300 + at::LIST, 0x77usize);
        let context = made.context();
        for compute_queue in [false, true] {
            let block = Block::of(context, compute_queue);
            // SAFETY: the block just made of this context.
            let of = unsafe { Block::context_of(block.address, compute_queue) };
            assert_eq!(of, context);
        }
        let (graphics, compute) = (Block::of(context, false), Block::of(context, true));
        assert_eq!((graphics.list(), compute.list()), (0, 0x77));
        let stand = Stand::new();
        // SAFETY: a stand-in for the engine, which opens none.
        let opened = unsafe { [graphics, compute].map(|b| b.open_list(&stand.engine())) };
        assert_eq!(opened, [0, 0x77]);
    }
}

//! What of the engine stays in use: a few of its functions, which we call as it does, and its
//! variables, which we read.
//!
//! The addresses and signatures are from CoinTosser (GPL-3.0-or-later,
//! `crates/hustler-pc/src/render/engine.rs`), for the build [`super::functions::BUILD`].

use super::bindings::Shows;
use super::context::{Context, IndexBuffer, bits, index_buffer, read};
use crate::core::TitleAddress;

/// Offsets in the image.
mod rva {
    /// Opens a list of the engine's for a context's queue (graphics, compute).
    pub const TAKE_LIST: [usize; 2] = [0x18_8430, 0x247_4A90];
    /// Brings the bytes a slot has to the card and makes their view: what is read and constants,
    /// for a graphics context and then for a compute queue's.
    pub const BRING: [usize; 4] = [0x4D9_F1F0, 0x4D9_F500, 0x4EE_CB20, 0x4EE_CB30];
    pub const PIPELINE: usize = 0xB5_A5D0;
    pub const ADDRESS_OF: usize = 0x4EC_C8F0;
    /// The address of the first of the engine's lasting records, and what lies between the
    /// processor's and the card's address of one.
    pub const VIEWS: usize = 0x75E_7398;
    pub const VIEWS_DELTA: usize = 0x75E_73B0;
    /// The records that stand for nothing: of what is read and written by kind, of constants.
    pub const EMPTY: [usize; 3] = [0x75E_7540, 0x75E_7570, 0x75E_7598];
    pub const DEPTH_STATES: usize = 0x75A_58D0;
    pub const QUAD_INDICES: usize = 0x75E_77C8;
    pub const FAN_INDICES: usize = 0x75E_77D0;
}

/// The bytes of a view's record.
pub const RECORD: u64 = 32;

type TakeList = extern "system" fn(usize);
type Bring = extern "system" fn(usize, usize, usize, usize) -> usize;
type FindPipeline = extern "system" fn(*const u8, u8) -> usize;
type AddressOf = extern "system" fn(usize) -> u64;

/// The engine, in the image of one build.
#[derive(Clone, Copy)]
pub struct Engine {
    take_list: [TakeList; 2],
    bring: [Bring; 4],
    find_pipeline: FindPipeline,
    address_of: AddressOf,
    /// Addresses of variables.
    views: usize,
    views_delta: usize,
    empty: [usize; 3],
    depth_states: usize,
    quad_indices: usize,
    fan_indices: usize,
}

impl Engine {
    /// # Safety
    /// The image at `base` is of the build [`super::functions::BUILD`] and stays there.
    pub unsafe fn of_image(base: usize) -> Engine {
        // SAFETY: functions of that build with these signatures.
        unsafe {
            Engine {
                take_list: rva::TAKE_LIST.map(|at| std::mem::transmute(base + at)),
                bring: rva::BRING.map(|at| std::mem::transmute(base + at)),
                find_pipeline: std::mem::transmute::<usize, FindPipeline>(base + rva::PIPELINE),
                address_of: std::mem::transmute::<usize, AddressOf>(base + rva::ADDRESS_OF),
                views: base + rva::VIEWS,
                views_delta: base + rva::VIEWS_DELTA,
                empty: rva::EMPTY.map(|at| base + at),
                depth_states: base + rva::DEPTH_STATES,
                quad_indices: base + rva::QUAD_INDICES,
                fan_indices: base + rva::FAN_INDICES,
            }
        }
    }

    /// Has the engine open a list for the queue `block` records for.
    ///
    /// # Safety
    /// `block` is one of a context of the engine's whose thread this is, without an open list.
    pub(super) unsafe fn take_list(&self, block: usize, compute_queue: bool) {
        self.take_list[usize::from(compute_queue)](block);
    }

    /// Brings the bytes that wait in a slot to the card; the object the slot has from now on.
    ///
    /// # Safety
    /// The slot is one of this context and has so many bytes waiting at `from`.
    pub(super) unsafe fn bring(
        &self,
        context: Context,
        compute_queue: bool,
        constants: bool,
        slot: usize,
        from: usize,
        bytes: usize,
    ) -> usize {
        let which = 2 * usize::from(compute_queue) + usize::from(constants);
        self.bring[which](context.address(), slot, from, bytes)
    }

    /// The record of a view that stands for nothing: `which` of them by the engine's number.
    ///
    /// # Safety
    /// The engine has made them, which it does before it records anything.
    pub(super) unsafe fn empty_view(&self, shows: Shows, which: u8) -> u64 {
        let (kind, which) = match shows {
            Shows::Read => (0, which),
            Shows::Written => (1, which),
            Shows::Constants => (2, 0),
        };
        // SAFETY: the caller's; the engine's own table of them.
        unsafe { read(self.empty[kind] + 8 * usize::from(which)) }
    }

    /// Which of the engine's lasting views a record is (its place in the heap); `None` for one
    /// made for this frame.
    pub fn lasting(&self, record: u64) -> Option<u32> {
        // SAFETY: a variable of the engine's, set before it records anything.
        let first: u64 = unsafe { read(self.views) };
        place(record, first)
    }

    /// The first view of a table that is ready, by the address the engine would give the card.
    pub fn ready_table(&self, table: u64) -> Option<u32> {
        // SAFETY: variables of the engine's, set before it records anything.
        let (first, delta): (u64, u64) = unsafe { (read(self.views), read(self.views_delta)) };
        place(table.wrapping_sub(delta), first)
    }

    /// Where the first record of a table that is ready lies, by the address the engine would give
    /// the card.
    pub fn ready_records(&self, table: u64) -> u64 {
        // SAFETY: a variable of the engine's, set before it records anything.
        table.wrapping_sub(unsafe { read::<u64>(self.views_delta) })
    }

    /// The record of lasting view `n`.
    pub fn record_of(&self, n: u32) -> u64 {
        // SAFETY: as above.
        unsafe { read::<u64>(self.views) + RECORD * u64::from(n) }
    }

    /// The engine's record of the pipeline of a context's draws, 0 for none. `raised` is what was
    /// raised for the draw, `last` what this gave for the one before.
    pub fn pipeline(&self, context: Context, raised: u64, last: usize) -> usize {
        let named = context.pipeline_named();
        if named != 0 {
            return named;
        }
        if raised & bits::PIPELINE == 0 && last != 0 {
            return last;
        }
        let key = context.pipeline_key();
        (self.find_pipeline)(key.0.as_ptr(), context.pipeline_wait())
    }

    /// The title's API object of a pipeline of the engine's, 0 while it has none. Where the
    /// context says to wait for one that is being made, this waits.
    ///
    /// # Safety
    /// `pipeline` is a record [`Self::pipeline`] gave.
    pub unsafe fn pipeline_object(&self, context: Context, pipeline: usize) -> usize {
        if pipeline == 0 {
            return 0;
        }
        // SAFETY: the caller's.
        unsafe {
            if context.pipeline_wait() == 1 {
                while read_now::<i8>(pipeline + 0x1D) >= 0 && context.waits_for_pipelines() {
                    std::thread::yield_now();
                }
            }
            read_now(pipeline + 0x38)
        }
    }

    /// The title's API object of the pipeline of a context's dispatches, 0 where the engine has
    /// set none or has not made it yet.
    pub fn dispatch_object(&self, context: Context) -> usize {
        const STANDS: u64 = 0x300_0000_0000_0000;
        const NOT_MADE: u64 = 0x200_0000_0000_0000;
        let program = context.program();
        // SAFETY: the engine's record of the program its context has set.
        unsafe {
            if program == 0 || read::<u64>(program + 0x50) & STANDS == NOT_MADE {
                0
            } else {
                read_now(program + 0x120)
            }
        }
    }

    /// The bounds depth is tested against by the engine's depth state of this number; 0 to 1 where
    /// it tests against none.
    pub fn depth_bounds(&self, state: u16, bounds: [f32; 2]) -> [f32; 2] {
        // SAFETY: the engine's table, which has a state for every number it gives.
        let tests = unsafe {
            let state: usize = read(self.depth_states + 8 * usize::from(state));
            state != 0 && read::<u32>(state + 0x44) != 0
        };
        if tests { bounds } else { [0.0, 1.0] }
    }

    /// The indices the engine draws fans and quads with.
    pub fn fan_indices(&self) -> Option<IndexBuffer> {
        // SAFETY: a variable of the engine's with one of its index buffers.
        unsafe { index_buffer(read(self.fan_indices)) }
    }

    pub fn quad_indices(&self) -> Option<IndexBuffer> {
        // SAFETY: as above.
        unsafe { index_buffer(read(self.quad_indices)) }
    }

    /// Where the bytes of a buffer object of the engine's begin.
    ///
    /// # Safety
    /// `object` is one.
    pub unsafe fn address_of(&self, object: usize) -> TitleAddress {
        // SAFETY: the caller's. (Some lie inside a buffer of the API's they share.)
        let within = unsafe {
            if read::<u16>(object + 0x10) & 0x2040 != 0 {
                read::<u32>(object + 0x14)
            } else {
                0
            }
        };
        TitleAddress((self.address_of)(object) + u64::from(within))
    }
}

/// A word another thread of the engine's may be writing.
///
/// # Safety
/// As [`read`]; `place` is aligned for a `T`.
unsafe fn read_now<T: Copy>(place: usize) -> T {
    // SAFETY: the caller's.
    unsafe { (place as *const T).read_volatile() }
}

/// The engine's views, one after the other from `first` on.
fn place(record: u64, first: u64) -> Option<u32> {
    let place = record.wrapping_sub(first) / RECORD;
    (place < u64::from(tempo_shader::emit::renderer::ENGINE_VIEWS)).then_some(place as u32)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::context::tests::Made;
    use super::*;
    use std::cell::RefCell;

    type Brought = (bool, bool, usize, usize, usize);

    thread_local! {
        static BROUGHT: RefCell<Vec<Brought>> = const { RefCell::new(Vec::new()) };
        static ASKED: RefCell<Vec<([u8; 32], u8)>> = const { RefCell::new(Vec::new()) };
    }

    /// Stands in for the engine: functions that note how they are called, and variables.
    pub(crate) struct Stand {
        views: Box<[u64; 2]>,
        empty: Box<[u64; 15]>,
        depth_states: Vec<usize>,
        fans: Box<usize>,
        /// What the variables above point to.
        _state: Box<[u32; 32]>,
    }

    extern "system" fn bring<const ASYNC: bool, const CONSTANTS: bool>(
        _: usize,
        slot: usize,
        from: usize,
        bytes: usize,
    ) -> usize {
        /// The object the slot has then: only where its record is counts.
        static OBJECT: [u64; 8] = [Stand::BROUGHT; 8];
        BROUGHT.with_borrow_mut(|b| b.push((ASYNC, CONSTANTS, slot, from, bytes)));
        OBJECT.as_ptr() as usize
    }

    extern "system" fn find(key: *const u8, wait: u8) -> usize {
        // SAFETY: a key is 32 bytes.
        let key = unsafe { *key.cast::<[u8; 32]>() };
        ASKED.with_borrow_mut(|a| a.push((key, wait)));
        0x4242
    }

    extern "system" fn nothing(_: usize) {}
    extern "system" fn address_of(object: usize) -> u64 {
        // SAFETY: the test's object.
        unsafe { read(object + 0x38) }
    }

    impl Stand {
        /// The record of a slot that was brought.
        pub(crate) const BROUGHT: u64 = 0xB00;

        pub(crate) fn new() -> Stand {
            let mut state = Box::new([0u32; 32]);
            state[0x44 / 4] = 1;
            Stand {
                views: Box::new([0x10_0000, 0x7_0000]),
                empty: Box::new(std::array::from_fn(|i| 0xE00 + i as u64)),
                depth_states: vec![0, state.as_ptr() as usize],
                fans: Box::new(0),
                _state: state,
            }
        }

        pub(crate) fn engine(&self) -> Engine {
            let empty = self.empty.as_ptr() as usize;
            Engine {
                take_list: [nothing; 2],
                bring: [
                    bring::<false, false>,
                    bring::<false, true>,
                    bring::<true, false>,
                    bring::<true, true>,
                ],
                find_pipeline: find,
                address_of,
                views: self.views.as_ptr() as usize,
                views_delta: self.views.as_ptr() as usize + 8,
                empty: [empty, empty + 40, empty + 80],
                depth_states: self.depth_states.as_ptr() as usize,
                quad_indices: &raw const *self.fans as usize,
                fan_indices: &raw const *self.fans as usize,
            }
        }

        pub(crate) fn empty(&self, shows: Shows, which: usize) -> u64 {
            let kind = [Shows::Read, Shows::Written, Shows::Constants];
            self.empty[5 * kind.iter().position(|&k| k == shows).unwrap() + which]
        }

        pub(crate) fn take_brought() -> Vec<Brought> {
            BROUGHT.take()
        }
    }

    #[test]
    fn a_record_of_the_engines_heap_is_known_by_its_place() {
        let stand = Stand::new();
        let engine = stand.engine();
        assert_eq!(engine.lasting(0x10_0000), Some(0));
        assert_eq!(engine.lasting(engine.record_of(77)), Some(77));
        assert_eq!(engine.lasting(0xF_FFE0), None);
        let behind = engine.record_of(tempo_shader::emit::renderer::ENGINE_VIEWS);
        assert_eq!(engine.lasting(behind), None);
        assert_eq!(engine.ready_table(0x17_0000 + 32 * 9), Some(9));
    }

    #[test]
    fn a_pipeline_is_looked_up_when_the_state_it_hangs_on_changed() {
        let stand = Stand::new();
        let engine = stand.engine();
        ASKED.take();
        let mut made = Made::new();
        let context = made.context();
        assert_eq!(engine.pipeline(context, 0, 0), 0x4242);
        assert_eq!(engine.pipeline(context, 1, 0x99), 0x99);
        assert_eq!(engine.pipeline(context, bits::PIPELINE, 0x99), 0x4242);
        assert_eq!(ASKED.take().len(), 2);
        // One a pass names itself comes before all.
        let mut made = Made::new().with(0x1_2330, 0x55usize);
        assert_eq!(engine.pipeline(made.context(), bits::PIPELINE, 0x99), 0x55);
        assert!(ASKED.take().is_empty());
    }

    #[test]
    fn a_depth_state_says_whether_it_tests_against_bounds() {
        let stand = Stand::new();
        let engine = stand.engine();
        assert_eq!(engine.depth_bounds(0, [0.25, 0.5]), [0.0, 1.0]);
        assert_eq!(engine.depth_bounds(1, [0.25, 0.5]), [0.25, 0.5]);
    }

    #[test]
    fn a_buffer_may_begin_inside_the_apis() {
        let stand = Stand::new();
        let engine = stand.engine();
        let mut object = [0u32; 16];
        (object[14], object[5]) = (0x9000, 0x40);
        // SAFETY: an object as the stand-in reads it.
        let at = |object: &[u32; 16]| unsafe { engine.address_of(object.as_ptr() as usize).0 };
        assert_eq!(at(&object), 0x9000);
        object[4] = 0x40;
        assert_eq!(at(&object), 0x9040);
    }
}

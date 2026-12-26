//! What a context of the engine's holds: the structure one of its threads records into, one for the
//! graphics queue and one for each compute queue, all alike.
//!
//! A pass stores what it wants there and raises bits; the engine's own drawing functions then turn
//! that into the console's commands. Ours stand in for those functions, so all of this is plain
//! reads of what the passes stored. It is the only thing read of a draw: the engine's commands are
//! never made.
//!
//! The places and what they mean are from CoinTosser (GPL-3.0-or-later,
//! `crates/hustler-pc/src/render/engine.rs`, `recorder.rs`), for the build of the title
//! [`super::functions::BUILD`]. Offsets are in bytes from the context's beginning.

use crate::core::{Scissor, TitleAddress, Viewport};

/// Places in a context.
mod at {
    pub const PROGRAM: usize = 0x10;
    pub const RAISED: usize = 0x20;
    pub const STATUS: usize = 0x1_2198;
    pub const WORKED: usize = 0x1_21A4;
    pub const CALLBACK: usize = 0x1_22C0;
    pub const CALLBACK_DATA: usize = 0x1_22C8;
    pub const BLEND_FACTOR: usize = 0x1_2310;
    pub const PROGRAMS_KEY: usize = 0x1_2320;
    pub const PROGRAMS: usize = 0x1_2328;
    pub const PIPELINE: usize = 0x1_2330;
    pub const VIEWPORT: usize = 0x1_2338;
    pub const SCISSOR: usize = 0x1_2350;
    pub const QUAD_MASK: usize = 0x1_2360;
    pub const STENCIL: usize = 0x1_2368;
    pub const RASTER: usize = 0x1_236C;
    pub const DEPTH_STATE: usize = 0x1_236E;
    pub const DEPTH_BOUNDS: usize = 0x1_2370;
    pub const BLEND_STATE: usize = 0x1_2378;
    pub const PIPELINE_BITS: usize = 0x1_237A;
    pub const TOPOLOGY: usize = 0x1_237D;
    pub const FORMATS: usize = 0x1_2410;
    pub const VERTICES: usize = 0x1_2420;
    pub const FOR_DRAWS: usize = 0x1_2520;
    pub const FOR_DISPATCHES: usize = 0x1_2528;
    pub const VERTICES_COUNT: usize = 0x1_2530;
    pub const VERTICES_PLACE: usize = 0x1_2538;
    pub const INDICES: usize = 0x1_2638;
    pub const TARGETS: usize = 0x1_2640;
    pub const DEPTH: usize = 0x1_2680;
    pub const TARGETS_COUNT: usize = 0x1_268C;
    pub const PIPELINE_WAIT: usize = 0x1_26E2;
    pub const PIPELINE_SET: usize = 0x3_2148;
    /// Where each table of a dispatch that was bound last lies, 0: it is to be made again; in a
    /// graphics context, in a compute queue's.
    pub const DISPATCH_TABLES: [usize; 2] = [0x4_79E0, 0x3_1D00];
}

/// Bits a pass raises for what it changed.
pub mod bits {
    /// Those that concern a draw, and a dispatch between draws.
    pub const OF_DRAWS: u64 = 0x3FF_FFFD_FFFF;
    pub const OF_DISPATCHES: u64 = 0x372_0002_F0FF;
    /// Those both have: raised for one when the other used them up.
    pub const OF_BOTH: u64 = 0x70_0000_F0FF;
    pub const TARGETS: u64 = 0x50_0000;
    pub const PIPELINE: u64 = 0x80FD_0000;
    /// Somebody wants to be called before the work.
    pub const CALL_BACK: u64 = 0x300_0000_0000;

    /// The tables bound are to be bound again, as they are.
    pub const TABLES_AGAIN: u64 = 0x2_0000;

    /// What table `i` shows is another.
    pub const fn table(i: usize) -> u64 {
        0x1011 << i
    }
}

/// How the engine numbers its topologies, where the card has no name for one.
pub mod topology {
    /// A rectangle of three corners.
    pub const RECTANGLES: u8 = 0x11;
    pub const FAN: u8 = 6;
    /// Four corners a piece.
    pub const QUADS: u8 = 0x13;
}

/// The three kinds of work a context sets up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pipe {
    Draws,
    /// Dispatches between draws, on the graphics queue.
    Dispatches,
    /// Dispatches in the context of a compute queue.
    Async,
}

/// What was raised for a draw or a dispatch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Raised {
    /// All of it, with what the call back raised.
    pub all: u64,
    /// What was raised before the call back.
    pub before: u64,
}

/// The state of a draw that is neither its programs' nor what they are given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fixed {
    pub viewport: Viewport,
    pub scissor: Scissor,
    pub blend_factor: [f32; 4],
    pub stencil: u8,
    /// The engine's number ([`topology`]).
    pub topology: u8,
    /// Which of its depth states, and the bounds it tests against if that says so.
    pub depth_state: u16,
    pub depth_bounds: [f32; 2],
    /// 16 bits of samples for each of four pixels; all ones where it has none.
    pub quad_mask: u64,
}

/// Vertices, as the engine binds them: where, how many bytes to the buffer's end, how far apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vertices {
    pub at: TitleAddress,
    pub bytes: u32,
    pub step: u32,
}

/// An index buffer of the engine's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexBuffer {
    pub at: TitleAddress,
    pub bytes: u32,
    /// 32 bits each, not 16.
    pub wide: bool,
}

/// What a draw is done into: the addresses of the engine's views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    pub colours: [usize; 8],
    pub count: usize,
    /// 0: none.
    pub depth: usize,
}

/// The state a pipeline of the engine's is looked up by, as its own function wants it.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PipelineKey(pub [u8; 32]);

/// A `T` of the title's.
///
/// # Safety
/// `place` can be read for a `T`, for which any bits will do.
pub(super) unsafe fn read<T: Copy>(place: usize) -> T {
    // SAFETY: the caller's.
    unsafe { (place as *const T).read_unaligned() }
}

/// A context of the engine's, by its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Context(usize);

impl Context {
    /// Bytes of a context this module may touch.
    pub const REACH: usize = 0x4_8000;

    /// # Safety
    /// `address` is a context of the engine's, and the calling thread is the one that records into
    /// it, for as long as what this gives is used. [`Self::REACH`] bytes can be read there.
    pub const unsafe fn new(address: usize) -> Context {
        Context(address)
    }

    pub const fn address(self) -> usize {
        self.0
    }

    pub(super) fn get<T: Copy>(self, place: usize) -> T {
        debug_assert!(place + size_of::<T>() <= Self::REACH);
        // SAFETY: inside the context, by the promise made to `new`; plain numbers all.
        unsafe { read(self.0 + place) }
    }

    pub(super) fn put<T: Copy>(self, place: usize, value: T) {
        debug_assert!(place + size_of::<T>() <= Self::REACH);
        // SAFETY: as above; only the context's own thread writes there.
        unsafe { ((self.0 + place) as *mut T).write_unaligned(value) }
    }

    /// The program of its dispatches: the engine's record, 0 for none.
    pub(super) fn program(self) -> usize {
        self.get(at::PROGRAM)
    }

    /// What the programs of its draws take: the engine's record, 0 for none.
    pub(super) fn programs(self) -> usize {
        self.get(at::PROGRAMS)
    }

    /// The engine notes with this that a segment has something in it.
    pub fn worked(self) {
        self.put(at::WORKED, 1u8);
    }

    /// Takes the bits raised for the work that comes next, after those were called who asked for
    /// it.
    ///
    /// A graphics context keeps two sets, one for its draws and one for its dispatches: what is
    /// raised counts for both, and each takes its own away. A compute queue's has the one.
    pub fn take_raised(self, pipe: Pipe) -> Raised {
        const SETS: [(usize, u64); 2] = [
            (at::FOR_DRAWS, bits::OF_DRAWS),
            (at::FOR_DISPATCHES, bits::OF_DISPATCHES),
        ];
        let raise = |(place, mask): (usize, u64), more: u64| {
            self.put(place, self.get::<u64>(place) | more & mask);
        };
        let own = usize::from(pipe == Pipe::Dispatches);
        let raised: u64 = self.get(at::RAISED);
        let before = if pipe == Pipe::Async {
            raised
        } else {
            SETS.iter().for_each(|&set| raise(set, raised));
            self.put(at::RAISED, 0u64);
            self.get(SETS[own].0)
        };
        self.call_back(before);
        let more: u64 = self.get(at::RAISED);
        self.put(at::RAISED, 0u64);
        if pipe == Pipe::Async {
            let all = before | more;
            return Raised { all, before };
        }
        let all = self.get::<u64>(SETS[own].0) | more;
        self.put(SETS[own].0, 0u64);
        raise(SETS[1 - own], more);
        // What both share is used up by one, so the other has to set it again: a list has one
        // set of programs' arguments for each, but the engine's tables are the same.
        if before & bits::OF_BOTH != 0 {
            raise(SETS[1 - own], bits::OF_BOTH);
        }
        Raised { all, before }
    }

    /// The word of raised bits that the engine's own function for a dispatch's arguments goes by.
    fn dispatch_bits(pipe: Pipe) -> usize {
        match pipe {
            Pipe::Async => at::RAISED,
            _ => at::FOR_DISPATCHES,
        }
    }

    /// The tables of `pipe`'s dispatches that show something else than when
    /// [`Self::forget_tables`] was last called, a bit each: those raised, and those the engine's own
    /// function has bound since.
    pub fn dispatch_tables_changed(self, pipe: Pipe) -> u32 {
        let raised: u64 = self.get(Self::dispatch_bits(pipe));
        let bound: [u64; 4] = self.get(at::DISPATCH_TABLES[usize::from(pipe == Pipe::Async)]);
        (0..4)
            .filter(|&i| raised & bits::table(i) != 0 || bound[i] != 0)
            .fold(0, |all, i| all | 1 << i)
    }

    /// The engine's own function for a dispatch's arguments leaves the tables alone when it is next
    /// called: they are bound. [`Self::forget_tables`] is to follow it.
    pub fn leave_tables(self, pipe: Pipe) {
        let place = Self::dispatch_bits(pipe);
        let tables = (0..4).fold(bits::TABLES_AGAIN, |all, i| all | bits::table(i));
        self.put(place, self.get::<u64>(place) & !tables);
        self.put(
            at::DISPATCH_TABLES[usize::from(pipe == Pipe::Async)],
            [1u64; 4],
        );
    }

    /// The engine has no table for `pipe`'s dispatches: its own function makes those it needs.
    pub fn forget_tables(self, pipe: Pipe) {
        self.put(
            at::DISPATCH_TABLES[usize::from(pipe == Pipe::Async)],
            [0u64; 4],
        );
    }

    /// Some passes put the last of their state in only when work comes: the engine calls them.
    fn call_back(self, raised: u64) {
        /// Set in the context's status while they run.
        const CALLED: u32 = 0x400_0000;
        let function: usize = self.get(at::CALLBACK);
        if raised & bits::CALL_BACK == 0 || function == 0 {
            return;
        }
        let status: usize = self.get(at::STATUS);
        // SAFETY: the context's status word, which the engine changes with locked instructions
        // too; and its own function, with the arguments the engine gives it, on its own thread.
        unsafe {
            let status = &*(status as *const std::sync::atomic::AtomicU32);
            status.fetch_add(CALLED, std::sync::atomic::Ordering::Relaxed);
            let function: extern "system" fn(usize, u64, usize) = std::mem::transmute(function);
            function(self.0, raised, self.get(at::CALLBACK_DATA));
            status.fetch_sub(CALLED, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Everything is to be set again: work that another recorded came between.
    pub fn raise_all(self) {
        let all: u64 = self.get(at::RAISED);
        self.put(
            at::RAISED,
            all | (bits::OF_DRAWS | bits::OF_DISPATCHES) & !bits::CALL_BACK,
        );
    }

    pub fn fixed(self) -> Fixed {
        let [x, y, width, height, nearest, farthest]: [f32; 6] = self.get(at::VIEWPORT);
        let viewport = Viewport {
            x,
            y,
            width,
            height,
            nearest,
            farthest,
        };
        Fixed {
            viewport,
            scissor: scissor(self.get(at::SCISSOR), viewport),
            blend_factor: self.get(at::BLEND_FACTOR),
            stencil: self.get(at::STENCIL),
            topology: self.get(at::TOPOLOGY),
            depth_state: self.get(at::DEPTH_STATE),
            depth_bounds: self.get(at::DEPTH_BOUNDS),
            quad_mask: self.get(at::QUAD_MASK),
        }
    }

    /// The targets bound: those before the first empty place, as the engine counts them.
    pub fn drawn(self) -> Drawn {
        let mut drawn = Drawn {
            depth: self.get(at::DEPTH),
            ..Drawn::default()
        };
        let count = self.get::<u32>(at::TARGETS_COUNT).min(8) as usize;
        for i in 0..count {
            let view: usize = self.get(at::TARGETS + 8 * i);
            if view == 0 {
                break;
            }
            drawn.colours[i] = view;
            drawn.count = i + 1;
        }
        drawn
    }

    /// The vertex buffers of a draw, into `all`, and how many. Places with nothing in them are
    /// left out and the rest moves up, as the engine does it.
    pub fn vertices(self, all: &mut [Vertices; 16]) -> usize {
        let count = self.get::<u32>(at::VERTICES_COUNT).min(16) as usize;
        let mut found = 0;
        for i in 0..count {
            let object: usize = self.get(at::VERTICES + 8 * i);
            if object == 0 {
                continue;
            }
            let [step, offset]: [u32; 2] = self.get(at::VERTICES_PLACE + 8 * i);
            // SAFETY: an object the engine has bound.
            let (at, elements, stride) = unsafe { buffer(object) };
            let bytes = u64::from(elements) * u64::from(stride);
            all[found] = Vertices {
                at: TitleAddress(at.0 + u64::from(offset)),
                bytes: bytes.saturating_sub(offset.into()).min(u32::MAX.into()) as u32,
                step,
            };
            found += 1;
        }
        found
    }

    /// The index buffer bound.
    pub fn indices(self) -> Option<IndexBuffer> {
        // SAFETY: an object the engine has bound, or none.
        unsafe { index_buffer(self.get(at::INDICES)) }
    }

    /// The pipeline of its draws a pass names itself: the engine's record. 0: it is looked up
    /// ([`Self::pipeline_key`]).
    pub fn pipeline_named(self) -> usize {
        self.get(at::PIPELINE)
    }

    /// The title's API object of the pipeline that was set last on the open list, by the engine's
    /// own functions; 0 for none.
    pub fn pipeline_set(self) -> usize {
        self.get(at::PIPELINE_SET)
    }

    /// 16 bits of samples for each of four pixels, all ones where a draw leaves none out.
    pub fn quad_mask(self) -> u64 {
        self.get(at::QUAD_MASK)
    }

    /// Whether the engine waits for a pipeline that its own thread is still making.
    pub fn waits_for_pipelines(self) -> bool {
        self.get::<u8>(at::PIPELINE_WAIT) != 0
    }

    pub(super) fn pipeline_wait(self) -> u8 {
        self.get(at::PIPELINE_WAIT)
    }

    /// What the engine's own function looks a pipeline up by, out of the state here.
    pub fn pipeline_key(self) -> PipelineKey {
        let topology = match self.get::<u8>(at::TOPOLOGY) {
            1 => 1,
            2 | 3 => 2,
            topology::RECTANGLES => topology::RECTANGLES,
            0x20.. => 0x20,
            _ => 4,
        };
        let mut key = [0; 32];
        key[0..8].copy_from_slice(&self.get::<[u8; 8]>(at::PROGRAMS_KEY + 8));
        key[8..16].copy_from_slice(&self.get::<[u8; 8]>(at::PROGRAMS_KEY));
        key[16..18].copy_from_slice(&self.get::<[u8; 2]>(at::BLEND_STATE));
        key[18..20].copy_from_slice(&self.get::<[u8; 2]>(at::DEPTH_STATE));
        key[20] = self.get(at::RASTER);
        key[21] = self.get::<u8>(at::PIPELINE_BITS) & 0x7F;
        key[22] = topology;
        key[23..32].copy_from_slice(&self.get::<[u8; 9]>(at::FORMATS));
        PipelineKey(key)
    }
}

/// Where a buffer object of the engine's begins, its elements and the bytes of each.
///
/// # Safety
/// `object` is one of the engine's buffer objects.
unsafe fn buffer(object: usize) -> (TitleAddress, u32, u32) {
    // SAFETY: the caller's.
    unsafe {
        let stride = u32::from(read::<u16>(object + 0xC) & 0xFFF);
        (TitleAddress(read(object + 0x38)), read(object + 8), stride)
    }
}

/// An index buffer object of the engine's.
///
/// # Safety
/// `object` is one, or 0.
pub unsafe fn index_buffer(object: usize) -> Option<IndexBuffer> {
    if object == 0 {
        return None;
    }
    // SAFETY: the caller's.
    let (at, count, stride) = unsafe { buffer(object) };
    Some(IndexBuffer {
        at,
        bytes: count.saturating_mul(stride),
        wide: stride == 4,
    })
}

/// The scissor of a draw: the pass's (x, y, width, height), no larger than the viewport.
fn scissor(pass: [i32; 4], viewport: Viewport) -> Scissor {
    let low = [viewport.x as i32, viewport.y as i32];
    let high = [
        (viewport.width + viewport.x) as i32,
        (viewport.height + viewport.y) as i32,
    ];
    let within = |at: i32, i: usize| {
        if low[i] > at { low[i] } else { at.min(high[i]) }
    };
    let [x, y, width, height] = pass;
    Scissor {
        left: within(x, 0),
        top: within(y, 1),
        right: within(width.wrapping_add(x), 0),
        bottom: within(height.wrapping_add(y), 1),
    }
}

/// A quad mask as the programs want it, a bit for each of four pixels; `None` where all are drawn.
/// `samples` and `mask` are the pipeline's.
pub fn quad_pixels(quad: u64, samples: u32, mask: u32) -> Option<u32> {
    if quad == u64::MAX {
        return None;
    }
    let all = if samples >= 16 {
        0xFFFF
    } else {
        (1u32 << samples.max(1)) - 1
    };
    let pixels = [0, 16, 32, 48].map(|bit| (quad >> bit) as u32 & all);
    if pixels.iter().all(|&p| p == mask & all) {
        return None;
    }
    let drawn = pixels.iter().enumerate();
    Some(drawn.fold(0, |bits, (i, &p)| bits | u32::from(p != 0) << i))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A context of our own, filled by a test.
    pub(crate) struct Made(Vec<u64>);

    impl Made {
        pub(crate) fn new() -> Made {
            Made(vec![0; Context::REACH / 8])
        }

        pub(crate) fn context(&mut self) -> Context {
            // SAFETY: that many bytes of ours, which only the test uses.
            unsafe { Context::new(self.0.as_mut_ptr() as usize) }
        }

        pub(crate) fn with<T: Copy>(mut self, place: usize, value: T) -> Made {
            self.context().put(place, value);
            self
        }
    }

    /// A buffer object: where, how many, how large each.
    fn object(at: u64, count: u32, stride: u16) -> [u64; 8] {
        let mut words = [0u64; 8];
        words[1] = u64::from(count) | u64::from(0xF000 | stride) << 32;
        words[7] = at;
        words
    }

    #[test]
    fn what_is_raised_counts_for_draws_and_dispatches_and_each_takes_its_own() {
        let (table, targets) = (bits::table(1), bits::TARGETS);
        let mut made = Made::new().with(at::RAISED, table | targets);
        let context = made.context();
        let draw = context.take_raised(Pipe::Draws);
        assert_eq!(draw.all, table | targets);
        // The dispatch finds the table's bits, and not what concerns draws alone.
        let dispatch = context.take_raised(Pipe::Dispatches);
        assert_eq!(dispatch.all & targets & !bits::OF_DISPATCHES, 0);
        assert_eq!(dispatch.all & table, table);
        // It took what both share: the next draw sets it again, and then nothing is left.
        let again = context.take_raised(Pipe::Draws);
        assert_eq!(again.all, bits::OF_BOTH);
        assert_eq!(context.get::<u64>(at::RAISED), 0);
    }

    #[test]
    fn a_compute_queues_context_has_the_raised_bits_alone() {
        let mut made = Made::new()
            .with(at::RAISED, 5u64)
            .with(at::FOR_DISPATCHES, 9u64);
        let context = made.context();
        assert_eq!(
            context.take_raised(Pipe::Async),
            Raised { all: 5, before: 5 }
        );
        assert_eq!(context.take_raised(Pipe::Async), Raised::default());
        assert_eq!(context.get::<u64>(at::FOR_DISPATCHES), 9);
    }

    #[test]
    fn a_dispatchs_tables_are_found_again_when_raised_or_bound_by_the_engine() {
        for (pipe, raised) in [
            (Pipe::Dispatches, at::FOR_DISPATCHES),
            (Pipe::Async, at::RAISED),
        ] {
            let others = 7u64 << 0x24;
            let all = bits::table(1) | bits::TABLES_AGAIN | others;
            let mut made = Made::new().with(raised, all);
            let context = made.context();
            assert_eq!(context.dispatch_tables_changed(pipe), 0b10);
            context.leave_tables(pipe);
            assert_eq!(context.get::<u64>(raised), others);
            // (The engine's function runs here, and binds none.)
            context.forget_tables(pipe);
            assert_eq!(context.dispatch_tables_changed(pipe), 0);
            let second = at::DISPATCH_TABLES[usize::from(pipe == Pipe::Async)] + 16;
            context.put(second, 0x7000u64);
            assert_eq!(context.dispatch_tables_changed(pipe), 0b100);
        }
    }

    #[test]
    fn who_asked_for_it_is_called_before_the_work_and_what_they_raise_counts() {
        extern "system" fn called(context: usize, raised: u64, data: usize) {
            assert_eq!(raised, bits::CALL_BACK | 1);
            // SAFETY: the test's context and its count.
            unsafe {
                let context = Context::new(context);
                context.put(at::RAISED, 2u64);
                let status: usize = context.get(at::STATUS);
                *(data as *mut u32) = *(status as *const u32);
            }
        }
        let (status, seen) = (Box::new(7u32), Box::new(0u32));
        let mut made = Made::new()
            .with(at::RAISED, bits::CALL_BACK | 1)
            .with(at::STATUS, &raw const *status as usize)
            .with(at::CALLBACK, called as *const () as usize)
            .with(at::CALLBACK_DATA, &raw const *seen as usize);
        let raised = made.context().take_raised(Pipe::Draws);
        assert_eq!(raised.all, bits::CALL_BACK | 3);
        assert_eq!(raised.before, bits::CALL_BACK | 1);
        assert_eq!((*seen, *status), (0x400_0007, 7));
    }

    #[test]
    fn vertex_buffers_move_up_over_empty_places() {
        let (a, b) = (object(0x1000, 10, 32), object(0x9000, 4, 8));
        let mut made = Made::new()
            .with(at::VERTICES_COUNT, 3u32)
            .with(at::VERTICES, a.as_ptr() as usize)
            .with(at::VERTICES + 16, b.as_ptr() as usize)
            .with(at::VERTICES_PLACE, [32u32, 64])
            .with(at::VERTICES_PLACE + 16, [16u32, 40]);
        let mut all = [Vertices::default(); 16];
        assert_eq!(made.context().vertices(&mut all), 2);
        let first = Vertices {
            at: TitleAddress(0x1040),
            bytes: 320 - 64,
            step: 32,
        };
        // An offset past the end leaves nothing to read.
        let second = Vertices {
            at: TitleAddress(0x9028),
            bytes: 0,
            step: 16,
        };
        assert_eq!(all[..2], [first, second]);
    }

    #[test]
    fn indices_have_the_width_of_their_objects_elements() {
        let of = |stride| {
            let object = object(0x5000, 6, stride);
            let mut made = Made::new().with(at::INDICES, object.as_ptr() as usize);
            made.context().indices().map(|i| (i.at.0, i.bytes, i.wide))
        };
        assert_eq!(of(2), Some((0x5000, 12, false)));
        assert_eq!(of(4), Some((0x5000, 24, true)));
        assert_eq!(Made::new().context().indices(), None);
    }

    #[test]
    fn targets_end_at_the_first_empty_place() {
        let mut made = Made::new()
            .with(at::TARGETS_COUNT, 4u32)
            .with(at::TARGETS, [11usize, 12, 0, 14])
            .with(at::DEPTH, 20usize);
        let drawn = made.context().drawn();
        assert_eq!((drawn.count, drawn.depth), (2, 20));
        assert_eq!(drawn.colours[..3], [11, 12, 0]);
    }

    #[test]
    fn a_pipelines_key_is_what_the_engines_function_takes() {
        let of = |topology: u8| {
            let mut made = Made::new()
                .with(at::PROGRAMS_KEY, [0x11u64, 0x22])
                .with(at::BLEND_STATE, 0x3344u16)
                .with(at::DEPTH_STATE, 0x5566u16)
                .with(at::RASTER, 0x77u8)
                .with(at::PIPELINE_BITS, 0xFFu8)
                .with(at::TOPOLOGY, topology)
                .with(at::FORMATS, [1u8, 2, 3, 4, 5, 6, 7, 8, 9]);
            made.context().pipeline_key().0
        };
        let key = of(5);
        assert_eq!(key[0], 0x22);
        assert_eq!(key[8], 0x11);
        assert_eq!(key[16..23], [0x44, 0x33, 0x66, 0x55, 0x77, 0x7F, 4]);
        assert_eq!(key[23..], [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        let kinds = [1, 2, 3, 4, 0x11, 0x13, 0x20, 0x24].map(|t| of(t)[22]);
        assert_eq!(kinds, [1, 2, 2, 4, 0x11, 4, 0x20, 0x20]);
    }

    #[test]
    fn the_scissor_stays_in_the_viewport() {
        let of = |pass, [x, y, width, height]: [f32; 4]| {
            let viewport = Viewport {
                x,
                y,
                width,
                height,
                ..Viewport::default()
            };
            let s = scissor(pass, viewport);
            [s.left, s.top, s.right, s.bottom]
        };
        let whole = [0.0, 0.0, 2560.0, 1440.0];
        assert_eq!(of([0, 0, 4000, 4000], whole), [0, 0, 2560, 1440]);
        assert_eq!(of([10, 20, 100, 50], whole), [10, 20, 110, 70]);
        assert_eq!(of([-5, 0, 100, 50], [0.0, 0.0, 64.0, 64.0]), [0, 0, 64, 50]);
        assert_eq!(of([0, 0, 10, 10], [100.0, 100.0, 64.0, 64.0]), [100; 4]);
    }

    #[test]
    fn a_quad_mask_is_a_bit_a_pixel_and_none_where_all_are_drawn() {
        assert_eq!(quad_pixels(u64::MAX, 1, 1), None);
        assert_eq!(quad_pixels(0x0001_0001_0001_0001, 1, u32::MAX), None);
        assert_eq!(
            quad_pixels(0x0000_0001_0001_0000, 1, u32::MAX),
            Some(0b0110)
        );
        assert_eq!(quad_pixels(0, 1, u32::MAX), Some(0));
        assert_eq!(quad_pixels(0x000F_000F_0003_000F, 4, 0xF), Some(0b1111));
    }

    #[test]
    fn the_shared_bits_are_those_of_the_tables_and_the_roots() {
        let tables = (0..4).map(bits::table).fold(0, |all, t| all | t);
        assert_eq!(tables, 0xF0FF);
        assert_eq!(bits::OF_BOTH & bits::OF_DRAWS, bits::OF_BOTH);
        assert_eq!(bits::OF_BOTH & bits::OF_DISPATCHES, bits::OF_BOTH);
    }
}

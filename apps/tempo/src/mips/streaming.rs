//! Streamed textures' levels: the title's own functions, on memory of the layer's.
//!
//! The title runs a list of changes of its textures' levels a frame (docs/notes/mip-jobs.md): it asks
//! its allocators for ranges of memory, has the levels read into them, maps and unmaps pages, waits
//! for the reads and gives the ranges back. All of that is its own code still. What is ours are the
//! functions it does it with: a range is a handle of the layer's ([`layer`]), which goes through the
//! title's fields as the address did; a read goes where the handle's change wants it, or is not made
//! when the card has the texture already; pages are nobody's.
//!
//! The allocators are told a size and not whose memory it is for, so what a job will ask for is
//! listed before it runs ([`run_job`]).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::layer::{self, Kind};
use super::title::*;

/// The most microseconds of a frame the pending jobs take (`TEMPO_MIP_FRAME_US`; 0 has no most).
/// Coming to a new place asks for tens of jobs of about 1 ms at once, which the title runs in one
/// frame (docs/notes/mip-jobs.md).
const FRAME_US: u32 = 3_000;

/// A range a job is about to ask for: its texture, and the first level it will hold.
#[derive(Clone, Copy)]
struct Ask {
    texinfo: usize,
    kind: Kind,
    first: u32,
}

/// What the job that runs has not asked for yet, in the order the title asks: that of its entries.
static ASKS: Mutex<VecDeque<Ask>> = Mutex::new(VecDeque::new());

/// What a frame's jobs have taken.
struct Jobs {
    frame: u32,
    us: u64,
}

impl Jobs {
    /// Counts a job of `us` in `frame`; whether the frame's jobs have now taken `most` or more.
    fn over(&mut self, frame: u32, us: u64, most: u64) -> bool {
        if self.frame != frame {
            *self = Self { frame, us: 0 };
        }
        self.us += us;
        most != 0 && self.us >= most
    }
}

/// How a change of a texture's levels treats its memory.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    /// The range stays and holds other levels: the texture has more than its class's few, before and
    /// after, so its range has room for all.
    InPlace,
    /// A range of its own for the levels wanted.
    New(Kind),
    /// No level is wanted.
    ToNone,
}

impl Entry {
    fn change(self, class: Class) -> Change {
        let few = class.few();
        match (self.held(), self.wanted()) {
            (_, 0) => Change::ToNone,
            (held, wanted) if held > few && wanted > few => Change::InPlace,
            (_, wanted) if wanted <= few => Change::New(Kind::Whole),
            _ => Change::New(Kind::InPlace),
        }
    }
}

/// Runs the title's update of a due job. Before it, the job's ranges are listed for the allocators and
/// the changes of ranges that stay are opened; after it every change is closed, its reads asked for.
pub(super) fn update(t: &At, job: u64) -> u64 {
    let entries: Vec<(Entry, Change)> = Job(job as usize)
        .entries()
        .map(|e| (e, e.change(t.class(e.texinfo()))))
        .collect();
    let mut asks = VecDeque::new();
    for &(e, change) in &entries {
        let first = t.class(e.texinfo()).first(e.wanted());
        match change {
            Change::New(kind) => asks.push_back(Ask {
                texinfo: e.texinfo(),
                kind,
                first,
            }),
            Change::InPlace if e.held() != e.wanted() => {
                let handle = memory(t.slot_texture(e.texinfo()));
                layer::set_levels(handle, first);
                if e.wanted() < e.held() {
                    layer::issued(handle);
                }
            }
            Change::InPlace | Change::ToNone => {}
        }
    }
    *ASKS.lock().unwrap_or_else(|e| e.into_inner()) = asks;
    // SAFETY: the function the title calls here, with its argument.
    let seq = unsafe { call1(t.called(&t.m.run_job), job) };
    let left = ASKS.lock().unwrap_or_else(|e| e.into_inner()).len();
    assert!(
        left == 0,
        "mips: {left} ranges of job {job:#x} were not asked for"
    );
    for &(e, change) in &entries {
        let handle = match change {
            // The slot's texture has taken the first range from the texture made at it.
            Change::New(_) if e.held() == 0 => memory(t.slot_texture(e.texinfo())),
            Change::New(_) => e.memory(),
            Change::InPlace if e.wanted() > e.held() => memory(t.slot_texture(e.texinfo())),
            Change::InPlace | Change::ToNone => continue,
        };
        layer::issued(handle);
    }
    seq
}

/// At the title's call of [`update`]: the job, then the frame's limit. Where its jobs have taken their
/// time, the next is made to wait for the next frame, which the title's loop stops at. At least one
/// runs a frame, and a call that empties the list does not look at the frames. The limit is
/// larp-more-better 0.9.0's (`apps/larp/src/native/mips.rs` at `8f4174a`, GPL-3.0-or-later), written
/// anew.
pub(super) extern "system" fn run_job(job: u64) -> u64 {
    static JOBS: Mutex<Jobs> = Mutex::new(Jobs { frame: 0, us: 0 });
    static PUT_OFF: AtomicU64 = AtomicU64::new(0);
    let t = at();
    let began = std::time::Instant::now();
    let seq = update(t, job);
    let most = tempo_switch::number!("TEMPO_MIP_FRAME_US", u32).unwrap_or(FRAME_US);
    // SAFETY: the title's count of frames and its list of pending jobs, under its lock.
    unsafe {
        let frame = get::<u32>(t.of(t.m.render_frame));
        let next = Job(get::<usize>(t.of(t.m.jobs_pending)));
        let us = began.elapsed().as_micros() as u64;
        let over = JOBS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .over(frame, us, most.into());
        if over && next.0 != 0 && next.due() <= frame {
            next.set_due(frame.wrapping_add(1));
            let count = PUT_OFF.fetch_add(1, Ordering::Relaxed) + 1;
            if count.is_power_of_two() {
                tracing::info!(
                    count,
                    "mip jobs: put off to the next frame (TEMPO_MIP_FRAME_US; said at each power of two)"
                );
            }
        }
    }
    seq
}

/// The next range the job that runs asks for, as a handle of `size` bytes.
fn hand_out(t: &At, kind: Kind, size: u32) -> (u64, Class) {
    let ask = ASKS.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
    let Some(ask) = ask.filter(|a| a.kind == kind) else {
        panic!(
            "mips: the title asks for a range ({kind:?}, {size:#x} bytes) that no entry of its job wants"
        );
    };
    let class = t.class(ask.texinfo);
    let range = layer::Range {
        kind,
        texinfo: ask.texinfo,
        class: class.keys(),
        desc: t.d3d_desc(class.desc(), 8),
        first: ask.first,
        size: size.into(),
        cpu_read: t.is_read(ask.texinfo),
        // The title's view of a cube in a range of its own is of the description shifted to the
        // range's first level: the range's bytes are that image.
        shifted: kind == Kind::Whole && class.shows_shifted_cube(ask.first),
        content: t.content(ask.texinfo),
    };
    (layer::hand_out(&range), class)
}

/// Whether a range of `size` bytes comes out of a block shared with others: its size is no multiple
/// of 64 KiB.
fn small(size: u32) -> bool {
    size as u16 != 0
}

/// In place of the title's allocator of ranges that hold some levels only. The title counts the large
/// ones with the job, and the small ones here, in `counter`, by the blocks they take: ours are
/// counted by their own size, both ways ([`free_range`]).
pub(super) extern "system" fn new_range(size: u32, counter: usize) -> u64 {
    let (handle, _) = hand_out(at(), Kind::Whole, size);
    if small(size) {
        // SAFETY: the title's counter.
        unsafe { put(counter, get::<u32>(counter).wrapping_add(size)) };
    }
    handle
}

/// In place of what gives such a range back.
pub(super) extern "system" fn free_range(handle: u64, size: u32, counter: usize) {
    layer::release(handle);
    if small(size) {
        // SAFETY: the title's counter.
        unsafe { put(counter, get::<u32>(counter).wrapping_sub(size)) };
    }
}

/// In place of the title's allocator of ranges with room for all of a texture's levels. The title adds
/// to what it is given the class's few bytes before the first level, and a handle is what that comes to.
pub(super) extern "system" fn new_full_range(size: u32) -> u64 {
    let (handle, class) = hand_out(at(), Kind::InPlace, size);
    handle - u64::from(class.base())
}

/// In place of what gives such a range back.
pub(super) extern "system" fn free_full_range(handle: u64, _size: u32) {
    layer::release(handle);
}

/// In place of the same for a texture's memory field: the title would clear the low bits of the
/// address in it.
pub(super) extern "system" fn free_full_range_of(texture: u64) {
    let handle = memory(texture);
    if handle != 0 {
        layer::release(handle);
        set_memory(texture, 0);
    }
}

/// In place of the title's commands that map and unmap the pages of a range.
pub(super) extern "system" fn map_pages(_command: u32, _address: u64, _bytes: u64) {}

/// At the title's reads of levels into a range: into the layer's memory for them, or not made where the
/// layer has the levels on the card.
pub(super) extern "system" fn read(
    file: u64,
    file_offset: u64,
    handle: u64,
    offset: u64,
    bytes: u64,
) -> u64 {
    if !layer::wants_reads(handle) {
        layer::not_read(bytes);
        return 0;
    }
    let to = layer::read_into(handle, offset, bytes);
    at().read_file(file, file_offset, to, bytes)
}

/// In place of the title's question whether bytes of a range are still being read, before it gives
/// the range back.
pub(super) extern "system" fn being_read(handle: u64, _bytes: u64) -> u64 {
    layer::reads_pending(handle).into()
}

/// In place of the title's question whether the levels a texture is to lose can go. It looks at the
/// pages of those levels; ours is about all of the texture's reads.
pub(super) extern "system" fn can_drop(texinfo: u64, _levels: u64) -> u64 {
    let texture = at().slot_texture(texinfo as usize);
    (!layer::reads_pending(memory(texture))).into()
}

/// At the title's call that shows a texture's new levels. Where the texture gets another range the
/// title leaves the old one's in the entry, to give it back later, less the low bits of its address:
/// here it is a handle, and whole.
pub(super) extern "system" fn swap_in(texinfo: u64, entry: u64) -> u64 {
    let t = at();
    let e = Entry(entry as usize);
    let texture = t.slot_texture(texinfo as usize);
    let old = (texture != 0).then(|| memory(texture));
    #[cfg(feature = "diagnostics")]
    let wanted = e.wanted();
    // SAFETY: the function the title calls here, with its arguments.
    unsafe { call2(t.called(&t.m.swap_in), texinfo, entry) };
    if let Some(old) = old
        && e.memory() != 0
    {
        e.set_memory(old);
    }
    #[cfg(feature = "diagnostics")]
    if texinfo != 0 {
        tempo_hle::texevents::mips::swapped(texinfo as usize, wanted as u8);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_s_jobs_are_over_at_the_most_and_the_next_frame_starts_anew() {
        let mut jobs = Jobs { frame: 0, us: 0 };
        assert!(!jobs.over(7, 1_000, 3_000));
        assert!(!jobs.over(7, 1_999, 3_000));
        assert!(jobs.over(7, 1, 3_000));
        assert!(!jobs.over(8, 2_999, 3_000));
        assert!(jobs.over(9, 9_000, 3_000));
        assert!(!jobs.over(9, 9_000, 0));
    }
}

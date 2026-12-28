//! The sizes of root views, as the engine has them, and the use of them.
//!
//! The title binds a root view by address alone, so a view is taken as all
//! that is left of its buffer (`crate::draw`: `root_srv`, `root_uav`,
//! `root_view`), and all of that is brought up to date for every draw. The
//! engine knows the size: it keeps it in its context beside the address,
//! and leaves it out only when it binds.
//!
//! Three functions of the engine's bind the root views of its contexts, and
//! nothing else reads the addresses to do it. All three come to the front
//! end first (`apps/tempo` `native.rs`), which reads the size there: with
//! the native recording it binds the view itself, with its size; else the
//! engine's function runs inside [`told`], and the bind it makes of that
//! address on that thread takes the size ([`bound`]). It travels with the
//! bound root (`crate::draw::Root::View`) to every draw or dispatch that
//! uses it.
//!
//! **What it is used for.** A root shader resource view with a size is
//! brought up to date for exactly that many bytes, copied whole from title
//! memory with nothing asked of the guards or the write watch
//! (`crate::host`'s `Step::Exact`, `Shadow::take_exact`); the view itself
//! still runs to the copy's end. Without a size (a bind of other code's, an
//! unordered access view, a constant buffer) the view is brought up to date
//! as before, all that is left of its buffer, and counted as a fallback
//! (diagnostics). With submissions sent ahead the checks of what
//! flights in the air may write take the exact ranges as reads of title
//! memory, as they take plain refreshes (`crate::host`: `blocked_by_steps`,
//! `stale_under_flights`); they are never done on the card behind the
//! flights.
//!
//! What a size cannot cover: memory a shader reaches through a descriptor
//! table (the title's buffer views there run to the heap's end), through an
//! unsized root view (the compute views but slot 0, the builder's, every
//! unordered access view), through a root constant buffer (taken as 64
//! KiB), through the directory of title memory by address
//! (`crate::memory`, which takes every copy it names whole), or through
//! offsets the shader reads from a buffer and adds to an address. All of
//! that is brought up to date as before.
//!
//! What it assumes: a shader reads no further than the engine's size. A
//! console root view has no bound, and the size is the engine's own
//! bookkeeping. If a shader reads past it, the bytes there stay what they
//! were at an earlier refresh, and nothing here can see that. Cutting root
//! views at 1 MiB once left mesh streams stale ("meshes without bodies,
//! exploded triangles"); the sizes seen so far reach 0.58 MB.

use std::cell::Cell;
#[cfg(feature = "diagnostics")]
use std::collections::BTreeMap;
#[cfg(feature = "diagnostics")]
use std::sync::Mutex;

#[cfg(feature = "diagnostics")]
static TALLY: Mutex<Option<Tally>> = Mutex::new(None);

thread_local! {
    /// The view the engine's function that runs on this thread is to bind
    /// ([`told`]): whether for dispatches, its address (0: none) and size.
    static TOLD: Cell<(bool, u64, u64)> = const { Cell::new((false, 0, 0)) };
}

#[cfg(feature = "diagnostics")]
#[derive(Default)]
struct Tally {
    /// By (compute, unordered access, root parameter).
    binds: BTreeMap<(bool, bool, u32), Binds>,
    /// Shader resource views, then unordered access views.
    uses: [Uses; 2],
    past: u64,
    /// The view reaching furthest past its buffer's end: address, size and
    /// the bytes left there.
    worst: Option<(u64, u64, u64)>,
    /// Ranges brought up to date by size, their bytes,
    /// the bytes of them left alone under shader writes, the time.
    exact: u64,
    exact_bytes: u64,
    exact_busy: u64,
    exact_us: u64,
}

#[cfg(feature = "diagnostics")]
#[derive(Default)]
struct Binds {
    sized: u64,
    unknown: u64,
    null: u64,
}

/// Views made ready for a draw or a dispatch.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
struct Uses {
    sized: u64,
    /// Bytes of the sized ones by the engine's sizes, and as taken (by
    /// size for a shader resource view, else all that is left of the
    /// buffer).
    engine: u64,
    taken: u64,
    smallest: u64,
    largest: u64,
    unknown: u64,
    unknown_taken: u64,
}

/// Runs `bind`, the engine's function that binds what a context has for its
/// draws (or, with `compute`, its dispatches), of which one view that is
/// read lies at `address` and has `size` bytes.
pub fn told<R>(compute: bool, address: u64, size: u64, bind: impl FnOnce() -> R) -> R {
    TOLD.set((compute, address, size));
    let result = bind();
    TOLD.set((false, 0, 0));
    result
}

/// The title bound a root shader resource view (or, with `uav`, an
/// unordered access view) at `address` at root parameter `slot`, on this
/// thread: its size, if the engine told it ([`told`]). Never for an
/// unordered access view.
pub(crate) fn bound(compute: bool, uav: bool, slot: u32, address: u64) -> Option<u64> {
    let (kind, at, size) = TOLD.get();
    let size =
        (!uav && address != 0 && (kind, at) == (compute, address) && size > 0).then_some(size);
    #[cfg(feature = "diagnostics")]
    tally_bind(compute, uav, slot, address, size);
    #[cfg(not(feature = "diagnostics"))]
    let _ = slot;
    size
}

/// Diagnostics: a bind as [`bound`] answered it, counted.
#[cfg(feature = "diagnostics")]
fn tally_bind(compute: bool, uav: bool, slot: u32, address: u64, size: Option<u64>) {
    let mut tally = TALLY.lock().unwrap_or_else(|e| e.into_inner());
    let binds = tally
        .get_or_insert_with(Tally::default)
        .binds
        .entry((compute, uav, slot))
        .or_default();
    match (address, size) {
        (0, _) => binds.null += 1,
        (_, Some(_)) => binds.sized += 1,
        (_, None) => binds.unknown += 1,
    }
}

/// A draw or a dispatch reads (or, with `uav`, writes) the root view at
/// `address`, bound with the engine's `size` (0: none): `taken` bytes are
/// brought up to date for it, of the `left` that our copy of its buffer
/// holds from there on (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn used(uav: bool, address: u64, size: u64, taken: u64, left: u64) {
    let mut tally = TALLY.lock().unwrap_or_else(|e| e.into_inner());
    let tally = tally.get_or_insert_with(Tally::default);
    let uses = &mut tally.uses[usize::from(uav)];
    if size == 0 {
        uses.unknown += 1;
        uses.unknown_taken += taken;
        return;
    }
    if uses.sized == 0 {
        uses.smallest = size;
    }
    uses.sized += 1;
    uses.engine += size;
    uses.taken += taken;
    uses.smallest = uses.smallest.min(size);
    uses.largest = uses.largest.max(size);
    if size > left {
        tally.past += 1;
        if tally.worst.is_none_or(|(_, s, l)| size - left > s - l) {
            tally.worst = Some((address, size, left));
        }
    }
}

/// Diagnostics: a submission brought `ranges` ranges of a copy up to date
/// by size, `bytes` of them copied and `busy` left alone under shader
/// writes, in `us`.
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_exact(ranges: usize, bytes: u64, busy: u64, us: u64) {
    let mut tally = TALLY.lock().unwrap_or_else(|e| e.into_inner());
    let tally = tally.get_or_insert_with(Tally::default);
    tally.exact += ranges as u64;
    tally.exact_bytes += bytes;
    tally.exact_busy += busy;
    tally.exact_us += us;
}

/// Logs what was counted since the last report, per frame, and starts
/// over (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    let tally = TALLY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap_or_default();
    for ((compute, uav, slot), b) in &tally.binds {
        tracing::debug!(
            "  root view binds, {} {} slot {slot}: {:.1} a frame with the engine's size, {:.1} without, {:.1} null",
            if *compute { "compute" } else { "graphics" },
            if *uav { "UAV" } else { "SRV" },
            b.sized as f64 / frames,
            b.unknown as f64 / frames,
            b.null as f64 / frames
        );
    }
    let mb = |bytes: u64| bytes as f64 / 1e6 / frames;
    for (kind, u) in ["SRV", "UAV"].iter().zip(&tally.uses) {
        tracing::debug!(
            "  root view uses, {kind}: {:.1} a frame with a size, {:.3} MB a frame by the engine's sizes \
             ({}..={} bytes) and {:.3} MB as taken; {:.1} without (fallbacks: all that is left of the buffer), \
             {:.3} MB as taken",
            u.sized as f64 / frames,
            mb(u.engine),
            u.smallest,
            u.largest,
            mb(u.taken),
            u.unknown as f64 / frames,
            mb(u.unknown_taken)
        );
    }
    tracing::debug!(
        "  root view sizes used: per frame {:.1} ranges brought up to date by size after joining, {:.3} MB copied \
         whole from title memory in {:.2} ms, {:.3} MB left alone under shader writes",
        tally.exact as f64 / frames,
        mb(tally.exact_bytes),
        tally.exact_us as f64 / 1e3 / frames,
        mb(tally.exact_busy)
    );
    match tally.worst {
        Some((address, size, left)) => tracing::debug!(
            "  root view sizes past the end of our copy of the buffer: {} uses; the furthest {size:#x} \
             bytes at {address:#x}, where {left:#x} are left",
            tally.past
        ),
        None => tracing::debug!("  root view sizes past the end of our copy of the buffer: none"),
    }
}

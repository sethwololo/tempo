//! Descriptor tables as the title describes them: what a table bound by
//! address holds, told where the title makes it.
//!
//! The title's unit is the fill. A flush that needs a table allocates it in
//! the context's transient page, fills it whole in one call
//! (`descriptor_table_fill`, `cctx_descriptor_table_fill_impl`: the table's
//! address and its layout) and binds it in the same call, on the same
//! thread. Nothing writes the table after the fill, and a table bound again
//! with no fill is the same table: the title forgets its cached tables at
//! every list begin and kick.
//! The front end detours both fill functions; after the
//! title's own fill each leaves a note for its thread ([`filled`]), which
//! the bind call of that very address takes ([`noted`]).
//!
//! The persistent tables of the title's global blocks are bound by address
//! with no fill before the bind. Each is a table object made once at the
//! title's init with its address and its layout (the same layout type), and
//! the objects stand in one array of the title's, read here once the title
//! has made them ([`persistent`]). Their entries are written only through
//! the device's `CopyDescriptorsSimple` (`crate::descriptor::copy_simple`),
//! which tells each write here ([`written`]): a table's count of writes is
//! what a list built from it stands under.
//!
//! A bind call's address is so described in one of two ways or not at all
//! ([`Described`]); the lists made from a description are `crate::draw`'s
//! (`State::table_lists`), which drops a draw that reads a table nothing
//! described: there is no derivation from title memory to fall back on.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

/// What describes a table bound by address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Described {
    /// Nothing: not the table of the thread's last fill, not a persistent
    /// table.
    #[default]
    None,
    /// The table of a fill, with the layout the fill was given (title data,
    /// `rage_desc_table_layout`).
    Transient(u64),
    /// Persistent table `i` of the title's array.
    Persistent(u32),
}

/// An entry's class in a layout: its run of words (shader resource views,
/// unordered access views, constant buffer views), in the order the title
/// lays them out. An entry of [`entries`] is its index in the table with
/// the class at [`CLASS_SHIFT`].
pub(crate) const SRV: u32 = 0;
pub(crate) const UAV: u32 = 1;
pub(crate) const CBV: u32 = 2;
pub(crate) const CLASS_SHIFT: u32 = 16;
/// The entry's index in the table.
pub(crate) const INDEX: u32 = 0xFFFF;

thread_local! {
    /// The thread's last fill no bind has taken: the table's address and
    /// its layout (0: none).
    static NOTE: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// The title has filled the table at `table` (its CPU address, which is the
/// address its bind passes: the layer's heaps have one address for the CPU
/// and the GPU) whole, as `layout` lays it out. Called by the front end's
/// detour of each fill function after the function returned, on the thread
/// that filled; a fill with no bind after it (a table of no slots on a
/// compute flush) leaves a note the next fill replaces.
///
/// The transient fill reads the shader resource views' words by the count
/// at +11 and the unordered access views' by +13; the persistent tables'
/// writer adds +10 and +12 to those runs. A transient layout with either
/// set would be read in the wrong words by the title's own fill: counted,
/// and the first said.
pub fn filled(table: u64, layout: u64) {
    add(N::Fills, 1);
    if layout != 0 {
        // SAFETY: the layout the title's fill has just read, title data.
        let [a, b] = unsafe {
            [
                ((layout + 10) as *const u8).read(),
                ((layout + 12) as *const u8).read(),
            ]
        };
        if a | b != 0 {
            add(N::OddLayouts, 1);
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(
                    layout = format_args!("{layout:#x}"),
                    "descriptor tables: a transient table's layout has bytes +10 or +12 set, which its fill does not read \
                     (said once; counted)"
                )
            });
        }
    }
    NOTE.set((table, layout));
}

/// The layout of the calling thread's last fill, if it filled the table at
/// `table`, which the thread binds now: the note is taken. A table with a
/// note is a table just filled, whatever was bound at its address before.
pub(crate) fn noted(table: u64) -> Option<u64> {
    let (at, layout) = NOTE.get();
    (at == table && layout != 0).then(|| {
        NOTE.set((0, 0));
        layout
    })
}

/// What describes `table`, bound with no fill of the calling thread's
/// before it: the persistent table at that address, else nothing.
pub(crate) fn unfilled(table: u64) -> Described {
    persistent()
        .and_then(|p| p.at(table))
        .map_or(Described::None, Described::Persistent)
}

/// The size in slots of the table `described` describes, with its entries
/// put into `out` (each its index in the table, its class at
/// [`CLASS_SHIFT`]), read from its layout now. None for no description or
/// no layout. An entry at or past the table's size is left out (said once).
pub(crate) fn entries(described: Described, out: &mut Vec<u32>) -> Option<u32> {
    let (layout, persistent) = match described {
        Described::None => return None,
        Described::Transient(layout) => (layout, false),
        Described::Persistent(i) => (*persistent()?.layouts.get(i as usize)?, true),
    };
    if layout == 0 {
        return None;
    }
    let byte = |at: u64| -> u32 {
        // SAFETY: a layout the title's fill or table object names, title
        // data that lives as long as the program or the object using it.
        u32::from(unsafe { ((layout + at) as *const u8).read() })
    };
    // SAFETY: as above, its slot count.
    let count = u32::from(unsafe { ((layout + 8) as *const u16).read_unaligned() });
    // The runs as the title's code that fills such a table reads them.
    let runs = if persistent {
        [
            (SRV, byte(10) + byte(11)),
            (UAV, byte(12) + byte(13)),
            (CBV, byte(15)),
        ]
    } else {
        [(SRV, byte(11)), (UAV, byte(13)), (CBV, byte(15))]
    };
    let mut at = layout + 24;
    out.reserve(runs.iter().map(|r| r.1 as usize).sum());
    for (class, n) in runs {
        for _ in 0..n {
            // SAFETY: as above, the layout's words.
            let word = unsafe { (at as *const u32).read_unaligned() };
            at += 4;
            let k = word >> 16 & 0x3FF;
            if k >= count {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    tracing::warn!(
                        layout = format_args!("{layout:#x}"),
                        k,
                        count,
                        "descriptor tables: a layout names an entry past the table's size; left out (said once)"
                    )
                });
                continue;
            }
            out.push(k | class << CLASS_SHIFT);
        }
    }
    Some(count)
}

/// A layout, read where it lies: title data that lives as long as the program or the table object
/// using it.
#[derive(Clone, Copy)]
pub(crate) struct Layout {
    /// The table's size in slots.
    pub(crate) count: u32,
    /// A word an entry ([`index`]): the runs of the three classes, one after the other.
    words: &'static [u32],
    /// Where the runs of the unordered access views and of the constant views begin in them.
    uavs: usize,
    cbvs: usize,
}

impl Layout {
    /// The layout at `layout`, of a table the title fills in its transient page (`persistent`:
    /// of one of its table objects), its runs as the title's code that fills such a table reads
    /// them ([`entries`]). None for no layout, or one at an odd address.
    #[inline]
    fn read(layout: u64, persistent: bool) -> Option<Layout> {
        if layout == 0 || !layout.is_multiple_of(4) {
            return None;
        }
        // SAFETY: a layout the title's fill or table object names: its counts, then a word an
        // entry from +24.
        unsafe {
            let head = ((layout + 8) as *const [u8; 8]).read();
            let count = u32::from(u16::from_le_bytes([head[0], head[1]]));
            let more = |at: usize| usize::from(if persistent { head[at] } else { 0 });
            let uavs = more(2) + usize::from(head[3]);
            let cbvs = uavs + more(4) + usize::from(head[5]);
            let entries = cbvs + usize::from(head[7]);
            Some(Layout {
                count,
                words: std::slice::from_raw_parts((layout + 24) as *const u32, entries),
                uavs,
                cbvs,
            })
        }
    }

    /// The layout of a table the title fills in its transient page.
    #[inline]
    pub(crate) fn transient(layout: u64) -> Option<Layout> {
        Layout::read(layout, false)
    }

    /// The layout of the table `described` describes.
    pub(crate) fn of(described: Described) -> Option<Layout> {
        match described {
            Described::None => None,
            Described::Transient(layout) => Layout::read(layout, false),
            Described::Persistent(i) => Layout::read(*persistent()?.layouts.get(i as usize)?, true),
        }
    }

    /// Its words by class, in the order the title lays them out.
    #[inline]
    pub(crate) fn runs(&self) -> [(u32, &'static [u32]); 3] {
        [
            (SRV, &self.words[..self.uavs]),
            (UAV, &self.words[self.uavs..self.cbvs]),
            (CBV, &self.words[self.cbvs..]),
        ]
    }

    /// The class of the entry at slot `k` of the table, if the layout names one there: of its
    /// last word for it, as a list built from its words in order has it.
    pub(crate) fn class_at(&self, k: u32) -> Option<u32> {
        self.runs()
            .into_iter()
            .rev()
            .find(|(_, run)| run.iter().any(|&w| index(w) == k))
            .map(|(class, _)| class)
    }
}

/// The words of a persistent table (`crate::fillwords`), found once for every list that reads it.
struct Words {
    /// What they were found under: the table's count of writes ([`writes`]) and the count of
    /// staged views moved (`crate::descriptor::stage::moved`), each read before any record.
    under: (u64, u64),
    /// A word per slot of the table.
    words: Vec<u32>,
    /// The slots whose word asks: each list that reads the table asks them for itself.
    asks: Vec<u32>,
}

/// The words of persistent table `i`, at `table`, as they are now, put at the end of `out`: those
/// found before while nothing wrote into the table and no staged view moved, and those of the
/// entries that asked, found now for the calling list. The caller is live in the order of lists
/// (`crate::descriptor::stage::Live`). None if the table has no layout.
pub(crate) fn shared_words(i: u32, table: u64, out: &mut Vec<u32>) -> Option<()> {
    use crate::fillwords::{self, ASK};
    let p = persistent()?;
    let place = p.words.get(i as usize)?;
    // (Before any record is read: a write or a move after this is found at the next look.)
    let under = (writes(i), crate::descriptor::stage::moved());
    let fed = fillwords::fed();
    let word = |at, class| fillwords::word(crate::descriptor::shared_record(at), fed, class);
    let held = place.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let have = match held.filter(|w| w.under == under) {
        Some(have) => have,
        None => {
            let layout = Layout::of(Described::Persistent(i))?;
            let mut words = Vec::new();
            fillwords::put(&mut words, table, &layout, |at, class| {
                match word(at, class) {
                    (word, true) => word,
                    (_, false) => ASK | class,
                }
            });
            fillwords::add(fillwords::N::Shared, 1);
            Words::keep(place, under, words)
        }
    };
    let from = out.len();
    out.extend_from_slice(&have.words);
    let mut told = Vec::new();
    for &k in &have.asks {
        let class = fillwords::class(have.words[k as usize]);
        let (word, lasts) = word(table + u64::from(k) * 32, class);
        out[from + k as usize] = word;
        if lasts && !fillwords::asks(word) {
            told.push((k as usize, word));
        }
    }
    // (A view made since, for the lists to come.)
    if !told.is_empty() {
        let mut words = have.words.clone();
        for (k, word) in told {
            words[k] = word;
        }
        Words::keep(place, under, words);
    }
    Some(())
}

impl Words {
    fn keep(place: &Mutex<Option<Arc<Words>>>, under: (u64, u64), words: Vec<u32>) -> Arc<Words> {
        let asks = (0..words.len() as u32)
            .filter(|&k| crate::fillwords::asks(words[k as usize]))
            .collect();
        let words = Arc::new(Words { under, words, asks });
        *place.lock().unwrap_or_else(|e| e.into_inner()) = Some(words.clone());
        words
    }
}

/// The index in the table of the entry a layout's word is of.
#[inline]
pub(crate) fn index(word: u32) -> u32 {
    word >> 16 & 0x3FF
}

/// The front end's place of the title's array of persistent table objects
/// ([`persistent_tables`]): the array's address, its count, the address of
/// the byte that says they are made, and in an object the offsets of the
/// layout pointer and of the table's address.
static OBJECTS: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];

/// Where the title keeps its persistent tables: `count` pointers from
/// `array` to table objects, each with its layout pointer at `layout_at`
/// (the low two bits the table's root index) and its table's address at
/// `table_at`; an object is null for a block that has no layout. The title
/// makes them all in one call at its init and then sets the byte at `made`:
/// the array is read once that byte is set. Called by the front end before
/// the title runs.
pub fn persistent_tables(
    array: usize,
    count: usize,
    made: usize,
    layout_at: usize,
    table_at: usize,
) {
    for (slot, value) in OBJECTS
        .iter()
        .zip([array, count, made, layout_at, table_at])
    {
        slot.store(value, Relaxed);
    }
}

/// One persistent table.
struct Table {
    start: u64,
    end: u64,
    index: u32,
}

/// The persistent tables, by address, and by its index in the title's
/// array each one's layout (0: no table there) and count of writes.
struct Persistent {
    tables: Vec<Table>,
    layouts: Box<[u64]>,
    writes: Box<[AtomicU64]>,
    /// Likewise its words, once a list asked for them ([`shared_words`]).
    words: Box<[Mutex<Option<Arc<Words>>>]>,
    /// The first table's start and the last one's end.
    low: u64,
    high: u64,
}

impl Persistent {
    /// The index of the table that begins at `table`.
    fn at(&self, table: u64) -> Option<u32> {
        let i = self.tables.partition_point(|t| t.start < table);
        self.tables
            .get(i)
            .filter(|t| t.start == table)
            .map(|t| t.index)
    }
}

static PERSISTENT: OnceLock<Persistent> = OnceLock::new();

/// The persistent tables, read from the title's array once the title has
/// made its objects; none before (or without the front end's place of it).
fn persistent() -> Option<&'static Persistent> {
    if let Some(p) = PERSISTENT.get() {
        return Some(p);
    }
    let [array, count, made, layout_at, table_at] = OBJECTS.each_ref().map(|a| a.load(Relaxed));
    // SAFETY: a byte of the title's image, which the front end placed.
    if array == 0 || count == 0 || made == 0 || unsafe { (made as *const u8).read_volatile() } == 0
    {
        return None;
    }
    let mut tables = Vec::with_capacity(count);
    let mut layouts = vec![0u64; count].into_boxed_slice();
    for i in 0..count {
        // SAFETY: the title's array of `count` pointers, in its image.
        let object = unsafe { ((array + 8 * i) as *const usize).read_volatile() };
        if object == 0 {
            continue;
        }
        // SAFETY: a table object the title made, which lives until its
        // shutdown.
        let (layout, start) = unsafe {
            (
                ((object + layout_at) as *const u64).read() & !3,
                ((object + table_at) as *const u64).read(),
            )
        };
        if layout == 0 || start == 0 {
            continue;
        }
        // SAFETY: the object's layout, title data.
        let slots = u64::from(unsafe { ((layout + 8) as *const u16).read_unaligned() });
        layouts[i] = layout;
        tables.push(Table {
            start,
            end: start + 32 * slots,
            index: i as u32,
        });
    }
    tables.sort_by_key(|t| t.start);
    let (low, high) = (
        tables.first().map_or(0, |t| t.start),
        tables.iter().map(|t| t.end).max().unwrap_or(0),
    );
    let writes = (0..count).map(|_| AtomicU64::new(0)).collect();
    let words = (0..count).map(|_| Mutex::new(None)).collect();
    let p = PERSISTENT.get_or_init(|| Persistent {
        tables,
        layouts,
        writes,
        words,
        low,
        high,
    });
    tracing::debug!(
        tables = p.tables.len(),
        "descriptor tables: the persistent ones read from the title's table objects, {:#x} to {:#x}",
        p.low,
        p.high
    );
    Some(p)
}

/// bandaid (`crate::defer`): the index of the persistent table that begins at `table`.
pub(crate) fn persistent_at(table: u64) -> Option<u32> {
    let p = persistent()?;
    if table < p.low || table >= p.high {
        return None;
    }
    p.at(table)
}

/// bandaid (`crate::defer`): `f` for each persistent table the view descriptors
/// `[dst, dst + len)` meet (as [`written`] finds them).
pub(crate) fn persistent_in(dst: u64, len: u64, mut f: impl FnMut(u32)) {
    let Some(p) = PERSISTENT.get() else {
        return;
    };
    let end = dst + len;
    if end <= p.low || dst >= p.high {
        return;
    }
    let from = p
        .tables
        .partition_point(|t| t.start <= dst)
        .saturating_sub(1);
    for t in p.tables[from..].iter().take_while(|t| t.start < end) {
        if t.end > dst {
            f(t.index);
        }
    }
}

/// Whether the view descriptor at `handle` lies in a persistent table. Its own host slot is then read by nothing:
/// a table's entries are read through the stage's list, whose words name staged slots found from the title's
/// records (`crate::draw`, `list_entry`), and no program picks a slot of a table by an index into the heap.
pub(crate) fn persistent_slot(handle: u64) -> bool {
    let Some(p) = PERSISTENT.get() else {
        return false;
    };
    if handle < p.low || handle >= p.high {
        return false;
    }
    let after = p.tables.partition_point(|t| t.start <= handle);
    after != 0 && handle < p.tables[after - 1].end
}

/// The count of writes into persistent table `i` so far.
pub(crate) fn writes(i: u32) -> u64 {
    PERSISTENT
        .get()
        .and_then(|p| p.writes.get(i as usize))
        .map_or(0, |w| w.load(Relaxed))
}

/// The device wrote the view descriptors `[dst, dst + len)` (bytes): each
/// persistent table it meets has its count of writes moved.
pub(crate) fn written(dst: u64, len: u64) {
    let Some(p) = PERSISTENT.get() else {
        return;
    };
    let end = dst + len;
    if end <= p.low || dst >= p.high {
        return;
    }
    // Tables are disjoint: from the last that begins at or before `dst`.
    let from = p
        .tables
        .partition_point(|t| t.start <= dst)
        .saturating_sub(1);
    for t in p.tables[from..].iter().take_while(|t| t.start < end) {
        if t.end > dst {
            p.writes[t.index as usize].fetch_add(1, Relaxed);
        }
    }
}

/// What is counted of tables' lists, since the start.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum N {
    /// Fills noted ([`filled`]).
    Fills,
    /// Lists built, of transient and of persistent tables, and the entries
    /// in them.
    BuiltTransient,
    BuiltPersistent,
    Entries,
    /// Of those entries, the ones named by their bytes' place in the heap
    /// view (`crate::draw`'s `bytes_word`); and the views made of such
    /// bytes at a bind, for a stage whose program takes the entry's word as
    /// a slot alone, and those of them for a program that takes every entry
    /// of the table so (a replacement shader, a table reached at a place
    /// the code computes).
    Bytes,
    ByteViews,
    ByteViewsEvery,
    /// Binds that found their table's list standing with nothing owed by
    /// the entries their stage reads, and of them those with no entry of
    /// the list owed (no entry read).
    Found,
    Skipped,
    /// Binds that made entries their stage reads readable, and those
    /// entries.
    Worked,
    WorkedEntries,
    /// Standing lists whose entries were taken again (a record's staged
    /// slot may have moved), whose entries' work became owed again (the
    /// host list's bits of buffer views or of texture views emptied), and
    /// whose entries of buffer objects' copies' work did (a write lock on
    /// an object opened).
    Retaken,
    Emptied,
    Opened,
    /// Lists copied forward into the scratch chunk a bind reads.
    Copied,
    /// Transient lists built from the list of the fill before at their
    /// root slot (`crate::draw`'s `State::stand`): those lists, the entries
    /// they carried from it, and the lists that kept its place (no word
    /// changed).
    Carries,
    Carried,
    CarriesInPlace,
    /// Diagnostics builds' check: carried entries
    /// whose word was found again as a build finds it, and those found
    /// another.
    #[cfg(feature = "diagnostics")]
    CarryCompared,
    #[cfg(feature = "diagnostics")]
    CarryDifferent,
    /// Of the carried words a build finds another for, not counted
    /// different: a slot of a set of views of per-frame memory that ended
    /// (the list's word shows the same view until the list ends).
    #[cfg(feature = "diagnostics")]
    CarrySetEnded,
    /// Root arguments at a bind (`crate::draw`'s `Sent`): tables, views and
    /// blocks of constants sent to the host list, and those not sent as the
    /// list had them.
    RootTables,
    RootTablesSame,
    RootViews,
    RootViewsSame,
    RootConstants,
    RootConstantsSame,
    /// Draws and dispatches dropped for a table nothing described.
    Dropped,
    /// Fills whose layout has +10 or +12 set.
    OddLayouts,
}

const COUNTS: usize = N::OddLayouts as usize + 1;

static TOTAL: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// A thread's counts not yet in [`TOTAL`], and how many were added since
/// they last went there.
struct Local {
    counts: [Cell<u64>; COUNTS],
    adds: Cell<u32>,
}

thread_local! {
    static LOCAL: Local = const { Local { counts: [const { Cell::new(0) }; COUNTS], adds: Cell::new(0) } };
}

/// A thread's counts go to the total after this many additions.
const TOGETHER: u32 = 256;

/// Counts `by` of `n`. The recording threads count at every bind of every
/// table, so each counts for itself and adds to the total [`TOGETHER`] at a
/// time (a report is short of what its threads still hold: under that many
/// additions each); and only where a report is printed (a diagnostics
/// build, or with the card's time). What is rare and says a premise is
/// wrong is counted at once, always.
pub(crate) fn add(n: N, by: u64) {
    if matches!(n, N::Dropped | N::OddLayouts) {
        TOTAL[n as usize].fetch_add(by, Relaxed);
        return;
    }
    if !(cfg!(feature = "diagnostics") || crate::cardzones::times()) {
        return;
    }
    LOCAL.with(|l| {
        let c = &l.counts[n as usize];
        c.set(c.get() + by);
        l.adds.set(l.adds.get() + 1);
        if l.adds.get() == TOGETHER {
            l.adds.set(0);
            for (total, mine) in TOTAL.iter().zip(&l.counts) {
                match mine.replace(0) {
                    0 => {}
                    v => {
                        total.fetch_add(v, Relaxed);
                    }
                }
            }
        }
    });
}

/// The counts since the last call with `seen`, per frame.
fn since(seen: &Mutex<[u64; COUNTS]>, frames: f64) -> [f64; COUNTS] {
    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
    std::array::from_fn(|i| {
        let now = TOTAL[i].load(Relaxed);
        let n = now.wrapping_sub(seen[i]);
        seen[i] = now;
        n as f64 / frames
    })
}

/// The counts as a report's text.
fn text(v: &[f64; COUNTS]) -> String {
    let at = |n: N| v[n as usize];
    format!(
        "{:.0} fills noted; lists built {:.0} of transient tables, {:.0} of persistent ones ({:.0} entries, {:.0} of \
         them views named by their bytes' place in the heap view; {:.1} views made of such bytes for a stage whose program \
         takes the entry as a slot alone, {:.1} of them for a program that takes every entry of the table so); binds of a standing list: {:.0} with nothing owed by the entries their stage reads ({:.0} of them with no entry of the \
         list owed: none read), {:.0} that made {:.0} entries readable; {:.0} standing lists taken again (a staged slot \
         may have moved), {:.0} with their entries' work owed again (bits emptied), {:.0} with their buffer objects' \
         entries' work owed again (a write lock on an object opened); {:.1} lists copied forward into a bind's scratch \
         chunk; {:.1} draws or dispatches dropped for a table nothing described; {:.1} fills whose layout has +10 or +12 \
         set; {:.0} transient lists built from the list of the fill before at their root slot, {:.0} entries carried \
         from it, {:.0} of those lists in its place (no word changed); root arguments at a bind, sent and not sent as \
         the host list had them: tables {:.0} and {:.0}, views {:.0} and {:.0}, blocks of constants {:.0} and {:.0}{}",
        at(N::Fills),
        at(N::BuiltTransient),
        at(N::BuiltPersistent),
        at(N::Entries),
        at(N::Bytes),
        at(N::ByteViews),
        at(N::ByteViewsEvery),
        at(N::Found),
        at(N::Skipped),
        at(N::Worked),
        at(N::WorkedEntries),
        at(N::Retaken),
        at(N::Emptied),
        at(N::Opened),
        at(N::Copied),
        at(N::Dropped),
        at(N::OddLayouts),
        at(N::Carries),
        at(N::Carried),
        at(N::CarriesInPlace),
        at(N::RootTables),
        at(N::RootTablesSame),
        at(N::RootViews),
        at(N::RootViewsSame),
        at(N::RootConstants),
        at(N::RootConstantsSame),
        carry_check_text(v),
    )
}

/// The check's counts, for [`text`].
fn carry_check_text(_v: &[f64; COUNTS]) -> String {
    #[cfg(feature = "diagnostics")]
    return format!(
        "; check: {:.0} carried words compared with the word a build finds, {:.3} different, {:.3} more a slot of \
         an ended set of views of per-frame memory",
        _v[N::CarryCompared as usize],
        _v[N::CarryDifferent as usize],
        _v[N::CarrySetEnded as usize],
    );
    #[cfg(not(feature = "diagnostics"))]
    String::new()
}

/// The diagnostics report's line (`crate::descriptor::host::drawstat`).
#[cfg(feature = "diagnostics")]
pub(crate) fn line(frames: f64) {
    static SEEN: Mutex<[u64; COUNTS]> = Mutex::new([0; COUNTS]);
    tracing::debug!(
        "  descriptor tables from the title's fills per frame: {}",
        text(&since(&SEEN, frames))
    );
}

/// Behind the report of the card's time (`TEMPO_CARD_TIMES`): the counts
/// since the last report, `frames` being the frames of that time.
pub(crate) fn report(frames: f64) {
    static SEEN: Mutex<[u64; COUNTS]> = Mutex::new([0; COUNTS]);
    tracing::info!(
        "descriptor tables from the title's fills (TEMPO_CARD_TIMES), per frame over {frames:.0} frames: {}",
        text(&since(&SEEN, frames))
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_is_read_in_its_three_runs() {
        // Five slots; two shader resource views (one of them counted at +10), one unordered access
        // view, one constant view.
        let mut words = [0u32; 10];
        words[2] = 5 | 1 << 16 | 1 << 24;
        words[3] = 1 << 8 | 1 << 24;
        for (at, k) in [(6, 4), (7, 0), (8, 2), (9, 3)] {
            words[at] = k << 16;
        }
        let at = words.as_ptr() as u64;
        let runs = |l: Layout| {
            l.runs()
                .map(|(_, run)| run.iter().map(|&w| index(w)).collect::<Vec<_>>())
        };
        let object = Layout::read(at, true).unwrap();
        assert_eq!(object.count, 5);
        assert_eq!(runs(object), [vec![4, 0], vec![2], vec![3]]);
        assert_eq!(
            (0..5).map(|k| object.class_at(k)).collect::<Vec<_>>(),
            [Some(SRV), None, Some(UAV), Some(CBV), Some(SRV)]
        );
        // The transient fill does not read +10 and +12.
        let filled = Layout::read(at, false).unwrap();
        assert_eq!(runs(filled), [vec![4], vec![0], vec![2]]);
        assert!(Layout::read(0, false).is_none() && Layout::read(at + 2, false).is_none());
    }
}

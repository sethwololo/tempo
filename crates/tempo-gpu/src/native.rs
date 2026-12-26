//! A draw's tables found on the title's thread, for the renderer's own hooks (`TEMPO_NATIVE=1`,
//! docs/notes/native-renderer.md).
//!
//! The engine's own function for a draw's arguments takes room for each table of views, copies a
//! 32-byte record an entry into it and has the console's list bind it; the layer reads that table
//! back when it translates the list. Here none of it is made. The hook gives, for each table, the
//! place of what the engine has bound ([`draw`]), and what the draw needs of the host is found at
//! once: a word an entry the pipeline's programs read, as they read it from their lists, and where
//! each constant buffer they read through a root view lies. It is written down among the list's
//! notes ([`Resolved`]), and the thread that records the host's list copies it there
//! (`crate::draw`'s `native.rs`).
//!
//! What of a table a pipeline's programs read, and through which line of the engine's layout it
//! comes, is worked out once a pipeline and set of layouts ([`Recipe`]). A pipeline that wants
//! more of its tables than that ([`Why`]) is left to the engine's own function. What the draw then
//! gives the host's list is worked out with it ([`plan`]).

pub(crate) mod plan;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::descriptor::stage;
use crate::fillwords::{self, BYTES, NOTED, NULL, NULL_CONSTANTS, PLACE, PLAIN, SLOT, TEXTURE};
use crate::object::This;
use crate::pipeline::host::HostPipeline;
use crate::tablefill::{CBV, Layout, SRV, UAV};
use tempo_shader::{ResourceType, RootType};

/// The most tables a draw has.
pub const TABLES: usize = 4;

/// What an entry of a table shows, as the engine's layout has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Read,
    Written,
    Constants,
}

/// A table of a draw, as the engine has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Table {
    /// The title's root parameter.
    pub param: u8,
    /// The address of the engine's layout of it, 0: there is no such table.
    pub layout: u64,
    /// The address of the table's first record where a pass brought it ready, else 0: it is of what
    /// is bound to the context's slots.
    pub ready: u64,
}

/// What became of a draw's tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// They are written down.
    Done,
    /// The engine's own function is to bind them; `all`: every one again, as the layer has not
    /// those that changed since it last did.
    Engine { all: bool },
}

/// Why a draw is left to the engine's own function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Why {
    /// Its list is not one whose calls are written down.
    List,
    /// The pipeline has no host pipeline (yet).
    Pipeline,
    /// It leaves out pixels of the quad: another host pipeline runs.
    Quad,
    /// The heap view of the fed heap is not made yet.
    Heap,
    /// Its programs read a table that is none of the engine's four.
    Table,
    /// Samplers in a table.
    Samplers,
    /// The address of a view or a structure as numbers.
    Address,
    /// Views picked by a root constant.
    Picked,
    /// Halves moved through a view.
    Halves,
    /// The layer looks into the draw's constants itself (the start screen, the radar, HDR).
    Watched,
    /// Any entry of a table that came ready.
    Every,
}
const WHYS: usize = Why::Every as usize + 1;
const NAMES: [&str; WHYS] = [
    "no notes",
    "no host pipeline",
    "quad mask",
    "no heap view",
    "another table",
    "samplers",
    "addresses of views",
    "views picked by a constant",
    "halves",
    "watched by the layer",
    "any entry of a ready table",
];

/// What was done, since the last report: draws' tables written down, tables found among them, bound
/// views, and of those the ones left to be found from their record; then the draws left to the
/// engine's function by [`Why`].
static COUNTS: [AtomicU64; 4 + WHYS] = [const { AtomicU64::new(0) }; 4 + WHYS];
/// Of the staged views the tables found name: the plain ones, those the recording thread notes, and
/// the others, which it makes ready.
static VIEWS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Draws dropped by the recording thread: what was written down could not be used.
pub(crate) static LOST: AtomicU64 = AtomicU64::new(0);
/// Pipelines (with a set of layouts) by whether they have a [`plan`], since the start: with one,
/// then without by [`plan::Unplanned`].
static PLANS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Whether draws' tables are found here (`TEMPO_NATIVE=1`; read at each use, so that `TEMPO_AB`
/// can alternate it).
#[inline]
pub fn on() -> bool {
    !cfg!(feature = "diagnostics") && tempo_switch::flag!("TEMPO_NATIVE")
}

/// An entry of a table that a pipeline's programs read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Fetch {
    pub(crate) entry: u16,
    /// Its class in the layout ([`SRV`] and the others).
    class: u8,
    /// A program takes its word as a view's slot alone: a buffer view's bytes may not be named by
    /// their place.
    pub(crate) slot_only: bool,
    /// The layout's word for it; none names it: `None`, it shows nothing.
    line: Option<u32>,
}

/// What a pipeline's programs read of one table.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Fetches {
    pub(crate) param: u8,
    /// The words of the list its programs read it through; 0: they do not.
    pub(crate) len: u32,
    fetch: Box<[Fetch]>,
    /// They may read any entry.
    every: bool,
    /// The same for tables that are read alike, whatever the pipeline; never 0.
    key: u64,
}

/// A constant buffer that a program reads through a root view of its own, in the order of the
/// stages and of their `promoted_cbvs`.
#[derive(Clone, Copy, Debug)]
struct From {
    /// Its table (of the four), its place among the table's fetches.
    table: u8,
    fetch: u16,
    place: tempo_shader::emit::PromotedCbv,
}

/// What a pipeline's programs read of the engine's tables, for one set of layouts.
#[derive(Debug)]
pub(crate) struct Recipe {
    /// Its number, never given twice; from 1 on.
    id: u64,
    /// Of these tables: their root parameters and layouts.
    of: [(u8, u64); TABLES],
    pub(crate) tables: [Fetches; TABLES],
    promoted: Vec<From>,
    refused: Option<Why>,
    plan: Option<Box<plan::Plan>>,
}

/// The recipes of a host pipeline, one a set of layouts it was drawn with.
#[derive(Debug, Default)]
pub(crate) struct Recipes(OnceLock<Box<(Recipe, Recipes)>>);

impl Recipes {
    fn of(&self, p: &HostPipeline, of: [(u8, u64); TABLES]) -> &Recipe {
        let (recipe, more) = &**self
            .0
            .get_or_init(|| Box::new((Recipe::new(p, of), Recipes::default())));
        if recipe.of == of {
            recipe
        } else {
            more.of(p, of)
        }
    }
}

fn has(bits: &[u64], k: u32) -> bool {
    bits.get(k as usize / 64)
        .is_some_and(|w| w & 1 << (k % 64) != 0)
}

/// The programs whose draws the layer looks into itself, by their constants (`crate::draw`'s
/// `hud_viewport`, `native_frontend_viewport`, `tonemap_gain`).
const WATCHED: [&str; 4] = [
    "2372f66e8b65736f",
    "67e814f3c3be6dac",
    "0602c2384acbb3b2",
    crate::tonemap::BLIT,
];

impl Recipe {
    fn new(p: &HostPipeline, of: [(u8, u64); TABLES]) -> Recipe {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let mut recipe = Recipe {
            id: LAST.fetch_add(1, Relaxed) + 1,
            of,
            tables: Default::default(),
            promoted: Vec::new(),
            refused: None,
            plan: None,
        };
        recipe.refused = recipe.fill(p).err();
        if recipe.refused.is_none() {
            let planned = plan::Plan::new(p, &recipe);
            let which = planned.as_ref().map_or_else(|&why| 1 + why as usize, |_| 0);
            PLANS[which].fetch_add(1, Relaxed);
            recipe.plan = planned.ok().map(Box::new);
        }
        recipe
    }

    fn fill(&mut self, p: &HostPipeline) -> Result<(), Why> {
        use tempo_shader::emit::{USER_VIEW_ADDRESS, sites};
        #[derive(Default)]
        struct Read {
            len: u32,
            kinds: Vec<Option<ResourceType>>,
            slots: Vec<u64>,
            every: bool,
        }
        let mut reads: [Read; TABLES] = Default::default();
        let table_of = |slot: u8| {
            let i = self.of.iter().position(|t| t.0 == slot && t.1 != 0);
            i.ok_or(Why::Table)
        };
        for stage in &p.stages {
            if stage.shader.shape || WATCHED.contains(&stage.shader.hash.as_str()) {
                return Err(Why::Watched);
            }
            let t = stage.translated();
            let addresses = |u: &tempo_shader::emit::UserData| {
                matches!(u.root, RootType::Other(k)
                    if k == USER_VIEW_ADDRESS || k == USER_VIEW_ADDRESS + 1
                        || k.wrapping_sub(sites::USER_RTAS) < u32::from(sites::RTAS_VIEWS))
            };
            if stage.plan.structures || t.host.user_data.iter().any(addresses) {
                return Err(Why::Address);
            }
            for plan in &stage.plan.tables {
                let read = &mut reads[table_of(plan.slot)?];
                if plan.used.iter().any(|u| u.kind == ResourceType::Sampler) {
                    return Err(Why::Samplers);
                }
                if !plan.indexed.is_empty() {
                    return Err(Why::Picked);
                }
                if !plan.half_dwords.is_empty() {
                    return Err(Why::Halves);
                }
                read.len = read.len.max(plan.named.len() as u32).max(1);
                if read.kinds.len() < plan.named.len() {
                    read.kinds.resize(plan.named.len(), None);
                }
                for (k, kind) in plan.named.iter().enumerate() {
                    if let Some(kind) = kind {
                        read.kinds[k].get_or_insert(*kind);
                    }
                }
                read.every |= plan.every_slot;
                for (at, &bits) in plan.slot_bits.iter().enumerate() {
                    if read.slots.len() <= at {
                        read.slots.resize(at + 1, 0);
                    }
                    read.slots[at] |= bits;
                }
            }
        }
        for (i, read) in reads.iter().enumerate() {
            if read.len == 0 {
                continue;
            }
            let layout = Layout::transient(self.of[i].1).ok_or(Why::Table)?;
            let mut lines = vec![None; layout.count as usize];
            for (class, words) in layout.runs() {
                for &word in words {
                    if let Some(line) = lines.get_mut(crate::tablefill::index(word) as usize) {
                        *line = Some((class as u8, word));
                    }
                }
            }
            let mut table = Fetches {
                param: self.of[i].0,
                len: read.len,
                every: read.every,
                ..Fetches::default()
            };
            if read.every {
                table.len = table.len.max(layout.count);
            }
            let mut fetch = Vec::new();
            for k in 0..table.len {
                let line = lines.get(k as usize).copied().flatten();
                let kind = read.kinds.get(k as usize).copied().flatten();
                // (Any entry: those the layout names.)
                if kind.is_none() && !(read.every && line.is_some()) {
                    continue;
                }
                let of_kind = match kind {
                    Some(ResourceType::Uav) => UAV,
                    Some(ResourceType::Cbv) => CBV,
                    _ => SRV,
                } as u8;
                fetch.push(Fetch {
                    entry: k as u16,
                    class: line.map_or(of_kind, |l| l.0),
                    slot_only: read.every || has(&read.slots, k),
                    line: line.map(|l| l.1),
                });
            }
            table.fetch = fetch.into();
            table.key = {
                use std::hash::{Hash, Hasher};
                let mut key = std::collections::hash_map::DefaultHasher::new();
                (table.param, table.len, &table.fetch).hash(&mut key);
                key.finish().max(1)
            };
            self.tables[i] = table;
        }
        for stage in &p.stages {
            for place in &stage.translated().host.promoted_cbvs {
                let table = table_of(place.slot)?;
                let fetches = &self.tables[table].fetch;
                let at = fetches
                    .iter()
                    .position(|f| u32::from(f.entry) == place.entry)
                    .ok_or(Why::Table)?;
                self.promoted.push(From {
                    table: table as u8,
                    fetch: at as u16,
                    place: *place,
                });
            }
        }
        Ok(())
    }
}

/// A run of a vector's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) at: u32,
    pub(crate) len: u32,
}

impl Span {
    fn since(at: usize, end: usize) -> Span {
        Span {
            at: at as u32,
            len: (end - at) as u32,
        }
    }

    pub(crate) fn of<T>(self, all: &[T]) -> &[T] {
        &all[self.at as usize..(self.at + self.len) as usize]
    }
}

/// An entry the recording thread finds from its record: a view not made yet, constants outside the
/// fed heap, a buffer view's bytes where a program wants a slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) entry: u16,
    pub(crate) class: u8,
    /// It is to be a view of its own.
    pub(crate) view: bool,
    pub(crate) record: [u64; 4],
}

/// A table's list, found: the words its programs read, the words of the staged views among them that
/// ask something of a list that reads them (`crate::fillwords`; not of the plain ones), what is asked.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Found {
    /// Its number among those of these notes; 0: there is none.
    pub(crate) id: u32,
    pub(crate) param: u8,
    pub(crate) words: Span,
    pub(crate) reads: Span,
    pub(crate) asked: Span,
}

/// Where a program's root constant buffer is bound: the card's address and the rows it begins
/// early by; an address of 0: the recording thread finds it ([`Late`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Promoted {
    pub(crate) gpu: u64,
    pub(crate) early: u8,
    late: u32,
}

/// A bound view that the recording thread finds from its record.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Late {
    pub(crate) record: [u64; 4],
    pub(crate) place: tempo_shader::emit::PromotedCbv,
}

/// A draw's tables, written down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Resolved {
    /// The host pipeline they are for, by its address: it stands while the notes hold the title's.
    pub(crate) host: usize,
    /// Its plan, by its address (0: it has none), which stands as long; and the lines of it that a
    /// draw reads.
    plan: usize,
    lines: u8,
    pub(crate) tables: [Found; TABLES],
    pub(crate) promoted: Span,
}

impl Resolved {
    /// The plan of its pipeline.
    ///
    /// # Safety
    /// The notes it was written down in are held: their pipelines stand.
    pub(crate) unsafe fn plan<'a>(&self) -> Option<&'a plan::Plan> {
        // SAFETY: the address of a plan of the pipeline's, which stands (the caller's).
        unsafe { (self.plan as *const plan::Plan).as_ref() }
    }

    /// Asks the processor for its plan.
    #[inline]
    pub(crate) fn ask(&self) {
        for line in 0..usize::from(self.lines) {
            crate::ahead::ask(self.plan + 64 * line);
        }
    }
}

/// What a context's draws have now, on the title's side of the notes.
#[derive(Default)]
struct Now {
    /// The recipe the last draw's tables were found by ([`Recipe::id`]); 0: none was, or the
    /// engine's function bound the tables since.
    recipe: u64,
    tables: [Standing; TABLES],
    /// The layer's tables are behind: some changed that the engine's function did not bind.
    behind: bool,
    last: u32,
    /// The write locks opened on buffer objects when they were last asked for
    /// (`crate::bufobj::opened`).
    opened: u64,
}

#[derive(Default)]
struct Standing {
    found: Found,
    ready: u64,
    /// What was fetched of it ([`Fetches::key`]; 0: it is to be found again), and the words as they
    /// were found, one a fetch.
    key: u64,
    raw: Vec<u32>,
    /// Plain views among them are of buffer objects: found again once a lock opens on one.
    objects: bool,
}

/// The tables written down in a list's notes.
#[derive(Default)]
pub(crate) struct Tables {
    pub(crate) all: Vec<Resolved>,
    pub(crate) words: Vec<u32>,
    pub(crate) asked: Vec<Asked>,
    promoted: Vec<Promoted>,
    late: Vec<Late>,
    now: Now,
}

impl Tables {
    /// Some are written down.
    pub(crate) fn any(&self) -> bool {
        !self.all.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.all.clear();
        self.words.clear();
        self.asked.clear();
        self.promoted.clear();
        self.late.clear();
        self.now.recipe = 0;
        self.now.behind = false;
        for t in &mut self.now.tables {
            (t.found, t.key) = (Found::default(), 0);
        }
    }

    /// The bound views of the draw whose tables are at `at`, in the order of its pipeline's.
    pub(crate) fn bound(&self, at: usize) -> impl Iterator<Item = Result<(u64, u8), &Late>> {
        let bound = self.all[at].promoted.of(&self.promoted).iter();
        bound.map(|b| match b.gpu {
            0 => Err(&self.late[b.late as usize]),
            gpu => Ok((gpu, b.early)),
        })
    }

    /// The tables of `old` at `at`, the last its notes set, as the first of these, which go on from
    /// them; with the title's side as it stood.
    pub(crate) fn go_on(&mut self, old: &mut Tables, at: Option<u32>) -> Option<u32> {
        self.now = std::mem::take(&mut old.now);
        let Some(&(mut resolved)) = at.and_then(|at| old.all.get(at as usize)) else {
            // (Nothing of the old notes' may be named from here on.)
            for t in &mut self.now.tables {
                (t.found, t.key) = (Found::default(), 0);
            }
            self.now.recipe = 0;
            return None;
        };
        for (found, now) in resolved.tables.iter_mut().zip(&mut self.now.tables) {
            let same = now.found.id == found.id;
            for span in [&mut found.words, &mut found.reads] {
                let from = self.words.len();
                self.words.extend_from_slice(span.of(&old.words));
                *span = Span::since(from, self.words.len());
            }
            let from = self.asked.len();
            self.asked.extend_from_slice(found.asked.of(&old.asked));
            found.asked = Span::since(from, self.asked.len());
            if same {
                now.found = *found;
            } else {
                (now.found, now.key) = (Found::default(), 0);
            }
        }
        for &(mut bound) in resolved.promoted.of(&old.promoted) {
            if bound.gpu == 0 {
                self.late.push(old.late[bound.late as usize]);
                bound.late = self.late.len() as u32 - 1;
            }
            self.promoted.push(bound);
        }
        resolved.promoted = Span::since(0, self.promoted.len());
        self.all.push(resolved);
        Some(0)
    }
}

/// The 32 bytes at `at`, a record of the title's.
fn record_at(at: u64) -> [u64; 4] {
    if at == 0 {
        return [0; 4];
    }
    // SAFETY: a record the engine has bound or a slot of its heap, 32 bytes on 8.
    unsafe { (at as *const [u64; 4]).read() }
}

/// Finds one table's words: `fetches` of it, `at` gives an entry's record.
fn find(
    all: &mut Tables,
    i: usize,
    fetches: &Fetches,
    null: u32,
    mut at: impl FnMut(&Fetch) -> u64,
) {
    let (fed, mark) = (fillwords::fed(), stage::mark());
    let Tables {
        words, asked, now, ..
    } = all;
    let Now { tables, last, .. } = now;
    let raw = &mut tables[i].raw;
    raw.clear();
    let mut objects = false;
    let (first, asks) = (words.len(), asked.len());
    words.resize(first + fetches.len as usize, null);
    for f in &fetches.fetch {
        let record = at(f);
        let mut word = if record == 0 {
            NULL
        } else {
            let filled = crate::descriptor::shared_record(record);
            fillwords::told(filled, fed, f.class.into()).0
        };
        if fillwords::is_staged(word)
            && word & (PLAIN | TEXTURE) == PLAIN
            && let Some(open) = stage::object(word & SLOT)
        {
            objects = true;
            // (The list notes the object: its bytes go up ahead of it.)
            word ^= if open { PLAIN | NOTED } else { 0 };
        }
        raw.push(word);
        let k = first + usize::from(f.entry);
        if fillwords::is_staged(word) {
            words[k] = word & SLOT;
            if word & (PLAIN | NOTED) != 0 {
                stage::word_used(word & SLOT, mark);
            }
        } else if word & PLACE != 0 && !(f.slot_only && word & BYTES != 0) {
            words[k] = tempo_shader::emit::CONSTANTS_IN_HEAP | word & (BYTES - 1);
        } else if word != NULL {
            asked.push(Asked {
                entry: f.entry,
                class: f.class,
                view: word & PLACE != 0,
                record: record_at(record),
            });
        }
    }
    let list = Span::since(first, words.len());
    if crate::cardzones::times() {
        let staged = raw.iter().filter(|&&w| fillwords::is_staged(w));
        for word in staged {
            let kind = match word {
                w if w & PLAIN != 0 => 0,
                w if w & NOTED != 0 => 1,
                _ => 2,
            };
            VIEWS[kind].fetch_add(1, Relaxed);
        }
    }
    let reads = words.len();
    let staged = raw.iter().filter(|&&w| fillwords::is_staged(w));
    words.extend(staged.filter(|&&w| w & PLAIN == 0));
    *last += 1;
    tables[i].objects = objects;
    tables[i].found = Found {
        id: *last,
        param: fetches.param,
        words: list,
        reads: Span::since(reads, words.len()),
        asked: Span::since(asks, asked.len()),
    };
}

/// A draw of the title's pipeline object `pipeline` in the title's list `list`: its tables found and
/// written down, if they can be. `changed`: a bit a table that shows something else since the last
/// call; `quads`: the draw leaves out pixels of the quad. `record` gives the address of the record
/// that a line of the engine's layout (what it shows, the layout's word) has now.
///
/// It is called where the engine's own function would bind the draw's tables.
pub fn draw(
    list: usize,
    pipeline: usize,
    tables: &[Table; TABLES],
    changed: u32,
    quads: bool,
    record: impl FnMut(Shows, u32) -> u64,
) -> Answer {
    let Some(mut notes) = crate::list::noting(list as This) else {
        if crate::cardzones::times() {
            COUNTS[4 + Why::List as usize].fetch_add(1, Relaxed);
        }
        return Answer::Engine { all: true };
    };
    match written(&mut notes, pipeline, tables, changed, quads, record) {
        Ok(()) => Answer::Done,
        Err(why) => {
            if crate::cardzones::times() {
                COUNTS[4 + why as usize].fetch_add(1, Relaxed);
            }
            let now = &mut notes.native.now;
            now.recipe = 0;
            // (What changed is taken by the engine's function: ours is to be found again.)
            for (i, t) in now.tables.iter_mut().enumerate() {
                if changed & 1 << i != 0 {
                    t.key = 0;
                }
            }
            Answer::Engine {
                all: std::mem::take(&mut now.behind),
            }
        }
    }
}

fn written(
    notes: &mut crate::defer::Notes,
    pipeline: usize,
    tables: &[Table; TABLES],
    changed: u32,
    quads: bool,
    mut record: impl FnMut(Shows, u32) -> u64,
) -> Result<(), Why> {
    if !on() {
        return Err(Why::List);
    }
    if quads {
        return Err(Why::Quad);
    }
    let host = crate::pipeline::host_pipeline(pipeline as This).ok_or(Why::Pipeline)?;
    let null = crate::descriptor::host::fed_null().ok_or(Why::Heap)?;
    let copy = crate::heapfeed::fed_copy().ok_or(Why::Heap)?;
    let recipe = host.native.of(host, tables.map(|t| (t.param, t.layout)));
    if let Some(why) = recipe.refused {
        return Err(why);
    }
    // (Before any staged slot is looked at.)
    notes.live.get_mut().begin();
    let all = &mut notes.native;
    let mut new = all.now.recipe != recipe.id;
    let mut found = 0;
    // (The layer's tables are not told of what changes here.)
    all.now.behind |= changed != 0;
    // (Before any object's lock is looked at.)
    let opened = crate::bufobj::opened();
    if std::mem::replace(&mut all.now.opened, opened) != opened {
        let of_objects = all.now.tables.iter_mut().filter(|t| t.objects);
        of_objects.for_each(|t| t.key = 0);
    }
    for (i, fetches) in recipe.tables.iter().enumerate() {
        let table = tables[i];
        let standing = &mut all.now.tables[i];
        if changed & 1 << i != 0 {
            standing.key = 0;
        }
        // (Another pipeline may read a table this one does not: it is found then.)
        if fetches.len == 0 || (standing.key == fetches.key && standing.ready == table.ready) {
            continue;
        }
        if table.ready != 0 && fetches.every {
            return Err(Why::Every);
        }
        (standing.ready, standing.key) = (table.ready, fetches.key);
        find(all, i, fetches, null, |f| at(&table, f, &mut record));
        found += 1;
        new = true;
    }
    if crate::cardzones::times() {
        COUNTS[0].fetch_add(1, Relaxed);
        COUNTS[1].fetch_add(found, Relaxed);
    }
    if !new {
        return Ok(());
    }
    let (first, late) = (all.promoted.len(), all.late.len());
    for from in &recipe.promoted {
        let i = usize::from(from.table);
        let word = all.now.tables[i].raw[usize::from(from.fetch)];
        let need = u64::from(from.place.reach.max(16)).next_multiple_of(256);
        let bound = if word == NULL_CONSTANTS {
            crate::shadow::zeros().map(|gpu| (gpu, 0))
        } else if word & PLACE != 0 {
            let address = fillwords::address(word);
            crate::draw::promoted_at(copy, address, need, from.place.early)
        } else if fillwords::is_staged(word) && word & TEXTURE == 0 && word & (PLAIN | NOTED) != 0 {
            stage::bound(word & SLOT, need, from.place.early)
        } else {
            None
        };
        let (gpu, early) = bound.unwrap_or((0, 0));
        if gpu == 0 {
            let f = &recipe.tables[i].fetch[usize::from(from.fetch)];
            all.late.push(Late {
                record: record_at(at(&tables[i], f, &mut record)),
                place: from.place,
            });
        }
        all.promoted.push(Promoted {
            gpu,
            early,
            late: all.late.len().saturating_sub(1) as u32,
        });
    }
    let promoted = Span::since(first, all.promoted.len());
    if crate::cardzones::times() {
        COUNTS[2].fetch_add(recipe.promoted.len() as u64, Relaxed);
        COUNTS[3].fetch_add((all.late.len() - late) as u64, Relaxed);
    }
    let mut of = [Found::default(); TABLES];
    for (i, fetches) in recipe.tables.iter().enumerate() {
        if fetches.len != 0 {
            of[i] = all.now.tables[i].found;
        }
    }
    let plan = recipe.plan.as_deref();
    all.all.push(Resolved {
        host: std::ptr::from_ref(host) as usize,
        plan: plan.map_or(0, |p| std::ptr::from_ref(p) as usize),
        lines: plan.map_or(0, |p| p.lines() as u8),
        tables: of,
        promoted,
    });
    (all.now.recipe, all.now.behind) = (recipe.id, true);
    let at = all.all.len() as u32 - 1;
    notes.notes.push(crate::defer::Note::Tables(at));
    Ok(())
}

/// Where the record of an entry of `table` is, 0 where there is none.
fn at(table: &Table, f: &Fetch, record: &mut impl FnMut(Shows, u32) -> u64) -> u64 {
    if table.ready != 0 {
        return table.ready + u64::from(f.entry) * 32;
    }
    let shows = match u32::from(f.class) {
        UAV => Shows::Written,
        CBV => Shows::Constants,
        _ => Shows::Read,
    };
    f.line.map_or(0, |line| record(shows, line))
}

/// The title's root constants from the first on, as the console's list is given them.
pub fn constants(list: usize, compute: bool, param: u8, values: &[u32]) {
    crate::list::root_constants(list as This, compute, param.into(), values);
}

/// A root view at the title's address `address`, read or `written`.
pub fn view(list: usize, compute: bool, param: u8, address: u64, written: bool) {
    crate::list::root_view(list as This, compute, param.into(), address, written);
}

/// Behind the report of the card's time (`TEMPO_CARD_TIMES`), over `frames` frames.
pub(crate) fn report(frames: f64) {
    let v: [f64; 4 + WHYS] =
        std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed) as f64 / frames.max(1.0));
    let lost = LOST.swap(0, Relaxed);
    let [plain, noted, others] =
        [0, 1, 2].map(|i| VIEWS[i].swap(0, Relaxed) as f64 / frames.max(1.0));
    if v.iter().all(|&n| n == 0.0) && lost == 0 {
        return;
    }
    let left: Vec<String> = NAMES
        .iter()
        .zip(&v[4..])
        .filter(|(_, n)| **n > 0.0)
        .map(|(name, n)| format!("{name} {n:.1}"))
        .collect();
    tracing::info!(
        "draws' tables found on the title's thread (TEMPO_NATIVE), per frame: {:.0} times, {:.0} tables, \
         {plain:.0} views plain, {noted:.0} noted and {others:.0} neither, {:.0} bound views of which {:.0} found late; left to the \
         engine's function: {}; draws lost in all these frames: {lost}; pipelines with a plan {}, without: \
         program {}, argument {}, room {}",
        v[0],
        v[1],
        v[2],
        v[3],
        if left.is_empty() {
            "none".to_owned()
        } else {
            left.join(", ")
        },
        PLANS[0].load(Relaxed),
        PLANS[1].load(Relaxed),
        PLANS[2].load(Relaxed),
        PLANS[3].load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(id: u32, words: (u32, u32), reads: (u32, u32), asked: (u32, u32)) -> Found {
        let span = |(at, len)| Span { at, len };
        Found {
            id,
            param: 3,
            words: span(words),
            reads: span(reads),
            asked: span(asked),
        }
    }

    /// Notes of two draws: the last reads two tables, one of them an entry of its record.
    fn old() -> Tables {
        let ask = |entry| Asked {
            entry,
            class: SRV as u8,
            view: false,
            record: [u64::from(entry); 4],
        };
        let bound = |gpu| Promoted {
            gpu,
            ..Promoted::default()
        };
        let mut old = Tables {
            words: vec![9, 9, 10, 11, 12, 77, 20, 21],
            asked: vec![ask(8), ask(1)],
            promoted: vec![bound(0x100), bound(0x200), bound(0x300)],
            ..Tables::default()
        };
        let none = Found::default();
        let first = found(4, (0, 2), (2, 0), (0, 1));
        let tables = [found(5, (2, 3), (5, 1), (1, 1)), none, first, none];
        old.all = vec![
            Resolved {
                host: 1,
                plan: 0,
                lines: 0,
                tables: [none, none, first, none],
                promoted: Span { at: 0, len: 1 },
            },
            Resolved {
                host: 2,
                plan: 0,
                lines: 0,
                tables,
                promoted: Span { at: 1, len: 2 },
            },
        ];
        for (standing, found) in old.now.tables.iter_mut().zip(tables) {
            (standing.found, standing.key) = (found, u64::from(found.id));
        }
        old.now.recipe = 6;
        old
    }

    #[test]
    fn a_cut_carries_the_last_tables_with_what_they_name() {
        let (mut old, mut new) = (old(), Tables::default());
        assert_eq!(new.go_on(&mut old, Some(1)), Some(0));
        let now = new.all[0];
        assert_eq!((new.all.len(), now.host), (1, 2));
        assert_eq!(now.tables[0].words.of(&new.words), [10, 11, 12]);
        assert_eq!(now.tables[0].reads.of(&new.words), [77]);
        assert_eq!(now.tables[0].asked.of(&new.asked)[0].entry, 1);
        assert_eq!(now.tables[2].words.of(&new.words), [9, 9]);
        let bound = now.promoted.of(&new.promoted).iter().map(|p| p.gpu);
        assert!(bound.eq([0x200, 0x300]));
        // The title's side goes on: what stood is not found again, and is named where it is now.
        assert_eq!(new.now.recipe, 6);
        assert_eq!((new.now.tables[0].key, new.now.tables[2].key), (5, 4));
        assert_eq!(
            new.now.tables[0].found.words.of(&new.words),
            [10, 11, 12],
            "a later draw's table names the new notes' words"
        );
    }

    #[test]
    fn a_cut_after_the_engines_own_tables_carries_none() {
        let (mut old, mut new) = (old(), Tables::default());
        assert_eq!(new.go_on(&mut old, None), None);
        assert!(new.all.is_empty() && new.words.is_empty());
        assert_eq!(new.now.recipe, 0);
        assert!(new.now.tables.iter().all(|t| t.key == 0));
    }

    #[test]
    fn a_table_found_since_the_last_draw_is_found_again_after_a_cut() {
        let (mut old, mut new) = (old(), Tables::default());
        // (The table was found for a draw that then was left to the engine's function.)
        old.now.tables[0].found.id = 7;
        new.go_on(&mut old, Some(1));
        assert_eq!((new.now.tables[0].key, new.now.tables[2].key), (0, 4));
    }

    #[test]
    fn a_record_is_found_in_a_ready_table_by_its_entry_and_else_by_its_line() {
        let fetch = |line| Fetch {
            entry: 3,
            class: UAV as u8,
            slot_only: false,
            line,
        };
        let mut table = Table::default();
        let mut record = |shows, line: u32| {
            assert_eq!(shows, Shows::Written);
            u64::from(line) * 2
        };
        assert_eq!(at(&table, &fetch(Some(21)), &mut record), 42);
        assert_eq!(at(&table, &fetch(None), &mut record), 0);
        table.ready = 0x1000;
        assert_eq!(at(&table, &fetch(Some(21)), &mut record), 0x1060);
    }
}

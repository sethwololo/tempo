//! The tables of a draw or a dispatch found on the title's thread, for the renderer's own hooks
//! (`TEMPO_NATIVE=1`, docs/notes/native-renderer.md).
//!
//! The engine's own function for the work's arguments takes room for each table of views, copies a
//! 32-byte record an entry into it and has the console's list bind it; the layer reads that table
//! back when it translates the list. Here none of it is made. The hook gives, for each table, the
//! place of what the engine has bound ([`tables`]), and what the work needs of the host is found at
//! once: a word an entry the pipeline's programs read, as they read it from their lists, and where
//! each constant buffer they read through a root view lies. It is written down among the list's
//! notes ([`Resolved`]), and the thread that records the host's list copies it there
//! (`crate::draw`'s `given.rs`).
//!
//! What of a table a pipeline's programs read, and through which line of the engine's layout it
//! comes, is worked out once a pipeline and set of layouts ([`Recipe`]). A pipeline that wants
//! more of its tables than that ([`Why`]) is left to the engine's own function. What the work then
//! gives the host's list is worked out with it ([`plan`]).

pub mod check;
pub(crate) mod plan;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::descriptor::stage;
use crate::fillwords::{self, BYTES, NOTED, NULL, NULL_CONSTANTS, PLACE, PLAIN, SLOT, TEXTURE};
use crate::object::This;
use crate::pipeline::host::HostPipeline;
use crate::tablefill::{CBV, Layout, SRV, UAV};
use tempo_shader::{ResourceType, RootType};

/// The most tables a draw or a dispatch has.
pub const TABLES: usize = 4;

/// What an entry of a table shows, as the engine's layout has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Read,
    Written,
    Constants,
}

/// A table of a draw or a dispatch, as the engine has it.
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

/// Where a context names what a line of a layout shows, in bytes from its beginning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Place {
    /// The address of the object bound to the line's slot.
    pub object: u16,
    /// The bytes (16 bits) that wait to become that object; 0: none ever do.
    pub waits: u16,
    /// In the object: the address of its view's record.
    pub view: u16,
}

/// What became of the tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// They are written down.
    Done,
    /// The engine's own function is to bind them; `all`: every one again, as the layer has not
    /// those that changed since it last did.
    Engine { all: bool },
}

/// Why a draw or a dispatch is left to the engine's own function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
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
    /// The layer looks into what it is given itself (the start screen, the radar, HDR), or has
    /// another pipeline run in its place (Ray Reconstruction).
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

/// What was done since the last report, for draws and for dispatches: times tables were written
/// down, tables found among them, bound views, and of those the ones left to be found from their
/// record; then the work left to the engine's function by [`Why`].
static COUNTS: [[AtomicU64; 4 + WHYS]; 2] = [const { [const { AtomicU64::new(0) }; 4 + WHYS] }; 2];
/// Of the staged views the tables found name: the plain ones, those the recording thread notes, and
/// the others, which it makes ready.
static VIEWS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Work dropped by the recording thread: what was written down could not be used.
pub(crate) static LOST: AtomicU64 = AtomicU64::new(0);
/// Pipelines (with a set of layouts) by whether they have a [`plan`], since the start: with one,
/// then without by [`plan::Unplanned`].
static PLANS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Whether tables are found here: as `TEMPO_NATIVE` says; unset, on an NVIDIA card (read at each
/// use, so that `TEMPO_AB` can alternate it, and because the card is known only once the host
/// device is about to be made).
#[inline]
pub fn on() -> bool {
    if cfg!(feature = "diagnostics") {
        return false;
    }
    match told() {
        true => tempo_switch::flag!("TEMPO_NATIVE"),
        false => by_default_on(crate::vendor::vendor()),
    }
}

/// Whether it is off and stays so in this run: the engine's functions are all there is to run.
#[inline]
pub fn stays_off() -> bool {
    !on() && (cfg!(feature = "diagnostics") || !alternated())
}

/// It is played and measured on NVIDIA's cards alone so far.
fn by_default_on(vendor: u32) -> bool {
    vendor == crate::vendor::NVIDIA
}

/// The switch was given, or is alternated: the card has no say.
fn told() -> bool {
    static TOLD: OnceLock<bool> = OnceLock::new();
    *TOLD.get_or_init(|| std::env::var_os("TEMPO_NATIVE").is_some() || alternated())
}

fn alternated() -> bool {
    static ALTERNATED: OnceLock<bool> = OnceLock::new();
    *ALTERNATED.get_or_init(|| std::env::var("TEMPO_AB").is_ok_and(|v| v.contains("TEMPO_NATIVE")))
}

/// An entry of a table that a pipeline's programs read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub(crate) struct Fetch {
    pub(crate) entry: u16,
    /// Its class in the layout ([`SRV`] and the others).
    class: u8,
    /// A program takes its word as a view's slot alone: a buffer view's bytes may not be named by
    /// their place.
    pub(crate) slot_only: bool,
    place: Place,
    /// The layout has a word for it, `line`; else it shows nothing.
    named: bool,
    line: u32,
}

/// What a pipeline's programs read of one table.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Fetches {
    /// The same for tables that are read alike, whatever the pipeline; never 0.
    key: u64,
    /// The words of the list its programs read it through; 0: they do not.
    pub(crate) len: u16,
    /// Its entries among the recipe's.
    first: u16,
    count: u16,
    pub(crate) param: u8,
    /// They may read any entry.
    every: bool,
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

/// The entries and the constant buffers that a recipe has room for in one piece; one with more has
/// them apart.
const ENTRIES: usize = 40;
const BOUND: usize = 6;

/// What a pipeline's programs read of the engine's tables, for one set of layouts: in one piece,
/// whose lines are asked for at once, for a pipeline comes round when nothing of it is in the
/// processor's caches.
#[derive(Debug)]
#[repr(C, align(64))]
pub(crate) struct Recipe {
    /// Its number, never given twice; from 1 on.
    id: u64,
    /// Of these tables: their layouts and root parameters.
    layouts: [u64; TABLES],
    params: [u8; TABLES],
    refused: Option<Why>,
    lines: u8,
    count: u8,
    plan: Option<Box<plan::Plan>>,
    apart: Option<Box<(Vec<Fetch>, Vec<From>)>>,
    pub(crate) tables: [Fetches; TABLES],
    entries: [Fetch; ENTRIES],
    promoted: [Option<From>; BOUND],
}

/// The recipes of a host pipeline, one a set of layouts it was drawn with.
#[derive(Debug, Default)]
pub(crate) struct Recipes(OnceLock<Box<(Recipe, Recipes)>>);

impl Recipes {
    #[inline]
    fn of(
        &self,
        p: &HostPipeline,
        of: &[Table; TABLES],
        place: fn(Shows, u32) -> Place,
    ) -> &Recipe {
        let (recipe, more) = &**self
            .0
            .get_or_init(|| Box::new((Recipe::new(p, of, place), Recipes::default())));
        recipe.ask();
        let of_these =
            |i: usize| (recipe.layouts[i], recipe.params[i]) == (of[i].layout, of[i].param);
        if (0..TABLES).all(of_these) {
            recipe
        } else {
            more.of(p, of, place)
        }
    }
}

fn shows(class: u8) -> Shows {
    match u32::from(class) {
        UAV => Shows::Written,
        CBV => Shows::Constants,
        _ => Shows::Read,
    }
}

fn has(bits: &[u64], k: u32) -> bool {
    bits.get(k as usize / 64)
        .is_some_and(|w| w & 1 << (k % 64) != 0)
}

/// Whether the layer looks into what the program `hash` is given: draws', by their constants
/// (`crate::draw`'s `hud_viewport`, `native_frontend_viewport`, `tonemap_gain`); dispatches', by
/// their tables (`rr_hit_distance`, `rr_outliers`, `written_3d`), or has a variant of it run
/// (`rr_variant`, `crate::pipeline::lighter`).
fn watched(hash: &str) -> bool {
    const HASHES: [&str; 6] = [
        "2372f66e8b65736f",
        "67e814f3c3be6dac",
        "0602c2384acbb3b2",
        crate::tonemap::BLIT,
        crate::tonemap::BAKE,
        crate::rrhit::RESOLVE,
    ];
    HASHES.contains(&hash)
        || crate::rrglass::RESOLVES.contains(&hash)
        || crate::rroutliers::RESOLVES.iter().any(|r| r.0 == hash)
        || u64::from_str_radix(hash, 16).is_ok_and(|hash| {
            tempo_shader::emit::rr_signal_of(hash).is_some()
                || tempo_shader::emit::has_joined(hash)
                || crate::own_shaders::has(hash)
        })
}

impl Recipe {
    fn new(p: &HostPipeline, of: &[Table; TABLES], place: fn(Shows, u32) -> Place) -> Recipe {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let mut recipe = Recipe {
            id: LAST.fetch_add(1, Relaxed) + 1,
            layouts: of.map(|t| t.layout),
            params: of.map(|t| t.param),
            refused: None,
            lines: 0,
            count: 0,
            plan: None,
            tables: Default::default(),
            entries: [Fetch::default(); ENTRIES],
            promoted: [None; BOUND],
            apart: None,
        };
        let mut found = (Vec::new(), Vec::new());
        recipe.refused = recipe.fill(p, place, &mut found).err();
        if recipe.refused.is_some() {
            return recipe;
        }
        if found.0.len() <= ENTRIES && found.1.len() <= BOUND {
            recipe.entries[..found.0.len()].copy_from_slice(&found.0);
            for (to, from) in recipe.promoted.iter_mut().zip(&found.1) {
                *to = Some(*from);
            }
            recipe.count = found.1.len() as u8;
        } else {
            recipe.apart = Some(Box::new(found));
        }
        let planned = plan::Plan::new(p, &recipe);
        let which = planned.as_ref().map_or_else(|&why| 1 + why as usize, |_| 0);
        PLANS[which].fetch_add(1, Relaxed);
        recipe.plan = planned.ok().map(Box::new);
        recipe.lines = recipe.plan.as_ref().map_or(0, |p| p.lines() as u8);
        recipe
    }

    /// Asks the processor for what most recipes have something in.
    #[inline]
    fn ask(&self) {
        let at = std::ptr::from_ref(self) as usize;
        for line in 1..6 {
            crate::ahead::ask(at + 64 * line);
        }
        crate::ahead::ask(at + std::mem::offset_of!(Recipe, promoted));
    }

    #[inline]
    fn fetches(&self, table: usize) -> &[Fetch] {
        let Fetches { first, count, .. } = self.tables[table];
        let all = match &self.apart {
            None => &self.entries[..],
            Some(apart) => &apart.0,
        };
        &all[usize::from(first)..usize::from(first + count)]
    }

    fn promoted(&self) -> impl Iterator<Item = &From> {
        let apart = self.apart.as_ref().map_or(&[][..], |a| &a.1);
        let here = &self.promoted[..usize::from(self.count)];
        here.iter().flatten().chain(apart)
    }

    /// What the programs of `p` read, into the tables, `entries` and the constant buffers `bound`.
    fn fill(
        &mut self,
        p: &HostPipeline,
        place: fn(Shows, u32) -> Place,
        (entries, bound): &mut (Vec<Fetch>, Vec<From>),
    ) -> Result<(), Why> {
        use tempo_shader::emit::{USER_VIEW_ADDRESS, sites};
        #[derive(Default)]
        struct Read {
            len: u32,
            kinds: Vec<Option<ResourceType>>,
            slots: Vec<u64>,
            every: bool,
        }
        let mut reads: [Read; TABLES] = Default::default();
        let (params, layouts) = (self.params, self.layouts);
        let table_of = |slot: u8| {
            let i = (0..TABLES).find(|&i| params[i] == slot && layouts[i] != 0);
            i.ok_or(Why::Table)
        };
        for stage in &p.stages {
            if stage.shader.shape || watched(&stage.shader.hash) {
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
            let layout = Layout::transient(layouts[i]).ok_or(Why::Table)?;
            let mut lines = vec![None; layout.count as usize];
            for (class, words) in layout.runs() {
                for &word in words {
                    if let Some(line) = lines.get_mut(crate::tablefill::index(word) as usize) {
                        *line = Some((class as u8, word));
                    }
                }
            }
            let len = if read.every {
                read.len.max(layout.count)
            } else {
                read.len
            };
            let first = entries.len();
            for k in 0..len {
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
                let class = line.map_or(of_kind, |l| l.0);
                entries.push(Fetch {
                    entry: k as u16,
                    class,
                    slot_only: read.every || has(&read.slots, k),
                    place: line.map_or(Place::default(), |l| place(shows(class), l.1)),
                    named: line.is_some(),
                    line: line.map_or(0, |l| l.1),
                });
            }
            let small = |n: usize| u16::try_from(n).map_err(|_| Why::Table);
            let key = {
                use std::hash::{Hash, Hasher};
                let mut key = std::collections::hash_map::DefaultHasher::new();
                (self.params[i], len, &entries[first..]).hash(&mut key);
                key.finish().max(1)
            };
            self.tables[i] = Fetches {
                key,
                len: small(len as usize)?,
                first: small(first)?,
                count: small(entries.len() - first)?,
                param: self.params[i],
                every: read.every,
            };
        }
        for stage in &p.stages {
            for place in &stage.translated().host.promoted_cbvs {
                let table = table_of(place.slot)?;
                let Fetches { first, count, .. } = self.tables[table];
                let fetches = &entries[usize::from(first)..][..usize::from(count)];
                let at = fetches
                    .iter()
                    .position(|f| u32::from(f.entry) == place.entry)
                    .ok_or(Why::Table)?;
                bound.push(From {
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

/// The tables of a draw, or of a dispatch, written down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Resolved {
    pub(crate) compute: bool,
    /// The host pipeline they are for, by its address: it stands while the notes hold the title's.
    pub(crate) host: usize,
    /// Its plan, by its address (0: it has none), which stands as long; and the lines of it that
    /// are read.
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

/// What a context's draws, or its dispatches, have now, on the title's side of the notes.
#[derive(Default)]
struct Now {
    /// The recipe the last ones' tables were found by ([`Recipe::id`]); 0: none was, or the
    /// engine's function bound the tables since.
    recipe: u64,
    tables: [Standing; TABLES],
    /// The layer's tables are behind: some changed that the engine's function did not bind.
    behind: bool,
    last: u32,
    /// The write locks opened on buffer objects when they were last asked for
    /// (`crate::bufobj::opened`).
    opened: u64,
    checked: check::Last,
}

#[derive(Default)]
struct Standing {
    found: Found,
    /// The layout and the ready table it is of.
    of: (u64, u64),
    /// What was fetched of it ([`Fetches::key`]; 0: it is to be found again), and the words as they
    /// were found, one a fetch.
    key: u64,
    raw: Vec<u32>,
    /// By entry: its word as it was found since the table last showed something else, and the
    /// `turn` it was found in. Another pipeline reads other entries of the same table.
    known: Vec<(u32, u32)>,
    turn: u32,
    /// Plain views among them are of buffer objects: found again once a lock opens on one.
    objects: bool,
}

impl Standing {
    /// The table shows something else.
    fn changed(&mut self) {
        self.key = 0;
        self.objects = false;
        self.turn = self.turn.wrapping_add(1);
        if self.turn == 0 {
            self.known.clear();
        }
    }

    /// Nothing written down of it may be named any more.
    fn end(&mut self) {
        self.found = Found::default();
        self.changed();
    }
}

/// The tables written down in a list's notes.
#[derive(Default)]
pub(crate) struct Tables {
    pub(crate) all: Vec<Resolved>,
    pub(crate) words: Vec<u32>,
    pub(crate) asked: Vec<Asked>,
    promoted: Vec<Promoted>,
    late: Vec<Late>,
    /// Of draws, of dispatches.
    now: [Now; 2],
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
        for now in &mut self.now {
            (now.recipe, now.behind) = (0, false);
            now.tables.iter_mut().for_each(Standing::end);
        }
    }

    /// The bound views of the work whose tables are at `at`, in the order of its pipeline's.
    pub(crate) fn bound(&self, at: usize) -> impl Iterator<Item = Result<(u64, u8), &Late>> {
        let bound = self.all[at].promoted.of(&self.promoted).iter();
        bound.map(|b| match b.gpu {
            0 => Err(&self.late[b.late as usize]),
            gpu => Ok((gpu, b.early)),
        })
    }

    /// The records of the bound views at `at`, where they are to be checked ([`check`]).
    pub(crate) fn bound_records(&self, at: usize) -> impl Iterator<Item = &Late> {
        let bound = self.all[at].promoted.of(&self.promoted).iter();
        bound.filter_map(|b| self.late.get(b.late as usize))
    }

    /// The tables of `old` at `at`, the last its notes set for draws and for dispatches, as the
    /// first of these, which go on from them; with the title's side as it stood.
    pub(crate) fn go_on(&mut self, old: &mut Tables, at: [Option<u32>; 2]) -> [Option<u32>; 2] {
        self.now = std::mem::take(&mut old.now);
        [0, 1].map(|c| self.carried(old, c, at[c]))
    }

    fn carried(&mut self, old: &Tables, c: usize, at: Option<u32>) -> Option<u32> {
        let state = &mut self.now[c];
        let Some(&(mut resolved)) = at.and_then(|at| old.all.get(at as usize)) else {
            // (Nothing of the old notes' may be named from here on.)
            state.tables.iter_mut().for_each(Standing::end);
            state.recipe = 0;
            return None;
        };
        for (found, now) in resolved.tables.iter_mut().zip(&mut state.tables) {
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
                now.end();
            }
        }
        let first = self.promoted.len();
        for &(mut bound) in resolved.promoted.of(&old.promoted) {
            if bound.gpu == 0 || check::on() {
                self.late.extend(old.late.get(bound.late as usize));
                bound.late = (self.late.len() as u32).saturating_sub(1);
            }
            self.promoted.push(bound);
        }
        resolved.promoted = Span::since(first, self.promoted.len());
        self.all.push(resolved);
        Some(self.all.len() as u32 - 1)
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

/// The most entries whose records are looked for at once.
const AT_ONCE: usize = 32;

/// Whether the `known` word of an entry (with the turn it was found in) does for `f` in this `turn`.
/// (Another pipeline may have read a buffer's bytes by their place where this one takes the view's
/// slot, which is found from the record.)
#[inline(always)]
fn stands(known: (u32, u32), turn: u32, f: &Fetch) -> bool {
    known.0 == turn && !(f.slot_only && known.1 & (PLACE | BYTES) == PLACE | BYTES)
}

/// Finds the words of table `i` of draws (`c` 0) or dispatches, which is `table`: what `recipe` reads
/// of it. The records are found by `context`, or by `record` where an object is not there yet.
fn find(
    all: &mut Tables,
    (c, i): (usize, usize),
    recipe: &Recipe,
    context: usize,
    table: &Table,
    null: u32,
    record: &mut impl FnMut(Shows, u32) -> u64,
) {
    /// The record of nothing.
    #[repr(align(32))]
    struct Nothing([u64; 4]);
    static NOTHING: Nothing = Nothing([0; 4]);
    let (fetches, len) = (recipe.fetches(i), usize::from(recipe.tables[i].len));
    let fed = fillwords::fed();
    let mark = stage::mark();
    let Tables {
        words, asked, now, ..
    } = all;
    let Now { tables, last, .. } = &mut now[c];
    let Standing {
        raw,
        known,
        turn,
        objects,
        ..
    } = &mut tables[i];
    let turn = turn.wrapping_add(1);
    if known.len() < len {
        known.resize(len, (0, 0));
    }
    raw.clear();
    raw.reserve(fetches.len());
    let (first, asks) = (words.len(), asked.len());
    words.resize(first + len, null);
    for some in fetches.chunks(AT_ONCE) {
        // Where the records lie, 0 for an entry whose word is known: the addresses alone, so that
        // the processor fetches the objects side by side.
        let mut at = [0; AT_ONCE];
        for (to, f) in at.iter_mut().zip(some) {
            if stands(known[usize::from(f.entry)], turn, f) {
                continue;
            }
            // SAFETY: the promises made to [`tables`].
            let address = unsafe { address(context, table, f, record) };
            *to = match address {
                0 => (&raw const NOTHING.0) as u64,
                at => at,
            };
        }
        for (f, &record) in some.iter().zip(&at) {
            let word = if record == 0 {
                known[usize::from(f.entry)].1
            } else {
                let mut word = fillwords::shared(record, fed, f.class.into());
                if fillwords::is_staged(word) && word & (PLAIN | NOTED) != 0 {
                    stage::word_used(word & SLOT, mark);
                    if word & (PLAIN | TEXTURE) == PLAIN
                        && let Some(open) = stage::object(word & SLOT)
                    {
                        *objects = true;
                        // (The list notes the object: its bytes go up ahead of it.)
                        word ^= if open { PLAIN | NOTED } else { 0 };
                    }
                }
                word
            };
            raw.push(word);
            let k = first + usize::from(f.entry);
            if fillwords::is_staged(word) {
                words[k] = word & SLOT;
            } else if word & PLACE != 0 && !(f.slot_only && word & BYTES != 0) {
                words[k] = tempo_shader::emit::CONSTANTS_IN_HEAP | word & (BYTES - 1);
            } else if word != NULL {
                asked.push(Asked {
                    entry: f.entry,
                    class: f.class,
                    view: word & PLACE != 0,
                    record: record_at(record),
                });
                // (Its record is read again by whoever asks next.)
                continue;
            }
            known[usize::from(f.entry)] = (turn, word);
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
    tables[i].found = Found {
        id: *last,
        param: recipe.tables[i].param,
        words: list,
        reads: Span::since(reads, words.len()),
        asked: Span::since(asks, asked.len()),
    };
}

/// Where the record of an entry of `table` lies, 0 where there is none: in a table that came ready,
/// or named by the object bound to its slot.
///
/// # Safety
/// `context` is a context of the engine's that the calling thread records into, and the entry's place
/// is of its slots.
#[inline(always)]
unsafe fn address(
    context: usize,
    table: &Table,
    f: &Fetch,
    record: &mut impl FnMut(Shows, u32) -> u64,
) -> u64 {
    if table.ready != 0 {
        return table.ready + u64::from(f.entry) * 32;
    }
    if !f.named {
        return 0;
    }
    // SAFETY: the caller's: an object, and the bytes that wait for it.
    let (object, waits) = unsafe {
        (
            ((context + usize::from(f.place.object)) as *const usize).read(),
            ((context + usize::from(f.place.waits)) as *const u16).read(),
        )
    };
    if object == 0 || (f.place.waits != 0 && waits != 0) {
        return record(shows(f.class), f.line);
    }
    // SAFETY: an object the engine has bound keeps the address of its view's record there.
    unsafe { ((object + usize::from(f.place.view)) as *const u64).read() }
}

/// Work for the card: a draw or a dispatch in one of the title's lists.
#[derive(Clone, Copy, Debug)]
pub struct Work {
    /// The title's list and pipeline object.
    pub list: usize,
    pub pipeline: usize,
    pub compute: bool,
    /// The draw leaves out pixels of the quad.
    pub quads: bool,
    /// A bit a table that shows something else since the last call for work of its kind.
    pub changed: u32,
    /// The engine's context that has them, and where it names what a line of a layout (what it shows,
    /// the layout's word) shows.
    pub context: usize,
    pub place: fn(Shows, u32) -> Place,
}

/// The tables of `work` found and written down, if they can be. `record` gives the address of the
/// record that a line of a layout has now, where no object is bound to its slot or bytes wait there.
///
/// It is called where the engine's own function would bind them.
///
/// # Safety
/// `work.context` is a context of the engine's that the calling thread records into; what
/// `work.place` gives is right for it, and `tables` are its own.
pub unsafe fn tables(
    work: Work,
    tables: &[Table; TABLES],
    record: impl FnMut(Shows, u32) -> u64,
) -> Answer {
    let Work { list, compute, .. } = work;
    let counts = &COUNTS[usize::from(compute)];
    let Some(mut notes) = crate::list::noting(list as This) else {
        if crate::cardzones::times() {
            counts[4 + Why::List as usize].fetch_add(1, Relaxed);
        }
        return Answer::Engine { all: true };
    };
    // SAFETY: the caller's.
    match unsafe { written(&mut notes, work, tables, record) } {
        Ok(()) => Answer::Done,
        Err(why) => {
            if crate::cardzones::times() {
                counts[4 + why as usize].fetch_add(1, Relaxed);
            }
            let now = &mut notes.native.now[usize::from(compute)];
            now.recipe = 0;
            // (What changed is taken by the engine's function: ours is to be found again.)
            for (i, t) in now.tables.iter_mut().enumerate() {
                if work.changed & 1 << i != 0 {
                    t.changed();
                }
            }
            Answer::Engine {
                all: std::mem::take(&mut now.behind),
            }
        }
    }
}

unsafe fn written(
    notes: &mut crate::defer::Notes,
    work: Work,
    tables: &[Table; TABLES],
    mut record: impl FnMut(Shows, u32) -> u64,
) -> Result<(), Why> {
    let (compute, changed) = (work.compute, work.changed);
    let c = usize::from(compute);
    if !on() {
        return Err(Why::List);
    }
    if work.quads {
        return Err(Why::Quad);
    }
    let host = crate::pipeline::host_pipeline(work.pipeline as This).ok_or(Why::Pipeline)?;
    if host.compute != compute {
        return Err(Why::Pipeline);
    }
    let null = crate::descriptor::host::fed_null().ok_or(Why::Heap)?;
    let copy = crate::heapfeed::fed_copy().ok_or(Why::Heap)?;
    let recipe = host.native.of(host, tables, work.place);
    if let Some(why) = recipe.refused {
        return Err(why);
    }
    // (Before any staged slot is looked at.)
    notes.live.get_mut().begin();
    let all = &mut notes.native;
    let check = check::on();
    if check {
        all.now[c].checked = check::Last::of(notes.notes.len(), recipe);
    }
    let mut new = all.now[c].recipe != recipe.id;
    let mut found = 0;
    // (The layer's tables are not told of what changes here.)
    all.now[c].behind |= changed != 0;
    // (Before any object's lock is looked at.)
    let opened = crate::bufobj::opened();
    if std::mem::replace(&mut all.now[c].opened, opened) != opened {
        let of_objects = all.now[c].tables.iter_mut().filter(|t| t.objects);
        of_objects.for_each(Standing::changed);
    }
    for (i, fetches) in recipe.tables.iter().enumerate() {
        let table = &tables[i];
        let standing = &mut all.now[c].tables[i];
        if changed & 1 << i != 0 {
            standing.changed();
        }
        // (Another pipeline may read a table this one does not: it is found then.)
        if fetches.len == 0 {
            continue;
        }
        if standing.of != (table.layout, table.ready) {
            standing.changed();
            standing.of = (table.layout, table.ready);
        }
        if standing.key == fetches.key {
            continue;
        }
        if table.ready != 0 && fetches.every {
            return Err(Why::Every);
        }
        standing.key = fetches.key;
        find(all, (c, i), recipe, work.context, table, null, &mut record);
        found += 1;
        new = true;
    }
    if crate::cardzones::times() {
        COUNTS[c][0].fetch_add(1, Relaxed);
        COUNTS[c][1].fetch_add(found, Relaxed);
    }
    if !new {
        return Ok(());
    }
    let (first, late) = (all.promoted.len(), all.late.len());
    for from in recipe.promoted() {
        let i = usize::from(from.table);
        let word = all.now[c].tables[i].raw[usize::from(from.fetch)];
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
        if gpu == 0 || check {
            let f = &recipe.fetches(i)[usize::from(from.fetch)];
            // SAFETY: the caller's.
            let at = unsafe { address(work.context, &tables[i], f, &mut record) };
            all.late.push(Late {
                record: record_at(at),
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
        COUNTS[c][2].fetch_add(promoted.len.into(), Relaxed);
        COUNTS[c][3].fetch_add((all.late.len() - late) as u64, Relaxed);
    }
    let mut of = [Found::default(); TABLES];
    for (i, fetches) in recipe.tables.iter().enumerate() {
        if fetches.len != 0 {
            of[i] = all.now[c].tables[i].found;
        }
    }
    let plan = recipe.plan.as_deref();
    all.all.push(Resolved {
        compute,
        host: std::ptr::from_ref(host) as usize,
        plan: plan.map_or(0, |p| std::ptr::from_ref(p) as usize),
        lines: recipe.lines,
        tables: of,
        promoted,
    });
    (all.now[c].recipe, all.now[c].behind) = (recipe.id, true);
    let at = all.all.len() as u32 - 1;
    notes.notes.push(crate::defer::Note::Tables(at));
    Ok(())
}

/// The title's root constants from the first on, as the console's list is given them.
pub fn constants(list: usize, compute: bool, param: u8, values: &[u32]) {
    crate::list::root_constants(list as This, compute, param.into(), values);
}

/// A root view at the title's address `address`, of `size` bytes (0: the engine has no count of them).
pub fn view(list: usize, compute: bool, param: u8, address: u64, size: u64) {
    crate::list::root_view(list as This, compute, param.into(), address, size);
}

/// Behind the report of the card's time (`TEMPO_CARD_TIMES`), over `frames` frames.
pub(crate) fn report(frames: f64) {
    let per_frame = |n: &AtomicU64| n.swap(0, Relaxed) as f64 / frames.max(1.0);
    let of = COUNTS.each_ref().map(|c| c.each_ref().map(per_frame));
    let lost = LOST.swap(0, Relaxed);
    let [plain, noted, others] = VIEWS.each_ref().map(per_frame);
    if of.iter().flatten().all(|&n| n == 0.0) && lost == 0 {
        return;
    }
    let told = |v: &[f64; 4 + WHYS]| {
        let left: Vec<String> = NAMES
            .iter()
            .zip(&v[4..])
            .filter(|(_, n)| **n > 0.0)
            .map(|(name, n)| format!("{name} {n:.1}"))
            .collect();
        format!(
            "{:.0} times, {:.0} tables, {:.0} bound views of which {:.0} found late, left to the engine's \
             function: {}",
            v[0],
            v[1],
            v[2],
            v[3],
            if left.is_empty() {
                "none".to_owned()
            } else {
                left.join(", ")
            },
        )
    };
    tracing::info!(
        "tables found on the title's thread (TEMPO_NATIVE), per frame: draws' {}; dispatches' {}; \
         {plain:.0} views plain, {noted:.0} noted and {others:.0} neither; lost in all these frames: {lost}; \
         pipelines with a plan {}, without: program {}, argument {}, room {}",
        told(&of[0]),
        told(&of[1]),
        PLANS[0].load(Relaxed),
        PLANS[1].load(Relaxed),
        PLANS[2].load(Relaxed),
        PLANS[3].load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_by_default_on_nvidia_s_cards_alone() {
        use crate::vendor::{AMD, INTEL, NVIDIA};
        assert!(by_default_on(NVIDIA));
        // (0: the maker is not known)
        assert!(![AMD, INTEL, 0].into_iter().any(by_default_on));
    }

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
                compute: false,
                host: 1,
                plan: 0,
                lines: 0,
                tables: [none, none, first, none],
                promoted: Span { at: 0, len: 1 },
            },
            Resolved {
                compute: false,
                host: 2,
                plan: 0,
                lines: 0,
                tables,
                promoted: Span { at: 1, len: 2 },
            },
        ];
        for (standing, found) in old.now[0].tables.iter_mut().zip(tables) {
            (standing.found, standing.key) = (found, u64::from(found.id));
        }
        old.now[0].recipe = 6;
        old
    }

    #[test]
    fn a_cut_carries_the_last_tables_with_what_they_name() {
        let (mut old, mut new) = (old(), Tables::default());
        assert_eq!(new.go_on(&mut old, [Some(1), None]), [Some(0), None]);
        let now = new.all[0];
        assert_eq!((new.all.len(), now.host), (1, 2));
        assert_eq!(now.tables[0].words.of(&new.words), [10, 11, 12]);
        assert_eq!(now.tables[0].reads.of(&new.words), [77]);
        assert_eq!(now.tables[0].asked.of(&new.asked)[0].entry, 1);
        assert_eq!(now.tables[2].words.of(&new.words), [9, 9]);
        let bound = now.promoted.of(&new.promoted).iter().map(|p| p.gpu);
        assert!(bound.eq([0x200, 0x300]));
        // The title's side goes on: what stood is not found again, and is named where it is now.
        let now = &new.now[0];
        assert_eq!(now.recipe, 6);
        assert_eq!((now.tables[0].key, now.tables[2].key), (5, 4));
        assert_eq!(
            now.tables[0].found.words.of(&new.words),
            [10, 11, 12],
            "a later draw's table names the new notes' words"
        );
    }

    #[test]
    fn a_cut_after_the_engines_own_tables_carries_none() {
        let (mut old, mut new) = (old(), Tables::default());
        assert_eq!(new.go_on(&mut old, [None; 2]), [None; 2]);
        assert!(new.all.is_empty() && new.words.is_empty());
        assert_eq!(new.now[0].recipe, 0);
        assert!(new.now[0].tables.iter().all(|t| t.key == 0));
    }

    #[test]
    fn a_cut_carries_the_draws_tables_and_the_dispatches() {
        let (mut old, mut new) = (old(), Tables::default());
        old.all[0].compute = true;
        let dispatch = old.all[0].tables[2];
        (old.now[1].tables[2].found, old.now[1].tables[2].key) = (dispatch, 8);
        old.now[1].recipe = 9;
        assert_eq!(new.go_on(&mut old, [Some(1), Some(0)]), [Some(0), Some(1)]);
        let [draw, dispatch] = [new.all[0], new.all[1]];
        assert_eq!((draw.host, dispatch.host), (2, 1));
        assert!(!draw.compute && dispatch.compute);
        assert_eq!(dispatch.tables[2].words.of(&new.words), [9, 9]);
        let bound = |r: Resolved| -> Vec<u64> {
            let bound = r.promoted.of(&new.promoted).iter();
            bound.map(|p| p.gpu).collect()
        };
        assert_eq!(
            (bound(draw), bound(dispatch)),
            (vec![0x200, 0x300], vec![0x100])
        );
        assert_eq!((new.now[0].recipe, new.now[1].recipe), (6, 9));
        assert_eq!((new.now[0].tables[2].key, new.now[1].tables[2].key), (4, 8));
    }

    #[test]
    fn a_table_found_since_the_last_draw_is_found_again_after_a_cut() {
        let (mut old, mut new) = (old(), Tables::default());
        // (The table was found for a draw that then was left to the engine's function.)
        old.now[0].tables[0].found.id = 7;
        new.go_on(&mut old, [Some(1), None]);
        let tables = &new.now[0].tables;
        assert_eq!((tables[0].key, tables[2].key), (0, 4));
    }

    #[test]
    fn a_record_is_found_by_the_object_bound_to_its_slot_or_in_a_ready_table() {
        // An object whose view's record lies at 0x700, bound to the slot at 8; at 16 one whose
        // bytes wait (at 24); nothing at 0.
        let object = [0u64, 0x700];
        let bound = object.as_ptr() as u64;
        let context = [0, bound, bound, 5];
        let fetch = |object, waits, line| Fetch {
            entry: 2,
            class: CBV as u8,
            named: line != 0,
            line,
            place: Place {
                object,
                waits,
                view: 8,
            },
            ..Fetch::default()
        };
        let all = [
            fetch(8, 0, 1),
            fetch(16, 24, 2),
            fetch(0, 0, 3),
            fetch(8, 0, 0),
        ];
        let mut asked = Vec::new();
        let mut table = Table::default();
        let mut found = |table: &Table| {
            all.map(|f| {
                let mut record = |shows, line: u32| {
                    assert_eq!(shows, Shows::Constants);
                    asked.push(line);
                    u64::from(line) * 0x1000
                };
                // SAFETY: the test's context, whose places are within it.
                unsafe { address(context.as_ptr() as usize, table, &f, &mut record) }
            })
        };
        assert_eq!(found(&table), [0x700, 0x2000, 0x3000, 0]);
        table.ready = 0x9000;
        assert_eq!(found(&table), [0x9040; 4]);
        assert_eq!(asked, [2, 3]);
    }

    #[test]
    fn a_table_that_shows_something_else_has_no_known_word() {
        let mut standing = Standing {
            known: vec![(1, 0), (0, 0)],
            ..Standing::default()
        };
        // (A word's turn is one more than the table's count, so that none is known at first.)
        let known = |s: &Standing| s.known.iter().any(|k| k.0 == s.turn.wrapping_add(1));
        assert!(known(&standing));
        standing.changed();
        assert!(!known(&standing));
        standing.turn = u32::MAX;
        standing.changed();
        assert!(standing.known.is_empty());
    }

    #[test]
    fn a_buffer_read_by_its_bytes_and_then_by_its_view_is_found_from_its_record() {
        #[repr(align(32))]
        struct Records([[u64; 4]; 3]);
        // A view of no slot yet, which the recording thread makes from this record.
        let view = u64::from(u32::from_le_bytes(*b"vVIE")) | 7 << 32;
        let records = Records([[0; 4], [0; 4], [view, 1, 2, 3]]);
        let table = Table {
            param: 3,
            layout: 1,
            ready: records.0.as_ptr() as u64,
        };
        let asked_by = |slot_only| {
            let mut recipe = Recipe {
                id: 1,
                layouts: [0; TABLES],
                params: [0; TABLES],
                refused: None,
                lines: 0,
                count: 1,
                plan: None,
                apart: None,
                tables: Default::default(),
                entries: [Fetch::default(); ENTRIES],
                promoted: [None; BOUND],
            };
            (recipe.tables[0].len, recipe.tables[0].count) = (3, 1);
            recipe.entries[0] = Fetch {
                entry: 2,
                slot_only,
                ..Fetch::default()
            };
            let mut all = Tables::default();
            // The pipeline before took the entry's bytes by their place.
            all.now[0].tables[0].known = vec![(0, 0), (0, 0), (1, PLACE | BYTES | 5)];
            let no_line = &mut |_, _| unreachable!();
            find(&mut all, (0, 0), &recipe, 0, &table, 0, no_line);
            let asked: Vec<_> = all.asked.iter().map(|a| (a.entry, a.record)).collect();
            (all.words[2], asked)
        };
        assert_eq!(
            asked_by(false),
            (tempo_shader::emit::CONSTANTS_IN_HEAP | 5, vec![]),
            "the bytes still lie where they did"
        );
        assert_eq!(asked_by(true).1, [(2, records.0[2])]);
    }

    #[test]
    fn a_recipes_entries_lie_in_the_lines_that_are_asked_for() {
        assert_eq!(size_of::<Fetch>(), 16);
        assert_eq!(size_of::<Fetches>(), 16);
        assert_eq!(std::mem::offset_of!(Recipe, tables), 64);
        assert_eq!(std::mem::offset_of!(Recipe, entries), 128);
    }
}

//! Packs of the title's textures (`tempo textures` makes them, `tempo_formats::texpack`): the
//! levels a mip change reads, unpacked by the card straight into the change's texture.
//!
//! The title reads a texture's levels from one of its archives in blocks, which the processor
//! unpacks, takes out of the console's tiles and copies into upload memory. A pack holds the same
//! levels already laid out as Direct3D 12 copies them, so the first of those reads to start takes
//! all of them ([`route`]): the card reads and unpacks the pack's units into a texture of its own
//! (`crate::directstorage`), the title's reads wait for it without running, and the change shows
//! that texture (`crate::mips`, [`Hold::filled`]). Whatever a pack cannot serve exactly, and
//! whatever fails, is read the title's way.
//!
//! A pack serves only the archive it was made from: the same length, write time and table.
//!
//! The idea, the packs' format and the rules of what they may serve are larp-more-better 0.9.1's
//! (`crates/larp-gpu/src/ttpf_packs.rs` at `8e9044a`, GPL-3.0-or-later).

use std::collections::HashMap;
use std::ops::Range;
use std::os::windows::fs::{FileExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use tempo_formats::texpack::{self, HEADER, Header, Pack, Unit};
use tempo_formats::ttpf::{Archive, Block, Record};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_DESC, ID3D12Device,
};

use crate::directstorage::{self, Fill, Queue, STAGING};
use crate::mips::{Hold, Target};
use crate::texevents::Hosted;

/// The ending of the title's texture archives.
pub const ARCHIVE: &str = "ttpf";
/// The ending of a pack, larp-more-better's own (the format is the same).
pub const PACK: &str = "txp";

/// How the packs are used (the `texture_packs` option, `TEMPO_TEXTURE_PACKS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    Off,
    On,
    /// Every read is made the title's way, and what a pack has for it is compared with it.
    Check,
}

fn used() -> Use {
    static USE: OnceLock<Use> = OnceLock::new();
    *USE.get_or_init(
        || match tempo_switch::value_or("TEMPO_TEXTURE_PACKS", "0").as_deref() {
            Some("1") => Use::On,
            Some("check") => Use::Check,
            _ => Use::Off,
        },
    )
}

static FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// Where this run's packs are.
pub fn use_folder(folder: PathBuf) {
    let _ = FOLDER.set(folder);
}

/// An archive the title opened and the pack that stands for it, once a thread has looked at both.
pub struct Binding(OnceLock<Option<Bound>>);

struct Bound {
    pack: Pack,
    file: Arc<directstorage::File>,
    path: PathBuf,
    /// The archive's own, by their place in it.
    blocks: Vec<Block>,
}

/// The pack for the archive the title opened as `name`; none where the packs are off or there is
/// none for it.
pub fn bind(name: &str, archive: &std::fs::File) -> Option<Arc<Binding>> {
    if used() == Use::Off {
        return None;
    }
    let name = Path::new(name);
    if !name
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ARCHIVE))
    {
        return None;
    }
    let pack = find(FOLDER.get()?, name)?;
    let archive = archive.try_clone().ok()?;
    let binding = Arc::new(Binding(OnceLock::new()));
    let theirs = binding.clone();
    std::thread::Builder::new()
        .name("tempo-texture-pack".into())
        .spawn(move || {
            let bound = open(&pack, &archive);
            if let Err(why) = &bound {
                tracing::warn!(pack = %pack.display(), "texture packs: a pack is not used, its archive is read the title's way: {why}");
            }
            let _ = theirs.0.set(bound.ok());
        })
        .ok()?;
    Some(binding)
}

/// A path's names in lower case, its ending left out.
fn names(path: &Path) -> Vec<String> {
    path.with_extension("")
        .components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

/// The pack in `folder` whose path there is the end of the archive's, the longest such.
fn find(folder: &Path, archive: &Path) -> Option<PathBuf> {
    static PACKS: OnceLock<Vec<(Vec<String>, PathBuf)>> = OnceLock::new();
    let packs = PACKS.get_or_init(|| {
        let mut found = Vec::new();
        list(folder, folder, &mut found);
        tracing::info!(packs = found.len(), "texture packs: found");
        found
    });
    let asked = names(archive);
    packs
        .iter()
        .filter(|(names, _)| !names.is_empty() && asked.ends_with(names))
        .max_by_key(|(names, _)| names.len())
        .map(|(_, path)| path.clone())
}

fn list(dir: &Path, root: &Path, out: &mut Vec<(Vec<String>, PathBuf)>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            list(&path, root, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(PACK))
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push((names(rel), path.clone()));
        }
    }
}

fn read_at(file: &std::fs::File, mut at: u64, mut out: &mut [u8]) -> std::io::Result<()> {
    while !out.is_empty() {
        let n = file.seek_read(out, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        out = &mut out[n..];
        at += n as u64;
    }
    Ok(())
}

/// The pack at `path`, if it was made from `archive` as it is now.
fn open(path: &Path, archive: &std::fs::File) -> Result<Bound, String> {
    let said = |e: std::io::Error| e.to_string();
    let file = std::fs::File::open(path).map_err(said)?;
    let mut head = [0; HEADER];
    read_at(&file, 0, &mut head).map_err(said)?;
    let header = Header::decode(&head).map_err(|e| e.to_string())?;
    if header.file_len != file.metadata().map_err(said)?.len() {
        return Err("it is not whole".into());
    }
    let mut index = vec![0; header.index_len()];
    read_at(&file, header.payload_end, &mut index).map_err(said)?;
    let pack = Pack::decode(&header, &index).map_err(|e| e.to_string())?;
    let meta = archive.metadata().map_err(said)?;
    if (pack.source.len, pack.source.time) != (meta.len(), meta.last_write_time()) {
        return Err("the archive has changed since it was made".into());
    }
    let mut table = blake3::Hasher::new();
    let theirs = Archive::read(meta.len(), |at, out| {
        read_at(archive, at, out)?;
        table.update(&at.to_le_bytes());
        table.update(out);
        Ok(())
    })
    .map_err(said)?;
    if *table.finalize().as_bytes() != pack.source.table
        || pack
            .textures
            .iter()
            .any(|t| theirs.records.get(t.index as usize) != Some(&t.record))
    {
        return Err("the archive's table is not the one it was made from".into());
    }
    Ok(Bound {
        pack,
        file: Arc::new(directstorage::File::open(path)?),
        path: path.to_owned(),
        blocks: theirs.blocks,
    })
}

/// The run's queue; none where the card cannot be the one that unpacks (said once).
fn queue() -> Option<&'static Queue> {
    static QUEUE: OnceLock<Option<Queue>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let host = crate::host::host()?;
            Queue::new(&host.device)
                .inspect_err(|why| {
                    tracing::warn!(
                        "texture packs: not used, textures are read the title's way: {why}"
                    );
                })
                .ok()
        })
        .as_ref()
}

/// What runs once it is known whether the pack brought a read's levels.
type Then = Box<dyn FnOnce(bool) + Send>;

enum State {
    /// The card is at it; `mixed`: a read of something else goes into the same buffer.
    Going {
        waiting: Vec<Then>,
        mixed: bool,
    },
    Ended(bool),
}

/// Where in the title's texture the reads of a buffer lie: what tells one of them from another read.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
    binding: usize,
    /// The texture's place in the unpacked archive, and the buffer's in the texture.
    texture: u64,
    offset: u64,
}

/// A buffer whose levels a pack brings.
pub struct Claim {
    state: Mutex<State>,
    place: Place,
}

impl Claim {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Calls `then` once the levels are there (`true`: the read has nothing left to do), or once
    /// they will not come (`false`: the read is made the title's way).
    pub fn then(&self, then: Then) {
        let mut state = self.lock();
        match &mut *state {
            State::Going { waiting, .. } => waiting.push(then),
            State::Ended(ok) => {
                let ok = *ok;
                drop(state);
                then(ok);
            }
        }
    }

    fn end(&self, ok: bool, before: impl FnOnce()) {
        let mut state = self.lock();
        let State::Going { waiting, mixed } = &mut *state else {
            return;
        };
        let (waiting, ok) = (std::mem::take(waiting), ok && !*mixed);
        if ok {
            before();
        }
        *state = State::Ended(ok);
        drop(state);
        count(if ok { SERVED } else { FAILED }, 1);
        for then in waiting {
            then(ok);
        }
    }

    /// Whether the read of `size` bytes from `offset` of `binding`'s archive, into the buffer at
    /// `from`, is one of the claim's. Another one's bytes are not the pack's: while the card is at
    /// it, the whole buffer goes back to the title's way.
    fn takes(&self, binding: Option<&Arc<Binding>>, from: usize, offset: u64, size: u32) -> bool {
        let ours = binding.is_some_and(|b| {
            Arc::as_ptr(b) as usize == self.place.binding
                && b.bound()
                    .and_then(|b| block(&b.blocks, offset, size))
                    .is_some_and(|b| self.place.holds(b, from))
        });
        if !ours && let State::Going { mixed, .. } = &mut *self.lock() {
            *mixed = true;
        }
        ours
    }
}

impl Place {
    fn holds(&self, block: &Block, from: usize) -> bool {
        block.position.checked_sub(self.texture) == self.offset.checked_add(from as u64)
    }
}

impl Binding {
    fn bound(&self) -> Option<&Bound> {
        self.0.get()?.as_ref()
    }
}

/// The archive's block at `offset`, if a read of `size` bytes unpacked is that block, whole.
fn block(blocks: &[Block], offset: u64, size: u32) -> Option<&Block> {
    blocks
        .get(blocks.partition_point(|b| b.at < offset))
        .filter(|b| b.at == offset && b.size == size)
}

/// Whether a pack brings what a read of `size` bytes unpacked, from `offset` of an archive, puts
/// into a mip change's buffer: then the read is not made ([`Claim::then`]). The buffer's first read
/// decides for all of them.
pub fn route(
    binding: Option<&Arc<Binding>>,
    hold: &Hold,
    offset: u64,
    size: u32,
) -> Option<Arc<Claim>> {
    if used() == Use::Off {
        return None;
    }
    let mut start = None;
    // (A read of no bound archive decides nothing: the packs may still be looked at.)
    let claim = match (hold.claim().get(), binding) {
        (Some(claim), _) => claim.clone(),
        (None, None) => return None,
        (None, Some(binding)) => hold
            .claim()
            .get_or_init(|| match plan(binding, hold, offset, size) {
                Ok(plan) => {
                    let claim = Arc::new(Claim {
                        state: Mutex::new(State::Going {
                            waiting: Vec::new(),
                            mixed: false,
                        }),
                        place: plan.place,
                    });
                    start = Some((plan, claim.clone()));
                    Some(claim)
                }
                Err(why) => {
                    refused(why);
                    None
                }
            })
            .clone(),
    }?;
    if let Some((plan, ours)) = start {
        go(plan, hold.again(), ours);
        return Some(claim);
    }
    claim
        .takes(binding, hold.from(), offset, size)
        .then_some(claim)
}

/// A buffer's levels as the card will bring them.
struct Plan {
    place: Place,
    file: Arc<directstorage::File>,
    fresh: Arc<Hosted>,
    fills: Vec<Fill>,
    bytes: u64,
}

fn go(plan: Plan, hold: Hold, claim: Arc<Claim>) {
    let (Some(queue), Some(into)) = (queue(), plan.fresh.made()) else {
        return claim.end(false, || {});
    };
    let (fresh, bytes) = (plan.fresh.clone(), plan.bytes);
    let done = Box::new(move |ok| {
        claim.end(ok, || {
            count(BYTES, bytes);
            hold.filled(fresh);
        });
        report();
    });
    // SAFETY: a texture of this change alone, made in the common state, which nothing names before
    // `Hold::filled`; `plan` has checked each unit's size against its subresources' footprints.
    unsafe { queue.fill(&plan.file, into, &plan.fills, done) };
}

fn plan(binding: &Arc<Binding>, hold: &Hold, offset: u64, size: u32) -> Result<Plan, Why> {
    let bound = match binding.0.get() {
        Some(Some(bound)) => bound,
        Some(None) => return Err(Why::NoPack),
        None => return Err(Why::Early),
    };
    let block = block(&bound.blocks, offset, size).ok_or(Why::NoBlock)?;
    let texture = bound
        .pack
        .texture_at(block.position)
        .ok_or(Why::NoTexture)?;
    let target = hold.target().ok_or(Why::Target)?;
    let place = Place {
        binding: Arc::as_ptr(binding) as usize,
        texture: texture.record.position(),
        offset: target.offset,
    };
    if !place.holds(block, hold.from()) {
        return Err(Why::Elsewhere);
    }
    let record = &texture.record;
    if record.layout(0).as_ref() != Some(target.layout()) || record.slices() != target.slices {
        return Err(Why::OtherShape);
    }
    let units =
        covering(bound.pack.units_of(texture), target.new, target.slices).ok_or(Why::Uncovered)?;
    if units.iter().any(|u| u.stored.max(u.size) > STAGING) {
        return Err(Why::Large);
    }
    if used() == Use::Check {
        hold.compare(Compared {
            pack: bound.path.clone(),
            record: *record,
            units: units.into_iter().copied().collect(),
        });
        return Err(Why::Compared);
    }
    // (The first one waits for the queue to be made.)
    if queue().is_none() {
        return Err(Why::NoQueue);
    }
    let fresh = target.fresh().ok_or(Why::NoMemory)?;
    let device = &crate::host::host().ok_or(Why::NoQueue)?.device;
    let mut fills = Vec::with_capacity(units.len());
    for unit in &units {
        fills.push(fill(device, &target, &fresh, record, unit).ok_or(Why::OtherShape)?);
    }
    Ok(Plan {
        place,
        file: bound.file.clone(),
        bytes: units.iter().map(|u| u64::from(u.size)).sum(),
        fresh,
        fills,
    })
}

/// The units that bring exactly the levels `new` of each slice.
fn covering(units: &[Unit], new: (u32, u32), slices: u32) -> Option<Vec<&Unit>> {
    let mut out = Vec::new();
    for slice in 0..slices {
        let mut these: Vec<(Range<u32>, &Unit)> = units
            .iter()
            .filter(|u| u32::from(u.slice) == slice)
            .map(|u| (levels(u), u))
            .filter(|(l, _)| l.end > new.0 && l.start < new.1)
            .collect();
        these.sort_by_key(|(l, _)| l.start);
        let mut next = new.0;
        for (l, unit) in these {
            if l.start != next {
                return None;
            }
            next = l.end;
            out.push(unit);
        }
        if next != new.1 {
            return None;
        }
    }
    Some(out)
}

fn levels(unit: &Unit) -> Range<u32> {
    u32::from(unit.first)..u32::from(unit.first) + u32::from(unit.levels)
}

/// `unit` as a request into `fresh`, if the unit's levels lie as that texture's copies want them.
fn fill(
    device: &ID3D12Device,
    target: &Target,
    fresh: &Hosted,
    record: &Record,
    unit: &Unit,
) -> Option<Fill> {
    let (levels, slice) = (levels(unit), u32::from(unit.slice));
    let first = target.subresource(fresh, levels.start, slice)?;
    let count = u32::from(unit.levels);
    let in_a_row = levels
        .clone()
        .zip(first..)
        .all(|(level, sub)| target.subresource(fresh, level, slice) == Some(sub));
    (in_a_row && lies_as(device, fresh.desc(), first, record, levels) == Some(u64::from(unit.size)))
        .then_some(Fill {
            at: unit.at,
            stored: unit.stored,
            size: unit.size,
            first,
            count,
        })
}

/// The bytes of `levels` of `record`, if the host lays the subresources from `first` on of a texture
/// of `desc` out as the pack does.
fn lies_as(
    device: &ID3D12Device,
    desc: &D3D12_RESOURCE_DESC,
    first: u32,
    record: &Record,
    levels: Range<u32>,
) -> Option<u64> {
    let (places, size) = texpack::places(record, levels)?;
    let n = places.len();
    let mut parts = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n];
    let (mut rows, mut row_bytes, mut total) = (vec![0; n], vec![0; n], 0);
    // SAFETY: outputs for `n` subresources.
    unsafe {
        device.GetCopyableFootprints(
            desc,
            first,
            n as u32,
            0,
            Some(parts.as_mut_ptr()),
            Some(rows.as_mut_ptr()),
            Some(row_bytes.as_mut_ptr()),
            Some(&mut total),
        );
    }
    let same = places.iter().enumerate().all(|(i, p)| {
        let f = &parts[i];
        (
            f.Offset,
            f.Footprint.RowPitch,
            rows[i],
            row_bytes[i],
            f.Footprint.Depth,
        ) == (
            p.offset,
            p.row_pitch,
            p.rows,
            u64::from(p.row_bytes),
            p.depth,
        )
    });
    (same && total == size).then_some(size)
}

/// With `TEMPO_TEXTURE_PACKS=check`: what a pack has for a buffer the title's way brings.
pub(crate) struct Compared {
    pack: PathBuf,
    record: Record,
    units: Vec<Unit>,
}

impl Compared {
    /// Compares the pack's levels with the detiled `pieces` (level, slice, footprint) in the upload
    /// memory at `base`.
    ///
    /// # Safety
    /// `base` holds every footprint.
    pub(crate) unsafe fn with(
        &self,
        pieces: impl Iterator<Item = (u32, u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
        base: *const u8,
    ) {
        // SAFETY: the caller's.
        match unsafe { self.differs(pieces, base) } {
            Ok(None) => count(SAME, 1),
            Ok(Some((level, slice))) => {
                if DIFFERENT.fetch_add(1, Relaxed) < 16 {
                    tracing::error!(
                        pack = %self.pack.display(),
                        position = self.record.position(),
                        level,
                        slice,
                        "texture packs: a pack's level differs from the archive's"
                    );
                }
            }
            Err(why) => {
                DIFFERENT.fetch_add(1, Relaxed);
                tracing::error!(pack = %self.pack.display(), "texture packs: {why}");
            }
        }
        report();
    }

    unsafe fn differs(
        &self,
        pieces: impl Iterator<Item = (u32, u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
        base: *const u8,
    ) -> Result<Option<(u32, u32)>, String> {
        let codec = directstorage::Codec::new()?;
        let file = std::fs::File::open(&self.pack).map_err(|e| e.to_string())?;
        let mut unpacked: HashMap<(u16, u8), Vec<u8>> = HashMap::new();
        for (level, slice, f) in pieces {
            let unit = self
                .units
                .iter()
                .find(|u| u32::from(u.slice) == slice && levels(u).contains(&level))
                .ok_or_else(|| format!("no unit with level {level} of slice {slice}"))?;
            let bytes = match unpacked.entry((unit.slice, unit.first)) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let mut stream = vec![0; unit.stored as usize];
                    read_at(&file, unit.at, &mut stream).map_err(|e| e.to_string())?;
                    let mut bytes = vec![0; unit.size as usize];
                    codec.unpack(&stream, &mut bytes)?;
                    e.insert(bytes)
                }
            };
            let (places, _) = texpack::places(&self.record, levels(unit)).ok_or("no places")?;
            let p = places[(level - u32::from(unit.first)) as usize];
            for row in 0..p.rows as usize * p.depth as usize {
                let at = p.offset as usize + row * p.row_pitch as usize;
                // SAFETY: the caller's: the footprint's rows are in the upload memory.
                let theirs = unsafe {
                    std::slice::from_raw_parts(
                        base.add(f.Offset as usize + row * f.Footprint.RowPitch as usize),
                        p.row_bytes as usize,
                    )
                };
                if bytes.get(at..at + p.row_bytes as usize) != Some(theirs) {
                    return Ok(Some((level, slice)));
                }
            }
        }
        Ok(None)
    }
}

/// Why a buffer is read the title's way.
#[derive(Clone, Copy, Debug)]
enum Why {
    /// Its pack was refused.
    NoPack,
    /// Its pack is still being looked at.
    Early,
    /// The read is not a block of the archive.
    NoBlock,
    /// The pack has no texture there.
    NoTexture,
    /// The buffer is not one a pack may fill ([`Hold::target`]).
    Target,
    /// The block is not where the buffer has it.
    Elsewhere,
    /// The title describes the texture otherwise, or the host lays it out otherwise.
    OtherShape,
    /// The pack's units do not tile the levels.
    Uncovered,
    /// A unit is larger than the staging buffer.
    Large,
    NoQueue,
    NoMemory,
    /// It is only compared.
    Compared,
}
const WHYS: usize = Why::Compared as usize + 1;
static REFUSED: [AtomicU64; WHYS] = [const { AtomicU64::new(0) }; WHYS];

fn refused(why: Why) {
    REFUSED[why as usize].fetch_add(1, Relaxed);
    report();
}

/// Since the run began: buffers the card filled and their bytes, those it was given and did not,
/// and with the check those the same and not.
const SERVED: usize = 0;
const BYTES: usize = 1;
const FAILED: usize = 2;
const SAME: usize = 3;
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static DIFFERENT: AtomicU64 = AtomicU64::new(0);

fn count(what: usize, n: u64) {
    COUNTS[what].fetch_add(n, Relaxed);
}

/// A line every 10 s in which textures were read.
fn report() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else {
        return;
    };
    if last.is_some_and(|at| at.elapsed().as_secs() < 10) {
        return;
    }
    *last = Some(std::time::Instant::now());
    drop(last);
    let n = |i: usize| COUNTS[i].load(Relaxed);
    const ALL: [Why; WHYS] = [
        Why::NoPack,
        Why::Early,
        Why::NoBlock,
        Why::NoTexture,
        Why::Target,
        Why::Elsewhere,
        Why::OtherShape,
        Why::Uncovered,
        Why::Large,
        Why::NoQueue,
        Why::NoMemory,
        Why::Compared,
    ];
    let by_title: Vec<String> = ALL
        .iter()
        .filter_map(|&why| {
            let n = REFUSED[why as usize].load(Relaxed);
            (n != 0).then(|| format!("{why:?} {n}"))
        })
        .collect();
    tracing::info!(
        "texture packs: {} reads by the card ({} MB), {} it did not finish; the title's way: {}; compared: {} the same, {} not",
        n(SERVED),
        n(BYTES) >> 20,
        n(FAILED),
        if by_title.is_empty() {
            "none".into()
        } else {
            by_title.join(", ")
        },
        n(SAME),
        DIFFERENT.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(slice: u16, first: u8, levels: u8) -> Unit {
        Unit {
            at: 0,
            stored: 1,
            size: 1,
            crc: 0,
            slice,
            entry: 0,
            first,
            levels,
        }
    }

    #[test]
    fn units_cover_the_levels_asked_for_and_no_others() {
        let units = [
            unit(0, 0, 1),
            unit(0, 1, 1),
            unit(0, 2, 5),
            unit(1, 0, 1),
            unit(1, 1, 1),
            unit(1, 2, 5),
        ];
        assert_eq!(covering(&units, (0, 7), 2).unwrap().len(), 6);
        assert_eq!(covering(&units, (1, 7), 1).unwrap().len(), 2);
        assert_eq!(covering(&units, (0, 2), 2).unwrap().len(), 4);
        // Half of a unit, and a slice the pack does not have.
        assert!(covering(&units, (3, 7), 1).is_none());
        assert!(covering(&units, (0, 4), 1).is_none());
        assert!(covering(&units, (0, 7), 3).is_none());
    }

    #[test]
    fn a_pack_is_named_by_the_end_of_its_archives_path() {
        assert_eq!(names(Path::new(r"G:\Data\Some.ttpf")), ["data", "some"]);
        assert!(
            names(Path::new(r"G:\x\data\some.ttpf")).ends_with(&names(Path::new("Data/Some.txp")))
        );
    }

    #[test]
    fn a_claims_reads_are_the_blocks_of_its_texture_where_the_buffer_has_them() {
        let place = Place {
            binding: 1,
            texture: 0x10000,
            offset: 0x2000,
        };
        let at = |position| Block {
            at: 0,
            packed: 1,
            position,
            size: 0x1000,
            options: 0,
        };
        assert!(place.holds(&at(0x12000), 0));
        assert!(place.holds(&at(0x13000), 0x1000));
        assert!(!place.holds(&at(0x13000), 0));
        assert!(!place.holds(&at(0x1000), 0));
    }
}

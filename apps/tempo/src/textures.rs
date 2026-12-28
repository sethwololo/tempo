//! `tempo textures`: the title's texture archives, read from the user's own copy and packed once so
//! that the card itself can unpack them into its textures (`tempo_formats::texpack`,
//! `tempo_gpu::texture_packs`).
//!
//! A pack holds the same levels as its archive, already unpacked from the console's forms and laid
//! out as Direct3D 12 copies them, each unit compressed with GDeflate. It goes to the user's cache
//! folder; the title's folder is only read. The idea and the pack's format are larp-more-better
//! 0.9.1's (`tools/larp-baker/src/ttpf_bake.rs` at `8e9044a`, GPL-3.0-or-later); the packing is
//! written for this tree, with DirectStorage's own codec.
//!
//! Its progress is a line a second, `textures       <MB> of <MB> read`, which the launcher reads.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::windows::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use tempo_formats::bcpack::{self, Tables};
use tempo_formats::texpack::{self, HEADER, Header, Pack, SEALED, Source, Texture, Unit};
use tempo_formats::ttpf::{Archive, Block, Encoding, Placed, Span};
use tempo_gpu::directstorage::{Codec, Effort};
use tempo_gpu::texture_packs::{ARCHIVE, PACK};

/// Unpacked bytes of textures held at once, by every thread together.
const MOST_HELD: u64 = 1 << 30;

pub struct Asked {
    /// The title's program or its folder.
    pub from: PathBuf,
    /// Where the packs go; the cache's own folder where none is said.
    pub to: Option<PathBuf>,
    /// Only the archives whose path has this text in it.
    pub only: Option<String>,
    pub effort: Effort,
    /// Compares the packs there are with their archives, and makes none.
    pub check: bool,
}

pub fn run(asked: Asked) -> Result<()> {
    let from = if asked.from.is_file() {
        asked.from.parent().context("a program with no folder")?
    } else {
        &asked.from
    };
    let to = match asked.to {
        Some(to) => to,
        None => tempo_core::Config::load()?.cache_subdir("textures")?,
    };
    let archives = archives(from, asked.only.as_deref())?;
    ensure!(
        !archives.is_empty(),
        "no texture archive in {}",
        from.display()
    );
    if !asked.check {
        room(&archives, &to)?;
    }
    let _awake = Awake::new();
    let progress = Progress::new(archives.iter().map(|a| a.bytes).sum());
    let began = Instant::now();
    let (mut packed, mut kept, mut failed) = (0u64, 0usize, 0usize);
    for archive in &archives {
        let out = to.join(&archive.rel).with_extension(PACK);
        let r = if asked.check {
            check(&archive.path, &out, &progress).map(Made::Checked)
        } else {
            pack(&archive.path, &out, asked.effort, &progress)
        };
        match r {
            Ok(Made::Kept(bytes)) => {
                kept += 1;
                packed += bytes;
                progress.add(archive.bytes);
            }
            Ok(Made::Packed { bytes, linear }) => {
                packed += bytes;
                println!(
                    "textures       {}: {} MB, {} MB unpacked, {} MB packed",
                    archive.rel.display(),
                    archive.bytes >> 20,
                    linear >> 20,
                    bytes >> 20
                );
            }
            Ok(Made::Checked(units)) => {
                println!(
                    "textures       {}: {units} units as their archive has them",
                    archive.rel.display()
                );
            }
            // One archive that cannot be packed stays on the title's own way; the others go on.
            Err(e) => {
                failed += 1;
                println!("textures       {} failed: {e:#}", archive.rel.display());
            }
        }
    }
    println!(
        "textures       done: {} archives, {kept} of them already there, {failed} failed, {} MB, in {:.0} s",
        archives.len(),
        packed >> 20,
        began.elapsed().as_secs_f64()
    );
    if failed != 0 {
        bail!("{failed} archives failed");
    }
    Ok(())
}

struct Found {
    path: PathBuf,
    /// Its path from the title's folder.
    rel: PathBuf,
    bytes: u64,
}

fn archives(dir: &Path, only: Option<&str>) -> Result<Vec<Found>> {
    let only = only.map(str::to_lowercase);
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let entry = entry.with_context(|| format!("listing {}", dir.display()))?;
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ARCHIVE))
        {
            continue;
        }
        let rel = path.strip_prefix(dir)?.to_owned();
        let named = rel.to_string_lossy().to_lowercase();
        if only.as_ref().is_none_or(|text| named.contains(text)) {
            out.push(Found {
                bytes: entry.metadata()?.len(),
                path: path.to_owned(),
                rel,
            });
        }
    }
    Ok(out)
}

/// That the packs still to be made fit in `to`'s drive. A pack is measured to be 2 to 7 % larger than
/// its archive, and takes the place of an older one only once it is whole.
fn room(archives: &[Found], to: &Path) -> Result<()> {
    let (mut need, mut old, mut largest) = (0, 0, 0);
    for archive in archives {
        let out = to.join(&archive.rel).with_extension(PACK);
        let time = std::fs::metadata(&archive.path)?.last_write_time();
        let made =
            header_of(&out).is_some_and(|h| h.source.len == archive.bytes && h.source.time == time);
        if !made {
            let pack = archive.bytes + archive.bytes / 12;
            need += pack;
            largest = pack.max(largest);
            old += std::fs::metadata(&out).map_or(0, |m| m.len());
        }
    }
    let need = need.saturating_sub(old).max(largest);
    std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    let free = free(to).with_context(|| format!("the free space of {}", to.display()))?;
    let gb = |bytes: u64| bytes as f64 / 1e9;
    ensure!(
        free >= need,
        "the packs need {:.1} GB in {}, whose drive has {:.1} GB free",
        gb(need),
        to.display(),
        gb(free)
    );
    Ok(())
}

/// Bytes free for this user on the drive of `dir`, which is there.
fn free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let none = std::ptr::null_mut();
    // SAFETY: a NUL-terminated path that outlives the call, and a place for the one answer asked.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, none, none) };
    (ok != 0).then_some(free)
}

/// The computer does not sleep while this lives.
struct Awake;

impl Awake {
    fn new() -> Awake {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetThreadExecutionState(flags: u32) -> u32;
        }
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        const ES_SYSTEM_REQUIRED: u32 = 1;
        // SAFETY: a plain call; the state is this thread's, which the whole command runs on.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Awake
    }
}

struct Progress {
    of: u64,
    read: AtomicU64,
    said: Mutex<Option<Instant>>,
}

impl Progress {
    fn new(of: u64) -> Progress {
        Progress {
            of,
            read: AtomicU64::new(0),
            said: Mutex::new(None),
        }
    }

    fn add(&self, bytes: u64) {
        let read = self.read.fetch_add(bytes, Relaxed) + bytes;
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        if said.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) || read == self.of {
            println!("textures       {} of {} read", read >> 20, self.of >> 20);
            *said = Some(Instant::now());
        }
    }
}

enum Made {
    /// The pack there was, of this very archive.
    Kept(u64),
    Packed {
        bytes: u64,
        linear: u64,
    },
    Checked(usize),
}

/// An archive's table and records, and what a pack of it says it was made from.
fn open(path: &Path) -> Result<(File, Archive, Source)> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let meta = file.metadata()?;
    let mut table = blake3::Hasher::new();
    let archive = Archive::read(meta.len(), |at, out| {
        read_at(&file, at, out)?;
        table.update(&at.to_le_bytes());
        table.update(out);
        Ok(())
    })
    .with_context(|| format!("reading {}", path.display()))?;
    let source = Source {
        len: meta.len(),
        time: meta.last_write_time(),
        table: *table.finalize().as_bytes(),
    };
    Ok((file, archive, source))
}

fn read_at(file: &File, mut at: u64, mut out: &mut [u8]) -> std::io::Result<()> {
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

/// The header of the pack at `path`, if it is one, whole.
fn header_of(path: &Path) -> Option<Header> {
    let file = File::open(path).ok()?;
    let mut head = [0; HEADER];
    read_at(&file, 0, &mut head).ok()?;
    let header = Header::decode(&head).ok()?;
    (header.file_len == file.metadata().ok()?.len() && header.seal != [0; 32]).then_some(header)
}

/// What a thread unpacks textures with.
struct Tools {
    codec: Codec,
    tables: Tables,
    inflate: tempo_deflate::Decompressor,
    packed: Vec<u8>,
    texture: Vec<u8>,
    between: Vec<u8>,
}

impl Tools {
    fn new() -> Result<Tools> {
        Ok(Tools {
            codec: Codec::new().map_err(anyhow::Error::msg)?,
            tables: Tables::builtin().map_err(|e| anyhow!("{e}"))?,
            inflate: tempo_deflate::Decompressor::new().context("no memory for a decompressor")?,
            packed: Vec::new(),
            texture: Vec::new(),
            between: Vec::new(),
        })
    }

    /// The texture's bytes as the title has them in memory, into `texture`.
    fn unpack(&mut self, file: &File, archive: &Archive, span: &Span) -> Result<()> {
        let blocks = archive.blocks_in(span.start, span.end);
        let from = blocks.iter().map(|b| b.at).min().context("no blocks")?;
        let to = blocks
            .iter()
            .map(|b| b.at + u64::from(b.packed))
            .max()
            .context("no blocks")?;
        self.packed.resize(usize::try_from(to - from)?, 0);
        read_at(file, from, &mut self.packed)?;
        self.texture.clear();
        self.texture
            .resize(usize::try_from(span.end - span.start)?, 0);
        for b in blocks {
            let source = (b.at - from) as usize..(b.at - from) as usize + b.packed as usize;
            let into = (b.position - span.start) as usize;
            self.block(b, source, into..into + b.size as usize)
                .with_context(|| format!("the block at {:#x} ({:?})", b.position, b.encoding()))?;
        }
        Ok(())
    }

    /// A block as the title's storage requests unpack it: what a stream does not reach is zero.
    fn block(
        &mut self,
        block: &Block,
        source: std::ops::Range<usize>,
        into: std::ops::Range<usize>,
    ) -> Result<()> {
        let (source, out) = (&self.packed[source], &mut self.texture[into]);
        match block.encoding() {
            Encoding::Raw => {
                let n = source.len().min(out.len());
                out[..n].copy_from_slice(&source[..n]);
            }
            Encoding::Zlib => {
                self.inflate
                    .zlib(source, out)
                    .map_err(|e| anyhow!("zlib ({})", e.0))?;
            }
            Encoding::Bcpack(bc) => {
                bcpack::decode(bc, source, out, &self.tables).map_err(|e| anyhow!("{e}"))?;
            }
            Encoding::ZlibBcpack(bc) => {
                // How long the stream between is is not said: a BCPack stream is no longer than
                // what it packs, but for its own headers.
                self.between.resize(out.len() + (64 << 10), 0);
                let n = self
                    .inflate
                    .zlib(source, &mut self.between)
                    .map_err(|e| anyhow!("zlib ({})", e.0))?;
                bcpack::decode(bc, &self.between[..n], out, &self.tables)
                    .map_err(|e| anyhow!("{e}"))?;
            }
        }
        Ok(())
    }
}

/// A unit and its packed bytes; where it lies is known once it is written.
type Packed = Vec<(Unit, Vec<u8>)>;

fn pack_texture(
    tools: &mut Tools,
    file: &File,
    archive: &Archive,
    (span, placed): &(Span, Placed),
    effort: Effort,
) -> Result<Packed> {
    let record = &archive.records[span.index as usize];
    tools.unpack(file, archive, span)?;
    let mut linear = Vec::new();
    placed
        .parts
        .iter()
        .map(|part| {
            texpack::untile(record, placed, part, &tools.texture, &mut linear)
                .map_err(|e| anyhow!("entry {} slice {}: {e:?}", part.entry, part.slice))?;
            let stream = tools
                .codec
                .pack(&linear, effort)
                .map_err(anyhow::Error::msg)?;
            let unit = Unit {
                at: 0,
                stored: u32::try_from(stream.len())?,
                size: u32::try_from(linear.len())?,
                crc: texpack::crc32(&linear),
                slice: u16::try_from(part.slice)?,
                entry: u8::try_from(part.entry)?,
                first: u8::try_from(part.levels.start)?,
                levels: u8::try_from(part.levels.len())?,
            };
            Ok((unit, stream))
        })
        .collect()
}

/// Which textures are being worked on: the next to write, and the bytes held.
#[derive(Default)]
struct Held {
    written: usize,
    bytes: u64,
}

fn pack(path: &Path, out: &Path, effort: Effort, progress: &Progress) -> Result<Made> {
    let (file, archive, source) = open(path)?;
    if let Some(header) = header_of(out).filter(|h| h.source == source) {
        return Ok(Made::Kept(header.file_len));
    }
    let planned = archive
        .spans()
        .into_iter()
        .map(|span| {
            let placed = archive
                .check(&span)
                .map_err(|fault| anyhow!("texture {}: {fault}", span.index))?;
            Ok((span, placed))
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = out.with_extension(format!("{PACK}.part"));
    let made = write(&part, &file, &archive, source, &planned, effort, progress).and_then(|made| {
        std::fs::rename(&part, out).with_context(|| format!("renaming {}", part.display()))?;
        Ok(made)
    });
    if made.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    made
}

/// The textures packed by every thread but two, and written in the archive's order.
fn write(
    part: &Path,
    file: &File,
    archive: &Archive,
    source: Source,
    planned: &[(Span, Placed)],
    effort: Effort,
    progress: &Progress,
) -> Result<Made> {
    let mut to = BufWriter::with_capacity(8 << 20, File::create(part)?);
    to.write_all(&[0; HEADER])?;
    let mut digest = blake3::Hasher::new();
    let mut pack = Pack {
        // The format's field for how hard the packer tried, 1 to 12.
        level: match effort {
            Effort::Fastest => 1,
            Effort::Default => 9,
            Effort::BestRatio => 12,
        },
        source,
        ..Default::default()
    };
    let mut at = HEADER as u64;
    let mut linear = 0;
    let bytes_of = |i: usize| planned[i].0.end - planned[i].0.start;
    // What each texture takes of the file, for the progress.
    let share = source.len as f64 / archive.size.max(1) as f64;
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .saturating_sub(2)
        .max(1);
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let (held, room) = (Mutex::new(Held::default()), Condvar::new());
    std::thread::scope(|scope| -> Result<()> {
        let (send, receive) = mpsc::channel::<(usize, Result<Packed>)>();
        for _ in 0..threads {
            let send = send.clone();
            let (next, stop, held, room) = (&next, &stop, &held, &room);
            scope.spawn(move || {
                below_normal();
                let mut tools = Tools::new();
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= planned.len() || stop.load(Relaxed) {
                        return;
                    }
                    // The next one to write always goes, however large it is.
                    let mut h = held.lock().unwrap_or_else(|e| e.into_inner());
                    while i != h.written && h.bytes + bytes_of(i) > MOST_HELD && !stop.load(Relaxed)
                    {
                        h = room.wait(h).unwrap_or_else(|e| e.into_inner());
                    }
                    h.bytes += bytes_of(i);
                    drop(h);
                    let packed = match &mut tools {
                        Ok(tools) => pack_texture(tools, file, archive, &planned[i], effort)
                            .with_context(|| format!("texture {}", planned[i].0.index)),
                        Err(e) => Err(anyhow!("{e:#}")),
                    };
                    if send.send((i, packed)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(send);
        let mut write = || -> Result<()> {
            let mut early = BTreeMap::new();
            let mut want = 0;
            for (i, packed) in &receive {
                early.insert(i, packed?);
                while let Some(packed) = early.remove(&want) {
                    let span = &planned[want].0;
                    pack.textures.push(Texture {
                        record: archive.records[span.index as usize],
                        index: span.index,
                        first: u32::try_from(pack.units.len())?,
                        units: u32::try_from(packed.len())?,
                    });
                    for (mut unit, stream) in packed {
                        unit.at = at;
                        at += stream.len() as u64;
                        linear += u64::from(unit.size);
                        digest.update(&stream);
                        to.write_all(&stream)?;
                        pack.units.push(unit);
                    }
                    progress.add((bytes_of(want) as f64 * share) as u64);
                    let mut h = held.lock().unwrap_or_else(|e| e.into_inner());
                    h.bytes -= bytes_of(want);
                    want += 1;
                    h.written = want;
                    drop(h);
                    room.notify_all();
                }
            }
            ensure!(
                want == planned.len(),
                "{want} of {} textures",
                planned.len()
            );
            Ok(())
        };
        let written = write();
        stop.store(true, Relaxed);
        drop(held.lock());
        room.notify_all();
        written
    })?;
    let index = pack.index();
    to.write_all(&index)?;
    digest.update(&index);
    let mut header = pack.header(at, [0; 32]).encode();
    digest.update(&header[..SEALED]);
    header[SEALED..].copy_from_slice(digest.finalize().as_bytes());
    let to = to.into_inner().map_err(|e| anyhow!("writing: {e}"))?;
    let mut from = 0;
    while from < header.len() {
        from += to.seek_write(&header[from..], from as u64)?;
    }
    to.sync_all()?;
    Ok(Made::Packed {
        bytes: at + index.len() as u64,
        linear,
    })
}

fn below_normal() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: a plain call on this thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

/// Unpacks every unit of the pack at `out` and compares it with what the archive gives now.
fn check(path: &Path, out: &Path, progress: &Progress) -> Result<usize> {
    let (file, archive, source) = open(path)?;
    let header = header_of(out).with_context(|| format!("no whole pack at {}", out.display()))?;
    ensure!(header.source == source, "the pack is of another archive");
    let packs = File::open(out)?;
    let mut index = vec![0; header.index_len()];
    read_at(&packs, header.payload_end, &mut index)?;
    let pack = Pack::decode(&header, &index).map_err(|e| anyhow!("{e}"))?;
    let spans = archive.spans();
    ensure!(spans.len() == pack.textures.len(), "textures missing");
    let share = source.len as f64 / archive.size.max(1) as f64;
    let (next, wrong) = (AtomicUsize::new(0), Mutex::new(None));
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                let one = |tools: &mut Tools, i: usize| -> Result<()> {
                    let (span, texture) = (&spans[i], &pack.textures[i]);
                    let placed = archive.check(span).map_err(|f| anyhow!("{f}"))?;
                    let units = pack.units_of(texture);
                    ensure!(
                        span.index == texture.index && units.len() == placed.parts.len(),
                        "other units than the archive's"
                    );
                    tools.unpack(&file, &archive, span)?;
                    let (mut linear, mut stream, mut back) = (Vec::new(), Vec::new(), Vec::new());
                    for (unit, part) in units.iter().zip(&placed.parts) {
                        texpack::untile(
                            &texture.record,
                            &placed,
                            part,
                            &tools.texture,
                            &mut linear,
                        )
                        .map_err(|e| anyhow!("{e:?}"))?;
                        stream.resize(unit.stored as usize, 0);
                        read_at(&packs, unit.at, &mut stream)?;
                        back.resize(unit.size as usize, 0);
                        tools
                            .codec
                            .unpack(&stream, &mut back)
                            .map_err(anyhow::Error::msg)?;
                        ensure!(back == linear, "the unit at {:#x} differs", unit.at);
                    }
                    Ok(())
                };
                let mut tools = match Tools::new() {
                    Ok(tools) => tools,
                    Err(e) => {
                        *wrong.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                        return;
                    }
                };
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= spans.len() {
                        return;
                    }
                    let r = one(&mut tools, i);
                    progress.add(((spans[i].end - spans[i].start) as f64 * share) as u64);
                    if let Err(e) = r {
                        let mut wrong = wrong.lock().unwrap_or_else(|e| e.into_inner());
                        wrong.get_or_insert(e.context(format!("texture {}", spans[i].index)));
                        next.store(spans.len(), Relaxed);
                    }
                }
            });
        }
    });
    match wrong.into_inner().unwrap_or_else(|e| e.into_inner()) {
        Some(e) => Err(e),
        None => Ok(pack.units.len()),
    }
}

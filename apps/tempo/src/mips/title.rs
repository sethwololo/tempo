//! The title's memory and functions, as the hooks here reach them.

use std::sync::OnceLock;

use tempo_game::hooks::CallSite;

use super::layer;

/// The table of the build and where the image is.
pub(super) struct At {
    pub(super) m: &'static tempo_game::mips::Mips,
    pub(super) base: usize,
}

pub(super) static AT: OnceLock<At> = OnceLock::new();

pub(super) fn at() -> &'static At {
    AT.get().expect("set before the hooks are placed")
}

/// The bits of an entry's first word that hold its texinfo.
const TEXINFO: u64 = 0x1FFF_FFFF_FFFF_FFF8;

/// A value of `T` at `at` (title memory, any alignment).
///
/// # Safety
/// `at` is readable for `T`.
pub(super) unsafe fn get<T: Copy>(at: usize) -> T {
    // SAFETY: by the caller.
    unsafe { (at as *const T).read_unaligned() }
}

/// # Safety
/// `at` is writable for `T`.
pub(super) unsafe fn put<T>(at: usize, value: T) {
    // SAFETY: by the caller.
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// Calls the title's function at `f`. A full register an argument.
///
/// # Safety
/// `f` is a function of the title's of one argument, right for it.
pub(super) unsafe fn call1(f: usize, a: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(f) };
    f(a)
}

/// # Safety
/// As [`call1`], of two.
pub(super) unsafe fn call2(f: usize, a: u64, b: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(f) };
    f(a, b)
}

/// # Safety
/// As [`call1`], of three.
pub(super) unsafe fn call3(f: usize, a: u64, b: u64, c: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(f) };
    f(a, b, c)
}

impl At {
    /// The address of what is at `rva` of the image.
    pub(super) fn of(&self, rva: usize) -> usize {
        self.base + rva
    }

    /// The function the title calls at `site`.
    pub(super) fn called(&self, site: &CallSite) -> usize {
        self.of(site.callee().expect("a direct call"))
    }

    /// Has the title read `bytes` of `file` to `to`.
    pub(super) fn read_file(&self, file: u64, offset: u64, to: *mut u8, bytes: u64) -> u64 {
        // SAFETY: the function the title calls to read levels: a file, an offset in it, a destination,
        // an offset in that, a count of bytes.
        let f: extern "system" fn(u64, u64, *mut u8, u64, u64) -> u64 =
            unsafe { std::mem::transmute(self.called(&self.m.reads[0])) };
        f(file, offset, to, 0, bytes)
    }

    /// The console's description of a resource for the title's description of a texture at `desc`.
    pub(super) fn d3d_desc(&self, desc: usize, bind: u16) -> [u32; 14] {
        #[repr(C, align(16))]
        struct Out([u32; 14]);
        let mut out = Out([0; 14]);
        // SAFETY: the title's function: where to write the description, the texture's, what it is bound
        // as, and that it may be tiled.
        let f: extern "system" fn(*mut Out, usize, u64, u64) =
            unsafe { std::mem::transmute(self.of(self.m.d3d_desc)) };
        f(&mut out, desc, bind.into(), 1);
        out.0
    }

    pub(super) fn class(&self, texinfo: usize) -> Class {
        // SAFETY: the title's texinfo, which has its class's index in its low bits.
        let key = unsafe { get::<u32>(texinfo) };
        Class(self.of(self.m.classes) + 56 * (key as usize & 0xFFF))
    }

    /// The texture in the slot of `texinfo`, or 0.
    pub(super) fn slot_texture(&self, texinfo: usize) -> u64 {
        // SAFETY: the title's texinfo and its pointer to the slots.
        unsafe {
            let slots = get::<usize>(self.of(self.m.slots));
            get(slots + 16 * usize::from(get::<u16>(texinfo + 6)))
        }
    }

    /// Whether `texinfo` is the one streamed texture the title reads itself.
    pub(super) fn is_read(&self, texinfo: usize) -> bool {
        // SAFETY: the title's function, of a texinfo.
        unsafe { call1(self.of(self.m.name_hash), texinfo as u64) == self.m.read_hash }
    }

    /// What names the texinfo's content but its first level: the hash of its file's path and its index
    /// in the file's texinfos, as the title's own name for it is made. None with no file, or for a
    /// texinfo that is not the file's.
    pub(super) fn content(&self, texinfo: usize) -> Option<layer::Content> {
        // SAFETY: the title's texinfo and its array of file records.
        unsafe {
            let index = usize::from(get::<u8>(texinfo + 4));
            let file = get::<usize>(self.of(self.m.files) + 8 * index);
            if file == 0 {
                return None;
            }
            let index = texinfo.checked_sub(get::<usize>(file))? & 0x7_FFFF_FFF8;
            Some(layer::Content {
                path: get::<u32>(file + 36),
                index: (index / 8) as u32,
            })
        }
    }
}

/// A class of streamed textures: an entry of the title's table, 56 bytes.
#[derive(Clone, Copy)]
pub(super) struct Class(usize);

impl Class {
    /// The first eight bytes: what names the class.
    pub(super) fn keys(self) -> u64 {
        // SAFETY: inside the title's entry.
        unsafe { get(self.0) }
    }
    fn counts(self) -> u32 {
        (self.keys() >> 32) as u32
    }
    /// The most levels a range of their own holds; with more the range has room for all.
    pub(super) fn few(self) -> u32 {
        (self.counts() >> 24) & 7
    }
    /// The level where a count of `levels`, the coarsest, starts.
    pub(super) fn first(self, levels: u32) -> u32 {
        let all = (self.counts() & 7) + u32::from(self.keys() as u32 >= 0x1000_0000);
        all.wrapping_sub(levels)
    }
    /// The bytes before the first level in a range with room for all.
    pub(super) fn base(self) -> u16 {
        // SAFETY: inside the title's entry.
        unsafe { get(self.0 + 48) }
    }
    /// The title's description of a texture with all the levels.
    pub(super) fn desc(self) -> usize {
        self.0 + 8
    }
    /// Whether the title shows a cube whose finest level is `first` from a description of its own,
    /// shifted to that level: not one that has the coarsest only, one of an array of cubes, or one with
    /// the flags read here.
    pub(super) fn shows_shifted_cube(self, first: u32) -> bool {
        let d = self.desc();
        // SAFETY: the description: its array size, its kind (2 a cube), its levels and its flags.
        unsafe {
            get::<u8>(d + 6) == 2
                && get::<u16>(d + 4) < 7
                && first != u32::from(get::<u8>(d + 0xA)).wrapping_sub(1)
                && get::<u8>(d + 0xC) & 0x10 == 0
                && get::<u8>(d + 0xD) & 0x80 == 0
        }
    }
}

/// A list of changes of textures' levels: a run of entries in a ring.
#[derive(Clone, Copy)]
pub(super) struct Job(pub(super) usize);

impl Job {
    pub(super) fn entries(self) -> impl Iterator<Item = Entry> {
        // SAFETY: the title's job and its ring.
        let (entries, room, first, end) = unsafe {
            let ring = get::<usize>(self.0 + 0x60);
            (
                get::<usize>(ring),
                get::<u32>(ring + 0x10),
                get::<u32>(self.0 + 0x68),
                get::<u32>(self.0 + 0x6C),
            )
        };
        let next = move |i: u32| if i + 1 == room { 0 } else { i + 1 };
        std::iter::successors((first != end).then_some(first), move |&i| {
            Some(next(i)).filter(|&i| i != end)
        })
        .map(move |i| Entry(entries + 16 * i as usize))
    }
    /// The frame it waits for.
    pub(super) fn due(self) -> u32 {
        // SAFETY: the title's job.
        unsafe { get(self.0 + 0x88) }
    }
    pub(super) fn set_due(self, frame: u32) {
        // SAFETY: as above.
        unsafe { put(self.0 + 0x88, frame) }
    }
}

/// A job's entry, 16 bytes: a texinfo with the levels it holds and those it is to hold, then the
/// memory of the change.
#[derive(Clone, Copy)]
pub(super) struct Entry(pub(super) usize);

impl Entry {
    fn levels(self) -> u64 {
        // SAFETY: the title's entry.
        unsafe { get(self.0) }
    }
    pub(super) fn texinfo(self) -> usize {
        (self.levels() & TEXINFO) as usize
    }
    /// The levels the texture has before the change.
    pub(super) fn held(self) -> u32 {
        (self.levels() & 7) as u32
    }
    /// The levels it has after it.
    pub(super) fn wanted(self) -> u32 {
        (self.levels() >> 61) as u32
    }
    pub(super) fn memory(self) -> u64 {
        // SAFETY: as above.
        unsafe { get(self.0 + 8) }
    }
    pub(super) fn set_memory(self, memory: u64) {
        // SAFETY: as above.
        unsafe { put(self.0 + 8, memory) }
    }
}

/// A texture's memory field.
pub(super) fn memory(texture: u64) -> u64 {
    // SAFETY: the title's texture.
    unsafe { get(texture as usize + 0x18) }
}

pub(super) fn set_memory(texture: u64, value: u64) {
    // SAFETY: the title's texture.
    unsafe { put(texture as usize + 0x18, value) }
}

//! The title's code and memory, as the hooks that keep its functions running reach them.
//!
//! What the layer changes in the title for one purpose goes in whole or not at all ([`Changes`]): with
//! half of it an address of the layer's would reach code that reads it as memory, or the other way
//! round.

use std::sync::atomic::{AtomicUsize, Ordering};

use tempo_game::hooks::{CallSite, Function, Load};

/// A value of `T` at `at` (title memory, any alignment).
///
/// # Safety
/// `at` is readable for `T`.
pub(crate) unsafe fn get<T: Copy>(at: usize) -> T {
    // SAFETY: by the caller.
    unsafe { (at as *const T).read_unaligned() }
}

/// # Safety
/// `at` is writable for `T`.
pub(crate) unsafe fn put<T>(at: usize, value: T) {
    // SAFETY: by the caller.
    unsafe { (at as *mut T).write_unaligned(value) }
}

/// Calls the title's function at `f`. A full register an argument.
///
/// # Safety
/// `f` is a function of the title's of one argument, right for it.
pub(crate) unsafe fn call1(f: usize, a: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(f) };
    f(a)
}

/// # Safety
/// As [`call1`], of two.
pub(crate) unsafe fn call2(f: usize, a: u64, b: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(f) };
    f(a, b)
}

/// # Safety
/// As [`call1`], of three.
pub(crate) unsafe fn call3(f: usize, a: u64, b: u64, c: u64) -> u64 {
    // SAFETY: by the caller.
    let f: extern "system" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(f) };
    f(a, b, c)
}

/// The function as it was that a hook of [`Changes::before`] stands before.
pub(crate) fn kept(original: &AtomicUsize) -> usize {
    original.load(Ordering::Acquire)
}

/// Changes to the title's code that go in together.
#[derive(Default)]
pub(crate) struct Changes<'a> {
    /// Functions of the title's that ours take the place of.
    pub instead: &'a [(&'a Function, usize)],
    /// Those that ours stand before, and where the function as it was is kept ([`kept`]).
    pub before: &'a [(&'a Function, usize, &'a AtomicUsize)],
    /// Single calls that come to ours.
    pub calls: &'a [(&'a CallSite, usize)],
    /// Instructions written over.
    pub code: &'a [Load],
}

impl Changes<'_> {
    /// Whether the image at `base` has, at every place, the code the table names. The offset of the first
    /// that has other code if not.
    ///
    /// # Safety
    /// An image with code at each place is mapped at `base`.
    pub(crate) unsafe fn compare(&self, base: usize) -> Result<(), usize> {
        let functions = self.instead.iter().map(|&(f, _)| f);
        let functions = functions.chain(self.before.iter().map(|&(f, ..)| f));
        let mut code = functions
            .map(|f| (f.rva, f.entry))
            .chain(self.calls.iter().map(|&(c, _)| (c.rva, &c.bytes[..])))
            .chain(self.code.iter().map(|c| (c.rva, c.old)));
        // SAFETY: by the caller.
        let other = code.find(|&(rva, bytes)| unsafe {
            std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) != bytes
        });
        other.map_or(Ok(()), |(rva, _)| Err(rva))
    }

    /// Makes the changes in the image at `base`, for `what`.
    ///
    /// # Safety
    /// [`Changes::compare`] found the image to be the one the changes are for; each hook has the
    /// signature of the function, or of the one called; no title code runs yet.
    pub(crate) unsafe fn place(&self, base: usize, what: &str) {
        let placed = |rva: usize, r: Result<(), tempo_loader::DetourError>| match r {
            Ok(()) => tracing::debug!("hook: title+{rva:#x} comes to the layer ({what})"),
            Err(e) => panic!("title+{rva:#x} was not changed after it was compared ({what}): {e}"),
        };
        for c in self.code {
            // SAFETY (each): by the caller.
            placed(c.rva, unsafe {
                tempo_loader::patch(base + c.rva, c.old, c.new)
            });
        }
        for &(f, hook) in self.instead {
            placed(f.rva, unsafe {
                tempo_loader::replace(base + f.rva, f.entry, hook)
            });
        }
        for &(f, hook, original) in self.before {
            placed(f.rva, unsafe {
                tempo_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original)
            });
        }
        for &(c, hook) in self.calls {
            placed(c.rva, unsafe {
                tempo_loader::call_site(base + c.rva, &c.bytes, hook)
            });
        }
    }
}

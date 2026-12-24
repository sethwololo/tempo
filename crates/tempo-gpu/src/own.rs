//! A value one thread uses at a time by the rules of what holds it, not by a lock's.
//!
//! A host list ([`crate::host::HostList`]) is recorded by one thread, then read by the thread that submits it, then
//! emptied by the one that lands it, each handed it by the one before under a lock of its own. Its parts were each
//! behind a `Mutex` all the same, taken and let go tens of thousands of times a frame with nobody to meet
//! (`docs/notes/locks-on-the-recording-path.md`).
//!
//! [`Own`] keeps the shape of a lock (a guard, one borrow at a time) and writes only its thread's memory: a flag set
//! and cleared by plain stores. A diagnostics build sets it by an exchange, which sees every meeting of two threads,
//! and counts them; a release build sees all but one within the same few nanoseconds, and stands for the other thread
//! as a lock would.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering, compiler_fence};
use std::sync::{Mutex, MutexGuard};

pub(crate) struct Own<T> {
    busy: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: [`Own::new`]'s promise: no two threads use the value at once.
unsafe impl<T: Send> Sync for Own<T> {}

/// Meetings of two threads at one value since the start ([`met`]).
static MET: AtomicU64 = AtomicU64::new(0);

/// Another thread has the value (`busy`), which the rules of its holder say cannot be: said, and stood for.
#[cold]
#[track_caller]
fn met(busy: &AtomicBool, of: &str) {
    let met = MET.fetch_add(1, Ordering::Relaxed) + 1;
    if met.is_power_of_two() {
        tracing::error!(
            met,
            of,
            at = %std::panic::Location::caller(),
            "a part of a list asked for by two threads at once"
        );
    }
    while busy.load(Ordering::Acquire) {
        std::thread::yield_now();
    }
}

impl<T> Own<T> {
    /// # Safety
    ///
    /// No two threads use the value at once: each hands it to the next by something that orders their memory (a lock,
    /// a channel, a released flag).
    pub(crate) const unsafe fn new(value: T) -> Self {
        Self {
            busy: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    /// The value, for the calling thread until the guard goes. As with a lock, a thread that asks for a value it has
    /// already stands for good.
    #[inline]
    #[track_caller]
    pub(crate) fn lock(&self) -> Owned<'_, T> {
        #[cfg(feature = "diagnostics")]
        while self.busy.swap(true, Ordering::Acquire) {
            met(&self.busy, std::any::type_name::<T>());
        }
        #[cfg(not(feature = "diagnostics"))]
        {
            if self.busy.load(Ordering::Acquire) {
                met(&self.busy, std::any::type_name::<T>());
            }
            self.busy.store(true, Ordering::Relaxed);
        }
        Owned {
            of: self,
            _here: std::marker::PhantomData,
        }
    }
}

/// [`Own::lock`]'s guard; it stays on its thread.
pub(crate) struct Owned<'a, T> {
    of: &'a Own<T>,
    _here: std::marker::PhantomData<*const ()>,
}

impl<T> std::ops::Deref for Owned<'_, T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        // SAFETY: the guard is the one use of the value ([`Own::new`]).
        unsafe { &*self.of.value.get() }
    }
}

impl<T> std::ops::DerefMut for Owned<'_, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above, and the guard is borrowed whole.
        unsafe { &mut *self.of.value.get() }
    }
}

impl<T> Drop for Owned<'_, T> {
    #[inline]
    fn drop(&mut self) {
        self.of.busy.store(false, Ordering::Release);
    }
}

/// A lock one thread takes nearly every time: the notes of a list the title records (`crate::defer`), which another
/// thread takes only where it is about to write a table the notes' draws read. The owner takes it by plain stores and
/// one load; the other thread makes up for the fence the owner leaves out, by having every processor that runs a
/// thread of the process empty its stores (`FlushProcessWriteBuffers`, some microseconds).
pub(crate) struct Biased<T> {
    /// The owner has the value.
    busy: AtomicBool,
    /// Another thread has it, or waits for the owner to let it go.
    asked: AtomicBool,
    /// The other threads' own turn.
    others: Mutex<()>,
    value: UnsafeCell<T>,
}

// SAFETY: [`Biased::new`]'s promise for the owner, and the lock for the others.
unsafe impl<T: Send> Sync for Biased<T> {}

impl<T> Biased<T> {
    /// # Safety
    ///
    /// No two threads are the owner ([`Biased::own`]) at once: each hands that to the next by something that orders
    /// their memory.
    pub(crate) const unsafe fn new(value: T) -> Self {
        Self {
            busy: AtomicBool::new(false),
            asked: AtomicBool::new(false),
            others: Mutex::new(()),
            value: UnsafeCell::new(value),
        }
    }

    /// The value, for its owner.
    #[inline]
    #[track_caller]
    pub(crate) fn own(&self) -> BiasedGuard<'_, T> {
        if self.busy.load(Ordering::Acquire) {
            met(&self.busy, std::any::type_name::<T>());
        }
        loop {
            self.busy.store(true, Ordering::Relaxed);
            // The compiler keeps the store before the load. The processor may not: then the store is seen by the other
            // thread after its flush, or the load sees that thread's `asked`.
            compiler_fence(Ordering::SeqCst);
            if !self.asked.load(Ordering::Acquire) {
                break;
            }
            self.give_way();
        }
        BiasedGuard {
            of: self,
            other: None,
            _here: std::marker::PhantomData,
        }
    }

    /// The owner lets another thread have the value first.
    #[cold]
    fn give_way(&self) {
        self.busy.store(false, Ordering::Release);
        while self.asked.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
    }

    /// The value, for a thread that is not its owner.
    #[cold]
    pub(crate) fn other(&self) -> BiasedGuard<'_, T> {
        let turn = self.others.lock().unwrap_or_else(|e| e.into_inner());
        self.asked.store(true, Ordering::SeqCst);
        // SAFETY: a call with no arguments.
        unsafe { windows::Win32::System::Threading::FlushProcessWriteBuffers() };
        while self.busy.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        BiasedGuard {
            of: self,
            other: Some(turn),
            _here: std::marker::PhantomData,
        }
    }
}

/// [`Biased`]'s guard; it stays on its thread.
pub(crate) struct BiasedGuard<'a, T> {
    of: &'a Biased<T>,
    other: Option<MutexGuard<'a, ()>>,
    _here: std::marker::PhantomData<*const ()>,
}

impl<T> std::ops::Deref for BiasedGuard<'_, T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        // SAFETY: the guard is the one use of the value: the owner's while no other thread asked, or another
        // thread's while the owner stands aside.
        unsafe { &*self.of.value.get() }
    }
}

impl<T> std::ops::DerefMut for BiasedGuard<'_, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above, and the guard is borrowed whole.
        unsafe { &mut *self.of.value.get() }
    }
}

impl<T> Drop for BiasedGuard<'_, T> {
    #[inline]
    fn drop(&mut self) {
        let done = if self.other.is_some() {
            &self.of.asked
        } else {
            &self.of.busy
        };
        done.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owner_and_another_thread_never_have_the_value_at_once() {
        // SAFETY: one thread owns it below.
        let value = unsafe { Biased::new([0u64; 2]) };
        const OWN: u64 = 2_000_000;
        const OTHER: u64 = 2_000;
        let add = |mut both: BiasedGuard<'_, [u64; 2]>| {
            assert_eq!(both[0], both[1]);
            both[0] += 1;
            std::hint::black_box(&mut *both);
            both[1] += 1;
        };
        std::thread::scope(|s| {
            s.spawn(|| (0..OWN).for_each(|_| add(value.own())));
            for _ in 0..2 {
                s.spawn(|| (0..OTHER).for_each(|_| add(value.other())));
            }
        });
        assert_eq!(*value.own(), [OWN + 2 * OTHER; 2]);
    }

    #[test]
    fn a_value_goes_from_thread_to_thread() {
        // SAFETY: the threads below take turns, each joined before the next begins.
        let value = unsafe { Own::new(Vec::new()) };
        for i in 0..4 {
            std::thread::scope(|s| {
                s.spawn(|| value.lock().push(i));
            });
        }
        assert_eq!(*value.lock(), [0, 1, 2, 3]);
    }

    #[test]
    fn a_thread_that_finds_the_value_taken_stands() {
        // SAFETY: the other thread asks only while this one has the guard, and gets the value after it goes.
        let value = unsafe { Own::new(0) };
        std::thread::scope(|s| {
            let mut mine = value.lock();
            let other = s.spawn(|| *value.lock());
            while MET.load(Ordering::Relaxed) == 0 {
                std::thread::yield_now();
            }
            *mine = 7;
            drop(mine);
            assert_eq!(other.join().expect("the other thread"), 7);
        });
    }
}

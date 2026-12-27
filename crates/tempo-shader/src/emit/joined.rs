//! Several of the console's thread groups in one of the host's.
//!
//! A thread group has a cost to start on the card whatever its program does, and a light program
//! of many small groups is mostly that cost (`docs/notes/thread-group-launch.md`). The programs of
//! [`PROGRAMS`] have a second form, translated beside the usual one ([`as_joined`]): its host group
//! holds [`GROUPS`] of the console's groups, next to one another in x, so that a dispatch starts
//! a quarter of the groups. `tempo-gpu` picks it for a dispatch whose groups in x are a multiple
//! of [`GROUPS`].
//!
//! What makes it exact, for a program whose group is one console wave of 32 threads: the host
//! waves are of 32 (the form requires them), each the threads of one console group by the group's
//! flat thread index. So what the program does across lanes stays inside its console group; each
//! console group has its own part of the host group's shared memory; and a group barrier waits for
//! the other console groups too, which changes no result. A program of larger groups is joined
//! only where it does nothing across lanes and has no shared memory: no thread knows of another,
//! whatever the host's waves are.

use super::bitcode::{Attr, Bin, V};
use super::shader::Shader;
use crate::ShaderError;
use crate::native::{NativeProgram, StageIo};
use std::cell::Cell;

/// The console's thread groups in one of the host's, in the joined form.
pub const GROUPS: u32 = 4;

/// The threads of a console wave of 32.
const WAVE: u32 = 32;

/// The programs with a joined form: light ones that the title runs as many small groups, each
/// measured faster joined (`docs/notes/thread-group-launch.md`, which also lists those that are
/// not).
const PROGRAMS: [u64; 5] = [
    0x34fb_51b8_a031_2e82,
    0x66d8_f8f6_a74f_eddb,
    0x6802_9c67_dca0_1425,
    0xcb6a_dcc6_da26_13ff,
    0xffdb_4344_5541_c981,
];

/// Whether the program whose hash is `hash` (as [`super::has_rr_variant`]'s) has a joined form.
pub fn has_joined(hash: u64) -> bool {
    PROGRAMS.contains(&hash)
}

thread_local! {
    /// The program being emitted on this thread is its joined form ([`as_joined`]).
    static JOINED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` (a [`super::translate`] or [`super::emit`]) as the translation of a compute
/// program's joined form. A program whose groups cannot be joined does not translate so.
pub fn as_joined<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            JOINED.set(self.0);
        }
    }
    let _back = Back(JOINED.replace(true));
    f()
}

/// Whether the program being emitted is its joined form.
pub(super) fn asked() -> bool {
    JOINED.get()
}

/// Refuses the joined form of a program whose groups cannot be joined.
pub(super) fn check(native: &NativeProgram) -> Result<(), ShaderError> {
    let joins = match native.io {
        StageIo::Cs(cs) => {
            let threads = cs.threads.iter().product::<u32>();
            is_one_wave(native.wave64, threads)
                || cs.lds_bytes() == 0 && threads.is_power_of_two() && threads * GROUPS <= 1024
        }
        _ => false,
    };
    if asked() && !joins {
        return Err(ShaderError::Unsupported {
            offset: 0,
            what: "joining the thread groups of a program whose group is not one wave of 32 and has shared memory",
        });
    }
    Ok(())
}

/// Whether a console group of `threads` is one console wave of 32: joined, each is a host wave,
/// which the form then requires to be of 32.
pub(super) fn is_one_wave(wave64: bool, threads: u32) -> bool {
    !wave64 && threads == WAVE
}

/// How the console's groups lie in a joined host group ([`Shader::join`]).
#[derive(Clone, Copy)]
pub(crate) struct Join {
    /// Which of the host group's console groups the thread belongs to.
    part: V,
    /// The first dword of that group's shared memory.
    lds: Option<V>,
}

impl Shader {
    /// Makes the compute shader's host group hold [`GROUPS`] of the console's ([`check`]ed).
    pub fn join(&mut self) {
        let entry = self.entry;
        let flat = self.flat_thread(entry);
        let shift = self.m.i32(self.console_threads().trailing_zeros());
        let part = self.m.bin(entry, Bin::LShr, flat, shift);
        self.join = Some(Join { part, lds: None });
    }

    /// With the shared memory's size settled: where this thread's console group has its own.
    pub fn join_lds(&mut self) {
        if let Some(join) = self.join
            && self.lds_dwords > 0
        {
            let size = self.m.i32(self.lds_dwords);
            let lds = self.m.bin(self.entry, Bin::Mul, join.part, size);
            self.join = Some(Join {
                lds: Some(lds),
                ..join
            });
        }
    }

    /// The threads of a console group, a power of two ([`check`]).
    fn console_threads(&self) -> u32 {
        self.threads.map_or(WAVE, |t| t.iter().product())
    }

    /// The host's thread index in its group.
    fn flat_thread(&mut self, block: usize) -> V {
        let ty = self.t.i32;
        self.op_as_given(
            block,
            "flattenedThreadIdInGroup.i32",
            Attr::ReadNone,
            ty,
            96,
            &[],
        )
    }

    /// The thread's index in its console group.
    pub(super) fn joined_thread(&mut self, block: usize) -> V {
        let flat = self.flat_thread(block);
        let last = self.m.i32(self.console_threads() - 1);
        self.m.bin(block, Bin::And, flat, last)
    }

    /// The number in x of the thread's console group, of the host group's `id`.
    pub fn console_group(&mut self, id: V) -> V {
        let Some(join) = self.join else { return id };
        let groups = self.m.i32(GROUPS);
        let first = self.m.bin(self.entry, Bin::Mul, id, groups);
        self.m.bin(self.entry, Bin::Add, first, join.part)
    }

    /// The dword `index` of the console group's shared memory `lds`.
    pub fn lds_element(&mut self, block: usize, lds: V, index: V) -> V {
        let index = match self.join.and_then(|j| j.lds) {
            Some(first) => self.m.bin(block, Bin::Add, index, first),
            None => index,
        };
        self.m.element(block, lds, index)
    }
}

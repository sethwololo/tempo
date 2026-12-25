//! What a list has been told, so that it is told only what differs.
//!
//! The engine changes its state a little at a time and often to what it was; each word to a list
//! costs processor time here and in the driver. The recorder says what a draw needs
//! ([`State::set_viewport`] and the others), and [`State::due`] names what the list does not have
//! yet. The state of a list begins empty: nothing is taken over from the one before.

use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;

use super::{CardAddress, ViewSlot};

/// The dwords a root signature may have, which are also the most parameters it can have.
pub const ROOT_DWORDS: usize = 64;

/// A pipeline or a root signature, by a number each has for itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub nearest: f32,
    pub farthest: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scissor {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indices {
    pub at: CardAddress,
    pub bytes: u32,
    /// 32 bits each, not 16.
    pub wide: bool,
}

/// The place of a target's view, where the processor finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetPlace(pub usize);

/// What is drawn to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Targets {
    pub colours: [Option<TargetPlace>; 8],
    pub depth: Option<TargetPlace>,
}

/// One thing to tell the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    Pipeline(Id),
    Topology(D3D_PRIMITIVE_TOPOLOGY),
    Indices(Indices),
    Targets(Targets),
    Viewport(Viewport),
    Scissor(Scissor),
    Blend([f32; 4]),
    Stencil(u32),
}

/// A value a list has to be told of when it is another than it has.
#[derive(Clone, Copy)]
struct Value<T> {
    wanted: Option<T>,
    told: Option<T>,
}

impl<T: Copy + PartialEq> Value<T> {
    const NONE: Value<T> = Value {
        wanted: None,
        told: None,
    };

    fn due(&mut self) -> Option<T> {
        self.told = self.wanted;
        self.wanted
    }
}

macro_rules! state {
    ($($field:ident: $type:ty, $set:ident, $variant:ident;)*) => {
        /// The state of a list's draws beside what the programs are given ([`Arguments`]).
        pub struct State {
            $($field: Value<$type>,)*
            /// A bit for each value the list has to be told of, in the order above.
            due: u32,
        }

        /// The bits of [`State::due`].
        #[allow(non_camel_case_types)]
        enum Bit { $($field,)* }

        impl Default for State {
            fn default() -> Self {
                State { $($field: Value::NONE,)* due: 0 }
            }
        }

        impl State {
            $(pub fn $set(&mut self, value: $type) {
                let bit = 1 << Bit::$field as u32;
                self.$field.wanted = Some(value);
                if self.$field.told == Some(value) {
                    self.due &= !bit;
                } else {
                    self.due |= bit;
                }
            })*

            /// A new list, which has been told nothing: it is due all that was said before.
            pub fn new_list(&mut self) {
                $(
                    self.$field.told = None;
                    if self.$field.wanted.is_some() {
                        self.due |= 1 << Bit::$field as u32;
                    }
                )*
            }

            /// Names what the list has to be told before the next draw, and takes it as told.
            pub fn due(&mut self, mut tell: impl FnMut(Set)) {
                let due = std::mem::take(&mut self.due);
                if due == 0 {
                    return;
                }
                $(if due & 1 << Bit::$field as u32 != 0
                    && let Some(value) = self.$field.due()
                {
                    tell(Set::$variant(value));
                })*
            }
        }
    };
}

impl State {
    /// As [`Self::due`], of the pipeline alone: all a dispatch needs.
    pub fn due_pipeline(&mut self, mut tell: impl FnMut(Set)) {
        let bit = 1 << Bit::pipeline as u32;
        if self.due & bit != 0
            && let Some(id) = self.pipeline.due()
        {
            self.due &= !bit;
            tell(Set::Pipeline(id));
        }
    }
}

state! {
    pipeline: Id, set_pipeline, Pipeline;
    topology: D3D_PRIMITIVE_TOPOLOGY, set_topology, Topology;
    indices: Indices, set_indices, Indices;
    targets: Targets, set_targets, Targets;
    viewport: Viewport, set_viewport, Viewport;
    scissor: Scissor, set_scissor, Scissor;
    blend: [f32; 4], set_blend, Blend;
    stencil: u32, set_stencil, Stencil;
}

/// What a parameter of a root signature is given: where a buffer lies, or which slot of the heap a
/// table begins at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Argument {
    Address(CardAddress),
    Table(ViewSlot),
}

/// A run of root constants: `values` from dword `first` of parameter `param` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Constants<'a> {
    pub param: u32,
    pub first: u32,
    pub values: &'a [u32],
}

/// What a list's programs are given: the arguments of one root signature. Draws have one, dispatches
/// another.
pub struct Arguments {
    signature: Option<Id>,
    /// The signature is one the list was not told of.
    signature_due: bool,
    /// Each parameter's constants begin here, `u8::MAX` for a parameter that has none.
    begins: [u8; ROOT_DWORDS],
    constants: [u32; ROOT_DWORDS],
    arguments: [Option<Argument>; ROOT_DWORDS],
    /// A bit for each dword and each parameter: the list was told of it; it is due.
    constants_told: u64,
    constants_due: u64,
    arguments_due: u64,
    /// A bit for each parameter that has to be given an address or a table.
    needed: u64,
    given: u64,
}

impl Default for Arguments {
    fn default() -> Self {
        Arguments {
            signature: None,
            signature_due: false,
            begins: [u8::MAX; ROOT_DWORDS],
            constants: [0; ROOT_DWORDS],
            arguments: [None; ROOT_DWORDS],
            constants_told: 0,
            constants_due: 0,
            arguments_due: 0,
            needed: 0,
            given: 0,
        }
    }
}

impl Arguments {
    /// The programs take their arguments by this signature, whose parameters have so many dwords
    /// of constants (0: an address or a table). Another signature than before has none of its
    /// arguments, and its constants are 0.
    pub fn set_signature(&mut self, signature: Id, constants: &[u8]) {
        if self.signature == Some(signature) {
            return;
        }
        *self = Arguments {
            signature: Some(signature),
            signature_due: true,
            ..Arguments::default()
        };
        let mut next = 0;
        for (param, &dwords) in constants.iter().enumerate() {
            if dwords > 0 {
                self.begins[param] = next;
                next += dwords;
            } else {
                self.needed |= 1 << param;
            }
        }
        self.constants_due = u64::MAX.checked_shr(64 - u32::from(next)).unwrap_or(0);
    }

    /// A new list, which has been told nothing: what was given before is due again.
    pub fn new_list(&mut self) {
        self.constants_due |= self.constants_told;
        self.constants_told = 0;
        self.signature_due = self.signature.is_some();
        self.arguments_due = self.given;
    }

    /// The first parameter that needs an address or a table and was given none: a draw would read
    /// from nowhere.
    pub fn missing(&self) -> Option<u32> {
        let missing = self.needed & !self.given;
        (missing != 0).then(|| missing.trailing_zeros())
    }

    /// Dword `dword` of the constants of parameter `param`.
    pub fn set_constant(&mut self, param: usize, dword: usize, value: u32) {
        let at = usize::from(self.begins[param]) + dword;
        let Some(place) = self.constants.get_mut(at) else {
            debug_assert!(false, "parameter {param} has no dword {dword}");
            return;
        };
        let bit = 1 << at;
        if *place != value {
            *place = value;
            self.constants_due |= bit;
            self.constants_told &= !bit;
        }
    }

    pub fn set(&mut self, param: usize, argument: Argument) {
        if self.arguments[param] != Some(argument) {
            self.arguments[param] = Some(argument);
            self.arguments_due |= 1 << param;
            self.given |= 1 << param;
        }
    }

    /// Names what the list has to be told before the next draw, and takes it as told: the
    /// signature first, then the constants, a run of them at a time, then the other arguments.
    pub fn due<L>(
        &mut self,
        list: &mut L,
        signature: impl FnOnce(&mut L, Id),
        mut constants: impl FnMut(&mut L, Constants<'_>),
        mut argument: impl FnMut(&mut L, u32, Argument),
    ) {
        if std::mem::take(&mut self.signature_due)
            && let Some(id) = self.signature
        {
            signature(list, id);
        }
        let mut due = std::mem::take(&mut self.constants_due);
        self.constants_told |= due;
        for (param, &begin) in self.begins.iter().enumerate().rev() {
            if due == 0 {
                break;
            }
            if begin == u8::MAX {
                continue;
            }
            // (From the last parameter back, so its dwords are all that are left from here on.)
            let begin = u32::from(begin);
            let mut mine = due >> begin << begin;
            due &= !mine;
            while mine != 0 {
                let first = mine.trailing_zeros();
                let count = (mine >> first).trailing_ones();
                let run = first as usize..(first + count) as usize;
                constants(
                    list,
                    Constants {
                        param: param as u32,
                        first: first - begin,
                        values: &self.constants[run],
                    },
                );
                mine &= u64::MAX.checked_shl(first + count).unwrap_or(0);
            }
        }
        let mut due = std::mem::take(&mut self.arguments_due);
        while due != 0 {
            let param = due.trailing_zeros();
            due &= due - 1;
            if let Some(given) = self.arguments[param as usize] {
                argument(list, param, given);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D::{
        D3D_PRIMITIVE_TOPOLOGY_LINELIST, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    };

    use super::*;
    use crate::core::random::rounds;

    /// A list as it stands: every value it was told last.
    #[derive(Default, Debug, PartialEq, Clone)]
    struct Told {
        pipeline: Option<Id>,
        topology: Option<D3D_PRIMITIVE_TOPOLOGY>,
        viewport: Option<Viewport>,
        stencil: Option<u32>,
    }

    impl Told {
        fn tell(&mut self, set: Set) {
            let before = self.clone();
            match set {
                Set::Pipeline(v) => self.pipeline = Some(v),
                Set::Topology(v) => self.topology = Some(v),
                Set::Viewport(v) => self.viewport = Some(v),
                Set::Stencil(v) => self.stencil = Some(v),
                other => panic!("nobody asked for {other:?}"),
            }
            assert_ne!(*self, before, "{set:?} was there already");
        }
    }

    #[test]
    fn a_draw_finds_the_state_that_was_asked_for_and_nothing_is_said_twice() {
        rounds(200, |random| {
            let (mut state, mut list, mut wanted) =
                (State::default(), Told::default(), Told::default());
            for _ in 0..200 {
                let value = random.below(3) as u32;
                match random.below(7) {
                    0 => {
                        wanted.pipeline = Some(Id(value));
                        state.set_pipeline(Id(value));
                    }
                    1 => {
                        let topology = [
                            D3D_PRIMITIVE_TOPOLOGY_LINELIST,
                            D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                        ][value as usize % 2];
                        wanted.topology = Some(topology);
                        state.set_topology(topology);
                    }
                    2 => {
                        let viewport = Viewport {
                            width: value as f32,
                            ..Default::default()
                        };
                        wanted.viewport = Some(viewport);
                        state.set_viewport(viewport);
                    }
                    3 => {
                        wanted.stencil = Some(value);
                        state.set_stencil(value);
                    }
                    4 if random.once_in(4) => {
                        list = Told::default();
                        state.new_list();
                    }
                    _ => {
                        state.due(|set| list.tell(set));
                        assert_eq!(list, wanted);
                    }
                }
            }
        });
    }

    /// The arguments as a list has them: by parameter, the constants of each by dword.
    #[derive(Default, Debug, PartialEq, Clone)]
    struct Given {
        signature: Option<Id>,
        constants: Vec<Vec<u32>>,
        arguments: Vec<Option<Argument>>,
    }

    impl Given {
        fn signature(&mut self, id: Id) {
            // (Left and taken up again between two draws, it is said once more than it must be.)
            *self = Given::of(id);
        }

        fn of(id: Id) -> Given {
            Given {
                signature: Some(id),
                constants: SIGNATURES[id.0 as usize]
                    .iter()
                    .map(|&n| vec![0; usize::from(n)])
                    .collect(),
                arguments: vec![None; SIGNATURES[id.0 as usize].len()],
            }
        }

        fn constants(&mut self, run: Constants<'_>) {
            assert!(!run.values.is_empty());
            for (k, &value) in run.values.iter().enumerate() {
                self.constants[run.param as usize][run.first as usize + k] = value;
            }
        }

        fn argument(&mut self, param: u32, argument: Argument) {
            let place = &mut self.arguments[param as usize];
            assert_ne!(place.replace(argument), Some(argument), "said twice");
        }
    }

    /// Parameters with constants (their dwords) and without (0).
    const SIGNATURES: [&[u8]; 3] = [&[4, 0, 0, 7], &[0, 63], &[0, 0, 32, 32]];

    #[test]
    fn a_draw_finds_the_arguments_that_were_given_by_its_signature() {
        rounds(300, |random| {
            let mut arguments = Arguments::default();
            let (mut list, mut wanted) = (Given::default(), Given::default());
            for _ in 0..300 {
                if wanted.signature.is_none() || random.once_in(12) {
                    let id = Id(random.below(3) as u32);
                    arguments.set_signature(id, SIGNATURES[id.0 as usize]);
                    if wanted.signature != Some(id) {
                        wanted = Given::of(id);
                    }
                    continue;
                }
                if random.once_in(20) {
                    arguments.new_list();
                    list = Given::default();
                    continue;
                }
                if random.once_in(4) {
                    arguments.due(
                        &mut list,
                        Given::signature,
                        Given::constants,
                        Given::argument,
                    );
                    assert_eq!(list, wanted);
                    let needed = SIGNATURES[wanted.signature.expect("one").0 as usize];
                    let mut each = needed.iter().zip(&wanted.arguments);
                    let missing = each.position(|(&dwords, a)| dwords == 0 && a.is_none());
                    assert_eq!(arguments.missing(), missing.map(|n| n as u32));
                    continue;
                }
                let param = random.index(wanted.arguments.len());
                let dwords = wanted.constants[param].len();
                if dwords > 0 {
                    let (dword, value) = (random.index(dwords), random.below(3) as u32);
                    wanted.constants[param][dword] = value;
                    arguments.set_constant(param, dword, value);
                } else {
                    let n = random.below(3);
                    let argument = if random.once_in(2) {
                        Argument::Address(CardAddress(n * 256))
                    } else {
                        Argument::Table(ViewSlot(n as u32))
                    };
                    // (Given back and forth between two draws, it is due once more than it must
                    // be; the model of the list would call that said twice.)
                    if arguments.arguments_due & 1 << param == 0 {
                        wanted.arguments[param] = Some(argument);
                        arguments.set(param, argument);
                    }
                }
            }
        });
    }
}

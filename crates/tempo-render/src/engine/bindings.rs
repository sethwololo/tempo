//! What the engine gives a pipeline's programs: its tables of views, root constants and root views,
//! by the root parameters of the title's signature.
//!
//! A pass binds objects to numbered slots of its context, or brings a table that is ready. The
//! programs' record says which slot goes to which entry of which table, so a table is known
//! without the engine writing it: [`Bindings::entry_of`] gives the 32 bytes that describe one view,
//! the title's **record** of it, which lies in the engine's own heap or in the frame's memory.
//!
//! The places are from CoinTosser (GPL-3.0-or-later, `crates/hustler-pc/src/render/engine.rs`,
//! `recorder.rs`), for the build [`super::functions::BUILD`].

use super::calls::Engine;
use super::context::{Context, Pipe, bits, read};
use crate::core::TitleAddress;

/// Places in a context: what is bound to each slot, and how many bytes a slot has that nobody has
/// brought to the card yet (16 bits each; 0: the slot has an object).
mod slots {
    pub const READ: usize = 0x40;
    pub const WRITTEN: usize = 0x39C0;
    pub const CONSTANTS: usize = 0x5540;
    pub const READ_WAITS: usize = 0x6200;
    pub const CONSTANTS_WAIT: usize = 0x70C0;
}

/// Where an object bound to a slot keeps the address of its view's record.
const VIEW: usize = 0x18;
const CONSTANT_VIEW: usize = 0x38;

/// The most entries a table of the engine's is taken to have where its layout does not say.
pub const TABLE_MOST: usize = 256;

/// What an entry of a table shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Read,
    Written,
    Constants,
}

/// One line of a table's layout: the slot whose view goes to an entry, and which of the engine's
/// empty views stands there when nothing is bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub slot: u16,
    pub entry: u16,
    pub empty: u8,
}

impl Line {
    /// The line a layout's word stands for.
    pub fn of(word: u32) -> Line {
        Line {
            slot: (word & 0x7FF) as u16,
            entry: ((word >> 11 & 0x7FE0) / 32) as u16,
            empty: if word & 0x8000 != 0 {
                4
            } else {
                (word >> 12 & 3) as u8
            },
        }
    }
}

/// Where a context names what a line shows, in bytes from its beginning; [`Bindings::record`] by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The address of the object bound to the line's slot.
    pub object: usize,
    /// How many bytes wait there to be brought to the card (16 bits), if any ever do.
    pub waits: Option<usize>,
    /// In the object: the address of its view's record.
    pub view: usize,
}

impl Place {
    pub const fn of(shows: Shows, line: Line) -> Place {
        let slot = line.slot as usize;
        let (objects, waits, view) = match shows {
            Shows::Read => (slots::READ, Some(slots::READ_WAITS + 2 * slot), VIEW),
            Shows::Written => (slots::WRITTEN, None, VIEW),
            Shows::Constants => (
                slots::CONSTANTS,
                Some(slots::CONSTANTS_WAIT + 2 * slot),
                CONSTANT_VIEW,
            ),
        };
        Place {
            object: objects + 8 * slot,
            waits,
            view,
        }
    }
}

/// A table's layout, by its address. It lives as long as the programs it is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Layout(usize);

impl Layout {
    fn get<T: Copy>(self, place: usize) -> T {
        // SAFETY: a layout of the engine's, by the promise of who made this.
        unsafe { read(self.0 + place) }
    }

    pub const fn address(self) -> usize {
        self.0
    }

    /// The entries of a table of this layout; 0 where it does not say.
    pub fn entries(self) -> usize {
        usize::from(self.get::<u16>(8))
    }

    /// Its lines, those of views that are read first, then of those written, then of constants.
    pub fn lines(self) -> impl Iterator<Item = (Shows, Line)> {
        let counts = [
            (Shows::Read, 0xB),
            (Shows::Written, 0xD),
            (Shows::Constants, 0xF),
        ];
        counts
            .into_iter()
            .flat_map(move |(shows, at)| {
                std::iter::repeat_n(shows, usize::from(self.get::<u8>(at)))
            })
            .enumerate()
            .map(move |(i, shows)| (shows, Line::of(self.get(0x18 + 4 * i))))
    }
}

/// A run of root parameters: the first and how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Params {
    pub first: u8,
    pub count: u8,
}

impl Params {
    /// Which of the run a root parameter is.
    pub fn place(self, param: u8) -> Option<usize> {
        let i = param.wrapping_sub(self.first);
        (i < self.count).then_some(usize::from(i))
    }
}

/// Where a pipe's programs' record says what they take: the record; the tables' layouts and their
/// root parameters, the constants, the root views that are read and written, in it.
struct RecordPlaces {
    layouts: usize,
    tables: usize,
    constants: usize,
    read: usize,
    written: usize,
}

/// Where the values are, in the context: ready tables, constants, the addresses of root views, and
/// the bytes of those that are read (eight a view, as the addresses).
struct ValuePlaces {
    ready: usize,
    constants: usize,
    read: usize,
    sizes: usize,
    written: usize,
}

const OF_DRAWS: RecordPlaces = RecordPlaces {
    layouts: 0x30,
    tables: 0x50,
    constants: 0x56,
    read: 0x58,
    written: 0x5A,
};
const OF_DISPATCHES: RecordPlaces = RecordPlaces {
    layouts: 0xE8,
    tables: 0x108,
    constants: 0x10E,
    read: 0x110,
    written: 0x112,
};

impl Pipe {
    const fn values(self) -> ValuePlaces {
        let (ready, constants) = match self {
            Pipe::Draws => (0x3_2160, 0x4_7A48),
            Pipe::Dispatches => (0x3_2160, 0x4_75A0),
            Pipe::Async => (0x3_1CE0, 0x4_7120),
        };
        let (read, sizes, written) = match self {
            Pipe::Draws => (0xDA40, 0xDA60, 0xDA80),
            Pipe::Dispatches | Pipe::Async => (0xDAC0, 0xDAE0, 0xDB00),
        };
        ValuePlaces {
            ready,
            constants,
            read,
            sizes,
            written,
        }
    }
}

/// A root view as a context has it, for a root parameter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RootView {
    pub param: u8,
    /// 0 for none.
    pub address: u64,
    /// Its bytes, 0 where the engine keeps no count of them.
    pub size: u64,
}

/// The address and the bytes of the first root view that is read, as `context` has them for the work
/// of `pipe`: the only one the engine sets.
pub fn first_read(context: Context, pipe: Pipe) -> (u64, u64) {
    let places = pipe.values();
    (context.get(places.read), context.get(places.sizes))
}

/// What the programs of a pipe take, and where a context has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bindings {
    context: Context,
    pipe: Pipe,
    /// The layout and the root parameter of each table there is.
    tables: [Option<(Layout, u8)>; 4],
    pub constants: Params,
    pub read: Params,
    pub written: Params,
}

impl Bindings {
    /// `None`: the context has no programs for this work.
    pub fn of(context: Context, pipe: Pipe) -> Option<Bindings> {
        let (record, places) = match pipe {
            Pipe::Draws => (context.programs(), OF_DRAWS),
            Pipe::Dispatches | Pipe::Async => (context.program(), OF_DISPATCHES),
        };
        if record == 0 {
            return None;
        }
        // SAFETY: a record of the engine's that its context names, which lives as long as its
        // programs do; plain numbers all.
        unsafe {
            let params = |place| {
                let [first, count]: [u8; 2] = read(record + place);
                Params { first, count }
            };
            let params_of: [u8; 4] = read(record + places.tables);
            let layouts: [usize; 4] = read(record + places.layouts);
            let table = |i: usize| {
                let there = params_of[i] != 0xFF && layouts[i] != 0;
                there.then_some((Layout(layouts[i]), params_of[i]))
            };
            Some(Bindings {
                context,
                pipe,
                tables: std::array::from_fn(table),
                constants: params(places.constants),
                read: params(places.read),
                written: params(places.written),
            })
        }
    }

    /// The tables there are: their number, their layout and their root parameter.
    pub fn tables(&self) -> impl Iterator<Item = (usize, Layout, u8)> {
        let all = self.tables.into_iter().enumerate();
        all.filter_map(|(i, t)| t.map(|(layout, param)| (i, layout, param)))
    }

    /// The table a pass brought ready, in place of what is bound to slots: the title's address of
    /// its first record, 0 where table `i` is none such.
    pub fn ready(&self, i: usize) -> u64 {
        self.context.get(self.pipe.values().ready + 8 * i)
    }

    /// Whether `raised` says that table `i` shows something else than it did, for the engine's own
    /// function that binds a draw's arguments; and that the root views read, those written, and the
    /// constants do.
    pub const fn table_raised(raised: u64, i: usize) -> bool {
        raised & bits::table(i) != 0
    }

    pub const fn read_raised(raised: u64) -> bool {
        raised & 1 << 0x24 != 0
    }

    pub const fn written_raised(raised: u64) -> bool {
        raised & 1 << 0x25 != 0
    }

    pub const fn constants_raised(raised: u64) -> bool {
        raised & 1 << 0x26 != 0
    }

    /// Root constants from the first on: as many dwords as `to` has.
    pub fn constants_into(&self, to: &mut [u32]) {
        let place = self.pipe.values().constants;
        for (i, dword) in to.iter_mut().enumerate() {
            *dword = self.context.get(place + 4 * i);
        }
    }

    /// The root views of a run ([`Self::read`], [`Self::written`]).
    pub fn root_views(&self, written: bool) -> impl Iterator<Item = RootView> {
        let values = self.pipe.values();
        let (run, place, sizes) = if written {
            (self.written, values.written, None)
        } else {
            (self.read, values.read, Some(values.sizes))
        };
        let context = self.context;
        (0..run.count).map(move |i| {
            let at = 8 * usize::from(i);
            RootView {
                param: run.first.wrapping_add(i),
                address: context.get(place + at),
                size: sizes.map_or(0, |sizes| context.get(sizes + at)),
            }
        })
    }

    /// The address a root view names, by the title's root parameter. `None`: the programs have no
    /// such view, or nothing is bound there.
    pub fn root_view(&self, param: u8) -> Option<TitleAddress> {
        let values = self.pipe.values();
        let place = if let Some(i) = self.read.place(param) {
            values.read + 8 * i
        } else {
            values.written + 8 * self.written.place(param)?
        };
        let address: u64 = self.context.get(place);
        (address != 0).then_some(TitleAddress(address))
    }

    /// The record of what a line of a table's layout wants, 0 where the engine has none even for
    /// nothing. Bytes that wait in the slot are brought to the card by the engine's own function
    /// first.
    ///
    /// # Safety
    /// `engine` is that of the context's image.
    pub unsafe fn record(&self, engine: &Engine, shows: Shows, line: Line) -> u64 {
        let place = Place::of(shows, line);
        let mut object: usize = self.context.get(place.object);
        if let Some(waits) = place.waits
            && let bytes @ 1.. = self.context.get::<u16>(waits)
        {
            self.context.put(waits, 0u16);
            // SAFETY: the caller's: the engine's function for just this, as it calls it.
            object = unsafe {
                engine.bring(
                    self.context,
                    self.pipe == Pipe::Async,
                    shows == Shows::Constants,
                    line.slot.into(),
                    object,
                    bytes.into(),
                )
            };
            self.context.put(place.object, object);
        }
        if object == 0 {
            // SAFETY: the caller's.
            return unsafe { engine.empty_view(shows, line.empty) };
        }
        // SAFETY: an object the engine has bound to a slot of this kind.
        unsafe { read(object + place.view) }
    }
}

#[cfg(test)]
mod tests {
    use super::super::calls::tests::Stand;
    use super::super::context::tests::Made;
    use super::*;

    const fn line(slot: u32, entry: u32, empty: u32) -> u32 {
        let empty = if empty == 4 { 0x8000 } else { empty << 12 };
        slot | (entry * 32) << 11 | empty
    }

    /// A layout with two views that are read, one that is written and one of constants.
    fn layout() -> Vec<u32> {
        let mut words = vec![0u32; 6];
        words[2] = 7 | 2 << 24;
        words[3] = 1 << 8 | 1 << 24;
        words.extend([line(5, 0, 1), line(9, 6, 4), line(2, 3, 0), line(1, 1, 0)]);
        words
    }

    /// Programs of a draw: table 1 at root parameter 3, constants at 0, root views at 8 and 10.
    fn programs(layout: &[u32]) -> Vec<u8> {
        let mut record = vec![0u8; 0x60];
        record[0x38..0x40].copy_from_slice(&(layout.as_ptr() as usize).to_le_bytes());
        record[0x50..0x54].copy_from_slice(&[0xFF, 3, 0xFF, 0xFF]);
        record[0x56..0x5C].copy_from_slice(&[0, 4, 8, 2, 10, 1]);
        record
    }

    #[test]
    fn a_layouts_lines_name_slots_and_entries() {
        let words = layout();
        let layout = Layout(words.as_ptr() as usize);
        assert_eq!(layout.entries(), 7);
        let lines: Vec<_> = layout.lines().collect();
        let line = |slot, entry, empty| Line { slot, entry, empty };
        assert_eq!(
            lines,
            [
                (Shows::Read, line(5, 0, 1)),
                (Shows::Read, line(9, 6, 4)),
                (Shows::Written, line(2, 3, 0)),
                (Shows::Constants, line(1, 1, 0)),
            ]
        );
    }

    #[test]
    fn what_programs_take_is_found_by_the_titles_root_parameters() {
        let words = layout();
        let record = programs(&words);
        let mut made = Made::new()
            .with(0x1_2328, record.as_ptr() as usize)
            .with(0x3_2160 + 8, 0xABCDusize)
            .with(0x4_7A48, [1u32, 2, 3, 4])
            .with(0xDA40, [0x1000u64, 0])
            .with(0xDA60, [0x40u64, 0])
            .with(0xDA80, 0x2000u64);
        let bindings = Bindings::of(made.context(), Pipe::Draws).unwrap();
        let tables: Vec<_> = bindings.tables().map(|(i, _, param)| (i, param)).collect();
        assert_eq!(tables, [(1, 3)]);
        assert_eq!((bindings.ready(0), bindings.ready(1)), (0, 0xABCD));
        let mut constants = [0; 4];
        bindings.constants_into(&mut constants);
        assert_eq!(constants, [1, 2, 3, 4]);
        let views = [8, 9, 10, 11].map(|p| bindings.root_view(p).map(|a| a.0));
        assert_eq!(views, [Some(0x1000), None, Some(0x2000), None]);
        let runs = [false, true].map(|w| bindings.root_views(w).collect::<Vec<_>>());
        let view = |param, address, size| RootView {
            param,
            address,
            size,
        };
        assert_eq!(
            runs,
            [
                vec![view(8, 0x1000, 0x40), view(9, 0, 0)],
                vec![view(10, 0x2000, 0)]
            ]
        );
        assert_eq!(first_read(made.context(), Pipe::Draws), (0x1000, 0x40));
        assert_eq!(Bindings::of(made.context(), Pipe::Async), None);
    }

    #[test]
    fn a_slots_view_is_its_objects_or_the_engines_empty_one() {
        let words = layout();
        let record = programs(&words);
        let mut object = [0u64; 8];
        (object[3], object[7]) = (0x111, 0x222);
        let at = object.as_ptr() as usize;
        let mut made = Made::new()
            .with(0x1_2328, record.as_ptr() as usize)
            .with(slots::READ + 8 * 5, at)
            .with(slots::CONSTANTS + 8, at);
        let bindings = Bindings::of(made.context(), Pipe::Draws).unwrap();
        let stand = Stand::new();
        let (_, layout, _) = bindings.tables().next().unwrap();
        // SAFETY: a stand-in for the engine, objects of the test's.
        let of = |(shows, line)| unsafe { bindings.record(&stand.engine(), shows, line) };
        let records: Vec<_> = layout.lines().map(of).collect();
        let empty = |shows, which| stand.empty(shows, which);
        assert_eq!(
            records,
            [
                0x111,
                empty(Shows::Read, 4),
                empty(Shows::Written, 0),
                0x222
            ]
        );
    }

    #[test]
    fn bytes_that_wait_in_a_slot_are_brought_once() {
        let words = layout();
        let record = programs(&words);
        let mut made = Made::new()
            .with(0x1_2328, record.as_ptr() as usize)
            .with(slots::CONSTANTS + 8, 0x7777usize)
            .with(slots::CONSTANTS_WAIT + 2, 48u16);
        let context = made.context();
        let bindings = Bindings::of(context, Pipe::Draws).unwrap();
        let stand = Stand::new();
        let wanted = Line {
            slot: 1,
            entry: 1,
            empty: 0,
        };
        // SAFETY: a stand-in for the engine, which gives an object of its own.
        let ask = || unsafe { bindings.record(&stand.engine(), Shows::Constants, wanted) };
        assert_eq!((ask(), ask()), (Stand::BROUGHT, Stand::BROUGHT));
        assert_eq!(Stand::take_brought(), [(false, true, 1, 0x7777, 48)]);
        assert_eq!(context.get::<u16>(slots::CONSTANTS_WAIT + 2), 0);
    }
}

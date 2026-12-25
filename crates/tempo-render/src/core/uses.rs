//! Which barriers a list needs (docs/notes/native-renderer.md, rule 4).
//!
//! The engine's lists are recorded on many threads and run in an order none of them knows. So every
//! texture is in the common layout, and all that was written is seen, at both ends of every list:
//! then no list has to know what another did. Inside a list, [`Uses`] keeps what was done last with
//! each part of each texture and says what has to change before the next thing is done.

use std::collections::HashMap;
use std::hash::Hash;

/// What is done with a part of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Use {
    /// Read by any shader, or copied from.
    Read,
    /// Copied to.
    CopyTo,
    /// Written, or written and read, by shaders.
    Written,
    /// Drawn to.
    Target,
    /// Depth is tested and written.
    Depth,
    /// Depth is tested, and may be read by shaders at the same time.
    DepthRead,
}

/// The arrangement of a texture's texels each use asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Layout {
    Common,
    Written,
    Target,
    Depth,
    DepthRead,
}

impl Use {
    pub const fn layout(self) -> Layout {
        match self {
            Use::Read | Use::CopyTo => Layout::Common,
            Use::Written => Layout::Written,
            Use::Target => Layout::Target,
            Use::Depth => Layout::Depth,
            Use::DepthRead => Layout::DepthRead,
        }
    }

    pub const fn writes(self) -> bool {
        !matches!(self, Use::Read | Use::DepthRead)
    }

    /// Whether a barrier stands between this use and `next`. The same thing done twice needs none:
    /// draws write targets and depth in their order, and writes of shaders over each other are the
    /// engine's to keep apart ([`Uses::written_again`]). Copies are not kept in order by anybody.
    fn stands_apart(self, next: Use) -> bool {
        self != next || self == Use::CopyTo
    }
}

/// How many parts a texture has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shape {
    pub levels: u16,
    pub slices: u16,
    /// 2 for depth with stencil, else 1.
    pub planes: u8,
}

impl Shape {
    pub const ONE: Shape = Shape {
        levels: 1,
        slices: 1,
        planes: 1,
    };

    fn parts(self) -> usize {
        usize::from(self.levels) * usize::from(self.slices) * usize::from(self.planes)
    }

    /// D3D12's number of a part (`D3D12CalcSubresource`).
    fn part(self, level: u16, slice: u16, plane: u8) -> u32 {
        let slices = u32::from(slice) + u32::from(plane) * u32::from(self.slices);
        u32::from(level) + slices * u32::from(self.levels)
    }
}

/// Some levels of some slices of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Parts {
    pub level: u16,
    pub levels: u16,
    pub slice: u16,
    pub slices: u16,
    pub plane: u8,
    pub planes: u8,
}

impl Parts {
    pub const fn all(shape: Shape) -> Parts {
        Parts {
            level: 0,
            levels: shape.levels,
            slice: 0,
            slices: shape.slices,
            plane: 0,
            planes: shape.planes,
        }
    }

    /// The parts, as far as a texture of `shape` has them, by their numbers.
    fn of(self, shape: Shape) -> impl Iterator<Item = u32> {
        let planes = self.plane..self.plane.saturating_add(self.planes).min(shape.planes);
        let slices = self.slice..self.slice.saturating_add(self.slices).min(shape.slices);
        let levels = self.level..self.level.saturating_add(self.levels).min(shape.levels);
        planes.flat_map(move |plane| {
            let levels = levels.clone();
            slices.clone().flat_map(move |slice| {
                let levels = levels.clone();
                levels.map(move |level| shape.part(level, slice, plane))
            })
        })
    }
}

/// Which parts of a texture change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Which {
    All,
    /// The part with this number.
    One(u32),
}

/// A barrier: what was done with a texture is over and seen before the next thing is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change<T> {
    pub texture: T,
    pub which: Which,
    pub from: Use,
    pub to: Use,
}

struct Known {
    /// The use of every part, while they are all alike.
    all: Option<Use>,
    /// The use of each, while they are not.
    each: Vec<Use>,
}

/// What a list did last with each texture. `T` names a texture.
pub struct Uses<T> {
    known: HashMap<T, Known>,
    /// Emptied vectors, for the next texture whose parts differ.
    spare: Vec<Vec<Use>>,
}

impl<T> Default for Uses<T> {
    fn default() -> Self {
        Uses {
            known: HashMap::new(),
            spare: Vec::new(),
        }
    }
}

impl<T: Copy + Eq + Hash> Uses<T> {
    /// `parts` of `texture` are to be used as `to`: what has to change first goes into `changes`.
    pub fn next(
        &mut self,
        texture: T,
        shape: Shape,
        parts: Parts,
        to: Use,
        changes: &mut Vec<Change<T>>,
    ) {
        let known = self.known.entry(texture).or_insert(Known {
            all: Some(Use::Read),
            each: Vec::new(),
        });
        let whole = shape.parts() == 1 || parts == Parts::all(shape);
        if let Some(from) = known.all {
            let apart = from.stands_apart(to);
            if whole {
                if apart {
                    changes.push(Change {
                        texture,
                        which: Which::All,
                        from,
                        to,
                    });
                    known.all = Some(to);
                }
                return;
            }
            if !apart {
                return;
            }
            // From here on the parts differ.
            known.each = self.spare.pop().unwrap_or_default();
            known.each.resize(shape.parts(), from);
            known.all = None;
        }
        for part in parts.of(shape) {
            let from = std::mem::replace(&mut known.each[part as usize], to);
            if from.stands_apart(to) {
                changes.push(Change {
                    texture,
                    which: Which::One(part),
                    from,
                    to,
                });
            }
        }
        if known.each.iter().all(|&u| u == to) {
            known.all = Some(to);
            let mut each = std::mem::take(&mut known.each);
            each.clear();
            self.spare.push(each);
        }
    }

    /// The engine says that what shaders wrote is to be seen by shaders that write the same: true
    /// if anything in this list may have been written so, and a barrier for all of it is due.
    pub fn written_again(&self) -> bool {
        self.known.values().any(|k| match k.all {
            Some(all) => all == Use::Written,
            None => k.each.contains(&Use::Written),
        })
    }

    /// The list ends: every texture goes back to being read by anybody, and nothing is known any
    /// more.
    pub fn end(&mut self, changes: &mut Vec<Change<T>>) {
        for (texture, mut known) in self.known.drain() {
            let mut back = |which, from: Use| {
                if from != Use::Read {
                    changes.push(Change {
                        texture,
                        which,
                        from,
                        to: Use::Read,
                    });
                }
            };
            match known.all {
                Some(from) => back(Which::All, from),
                None => {
                    for (part, &from) in known.each.iter().enumerate() {
                        back(Which::One(part as u32), from);
                    }
                    known.each.clear();
                    self.spare.push(known.each);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::random::{Random, rounds};

    const SHAPES: [Shape; 4] = [
        Shape::ONE,
        Shape {
            levels: 4,
            slices: 1,
            planes: 1,
        },
        Shape {
            levels: 3,
            slices: 2,
            planes: 1,
        },
        Shape {
            levels: 1,
            slices: 2,
            planes: 2,
        },
    ];

    /// The card: each part's layout, and whether a write to it is not seen yet by what comes next.
    struct Card {
        layout: Vec<Layout>,
        last: Vec<Use>,
    }

    impl Card {
        fn change(&mut self, change: &Change<usize>) {
            let parts = match change.which {
                Which::All => 0..self.layout.len(),
                Which::One(part) => part as usize..part as usize + 1,
            };
            for part in parts {
                assert_eq!(
                    self.layout[part],
                    change.from.layout(),
                    "the layout before: {change:?}"
                );
                assert_eq!(self.last[part], change.from, "what is over: {change:?}");
                self.layout[part] = change.to.layout();
                self.last[part] = change.to;
            }
        }

        fn does(&mut self, part: u32, next: Use) {
            let part = part as usize;
            assert_eq!(self.layout[part], next.layout(), "part {part} for {next:?}");
            // (The use before is the same one, or a barrier stands between.)
            assert_eq!(self.last[part], next, "part {part} for {next:?}");
        }
    }

    fn random_use(random: &mut Random) -> Use {
        [
            Use::Read,
            Use::CopyTo,
            Use::Written,
            Use::Target,
            Use::Depth,
            Use::DepthRead,
        ][random.index(6)]
    }

    fn random_parts(random: &mut Random, shape: Shape) -> Parts {
        if random.once_in(3) {
            return Parts::all(shape);
        }
        let mut some = |all: u16| {
            let first = random.below(u64::from(all)) as u16;
            (first, 1 + random.below(u64::from(all - first)) as u16)
        };
        let (level, levels) = some(shape.levels);
        let (slice, slices) = some(shape.slices);
        let (plane, planes) = some(u16::from(shape.planes));
        Parts {
            level,
            levels,
            slice,
            slices,
            plane: plane as u8,
            planes: planes as u8,
        }
    }

    /// Rule 4: lists recorded side by side run in an order nobody knew; at the beginning and the end
    /// of each every texture is common, and inside each everything done finds its layout, with a
    /// barrier behind the thing before.
    #[test]
    fn lists_in_any_order_find_every_texture_as_they_need_it() {
        rounds(300, |random| {
            enum Command {
                Change(Change<usize>),
                Does(usize, Parts, Use),
            }
            let mut lists = Vec::new();
            let mut uses = Uses::default();
            let mut changes = Vec::new();
            for _ in 0..5 {
                let mut list = Vec::new();
                for _ in 0..random.below(30) {
                    let texture = random.index(SHAPES.len());
                    let shape = SHAPES[texture];
                    let (parts, to) = (random_parts(random, shape), random_use(random));
                    uses.next(texture, shape, parts, to, &mut changes);
                    list.extend(changes.drain(..).map(Command::Change));
                    list.push(Command::Does(texture, parts, to));
                }
                uses.end(&mut changes);
                list.extend(changes.drain(..).map(Command::Change));
                lists.push(list);
            }
            let mut cards: Vec<Card> = SHAPES
                .iter()
                .map(|s| Card {
                    layout: vec![Layout::Common; s.parts()],
                    last: vec![Use::Read; s.parts()],
                })
                .collect();
            while !lists.is_empty() {
                for command in lists.swap_remove(random.index(lists.len())) {
                    match command {
                        Command::Change(change) => cards[change.texture].change(&change),
                        Command::Does(texture, parts, next) => {
                            for part in parts.of(SHAPES[texture]) {
                                cards[texture].does(part, next);
                            }
                        }
                    }
                }
                for card in &cards {
                    assert!(card.layout.iter().all(|&l| l == Layout::Common));
                    assert!(card.last.iter().all(|&u| u == Use::Read));
                }
            }
        });
    }

    #[test]
    fn what_is_done_twice_changes_nothing() {
        let (mut uses, mut changes) = (Uses::default(), Vec::new());
        let shape = SHAPES[1];
        let all = Parts::all(shape);
        for (to, due) in [
            (Use::Read, 0),
            (Use::Target, 1),
            (Use::Target, 0),
            (Use::CopyTo, 1),
            (Use::CopyTo, 1),
            (Use::Read, 1),
            (Use::Written, 1),
            (Use::Written, 0),
        ] {
            changes.clear();
            uses.next('t', shape, all, to, &mut changes);
            assert_eq!(changes.len(), due, "{to:?}");
        }
        assert!(uses.written_again());
        // One level read while the next is written: two parts, then all alike again.
        let level = |level| Parts {
            level,
            levels: 1,
            ..all
        };
        changes.clear();
        uses.next('t', shape, level(0), Use::Read, &mut changes);
        assert_eq!(changes[0].which, Which::One(0));
        for l in 1..4 {
            uses.next('t', shape, level(l), Use::Read, &mut changes);
        }
        assert_eq!((changes.len(), uses.known[&'t'].all), (4, Some(Use::Read)));
        changes.clear();
        uses.end(&mut changes);
        assert!(changes.is_empty() && !uses.written_again());
    }
}

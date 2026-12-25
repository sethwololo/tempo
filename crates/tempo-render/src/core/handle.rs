//! Names for things that come and go. The engine keeps copies of its records and never says that
//! one is old, and what is made next may lie at the same address: so a record of ours holds a
//! [`Handle`], which finds the thing it was made for or nothing (docs/notes/native-renderer.md,
//! rule 2).

use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use super::TitleAddress;

/// The name of one `T`. No other `T` ever has it.
pub struct Handle<T> {
    index: u32,
    generation: u32,
    of: PhantomData<fn() -> T>,
}

// (Written out: derived, they would ask the same of `T`.)
impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Handle<T> {}
impl<T> PartialEq for Handle<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.index, self.generation) == (other.index, other.generation)
    }
}
impl<T> Eq for Handle<T> {}
impl<T> Hash for Handle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (u64::from(self.generation) << 32 | u64::from(self.index)).hash(state);
    }
}
impl<T> fmt::Debug for Handle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}.{}", self.index, self.generation)
    }
}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

/// Things by their handles.
pub struct Slots<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Slots {
            slots: Vec::new(),
            free: Vec::new(),
        }
    }
}

impl<T> Slots<T> {
    pub fn insert(&mut self, value: T) -> Handle<T> {
        let index = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                value: None,
            });
            (self.slots.len() - 1) as u32
        });
        let slot = &mut self.slots[index as usize];
        slot.value = Some(value);
        Handle {
            index,
            generation: slot.generation,
            of: PhantomData,
        }
    }

    pub fn get(&self, handle: Handle<T>) -> Option<&T> {
        let slot = self.slots.get(handle.index as usize)?;
        (slot.generation == handle.generation)
            .then_some(slot.value.as_ref())
            .flatten()
    }

    pub fn remove(&mut self, handle: Handle<T>) -> Option<T> {
        let slot = self.slots.get_mut(handle.index as usize)?;
        if slot.generation != handle.generation {
            return None;
        }
        let value = slot.value.take()?;
        // (A slot that has been through all its numbers is not used again.)
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(handle.index);
        }
        Some(value)
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.value.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The engine's objects of one kind: by handle, for the records made of them, and by the address
/// the engine names them by.
pub struct Objects<T> {
    all: Slots<(TitleAddress, T)>,
    at: HashMap<TitleAddress, Handle<(TitleAddress, T)>>,
}

/// The name of one of [`Objects`].
pub type ObjectHandle<T> = Handle<(TitleAddress, T)>;

impl<T> Default for Objects<T> {
    fn default() -> Self {
        Objects {
            all: Slots::default(),
            at: HashMap::new(),
        }
    }
}

impl<T> Objects<T> {
    /// The engine made `value` at `address`. What was there before is gone, whether the engine said
    /// so or not, and is handed back.
    pub fn born(&mut self, address: TitleAddress, value: T) -> (ObjectHandle<T>, Option<T>) {
        let handle = self.all.insert((address, value));
        let before = self.at.insert(address, handle);
        let before = before.and_then(|old| self.all.remove(old));
        (handle, before.map(|(_, old)| old))
    }

    /// The object is gone. One the engine says so of late, when another lies at its address, takes
    /// nothing from that one.
    pub fn gone(&mut self, handle: ObjectHandle<T>) -> Option<T> {
        let (address, value) = self.all.remove(handle)?;
        if self.at.get(&address) == Some(&handle) {
            self.at.remove(&address);
        }
        Some(value)
    }

    pub fn get(&self, handle: ObjectHandle<T>) -> Option<&T> {
        self.all.get(handle).map(|(_, value)| value)
    }

    /// What lies at `address` now.
    pub fn at(&self, address: TitleAddress) -> Option<ObjectHandle<T>> {
        self.at.get(&address).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::random::rounds;

    /// Rule 2: whatever is made and goes, in whatever order the engine says so, a record finds the
    /// object it was made of or nothing.
    #[test]
    fn an_old_record_never_finds_a_new_object() {
        rounds(300, |random| {
            let mut objects: Objects<u32> = Objects::default();
            // Every record ever made: the handle, the object's own number, its address.
            let mut records = Vec::new();
            let mut living: HashMap<u64, u32> = HashMap::new();
            for number in 0..200u32 {
                if random.below(3) > 0 {
                    // (few addresses, so that they are used again)
                    let address = random.below(5) * 0x1_0000;
                    let (handle, before) = objects.born(TitleAddress(address), number);
                    assert_eq!(before, living.insert(address, number));
                    records.push((handle, number, address));
                } else if !records.is_empty() {
                    let (handle, number, address) = records[random.index(records.len())];
                    let lives = living.get(&address) == Some(&number);
                    assert_eq!(objects.gone(handle), lives.then_some(number));
                    if lives {
                        living.remove(&address);
                    }
                }
                for &(handle, number, address) in &records {
                    let lives = living.get(&address) == Some(&number);
                    assert_eq!(objects.get(handle), lives.then_some(&number));
                }
                for address in (0..5).map(|n| n * 0x1_0000) {
                    let there = objects.at(TitleAddress(address));
                    let there = there.and_then(|handle| objects.get(handle));
                    assert_eq!(there, living.get(&address));
                }
            }
        });
    }

    #[test]
    fn a_slot_out_of_numbers_is_not_used_again() {
        let mut slots = Slots::default();
        let first = slots.insert('a');
        slots.slots[0].generation = u32::MAX;
        let last = Handle {
            generation: u32::MAX,
            ..first
        };
        assert_eq!(slots.get(first), None);
        assert_eq!(slots.remove(last), Some('a'));
        let next = slots.insert('b');
        assert_eq!(next.index, 1);
        assert_eq!((slots.get(last), slots.len()), (None, 1));
    }
}

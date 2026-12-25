//! How many people, and how many cars, the title puts in its streets (the `crowd_density` and
//! `traffic_density` options). Five of its functions give the parts it multiplies its own numbers
//! by, each as a float in xmm0 (`tempo_game::hooks::Population`); a detour of each
//! (`apps/tempo/src/population.rs`) multiplies what it returns by one of the parts here.
//!
//! From vodka's `crates/larp-hle/src/population.rs` (skuza-oss/vodka, GPL-3.0-or-later, its
//! pull request #2563), where they were found and used first.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

const ONE: u32 = 1.0f32.to_bits();

/// What the detours multiply by, as a float's bits: the people around the player and at the
/// places that have them, the part of the title's people it wants at once (its room for them is
/// fixed, so never above 1), and the cars, driven and parked.
pub static PEOPLE: AtomicU32 = AtomicU32::new(ONE);
pub static PEOPLE_WANTED: AtomicU32 = AtomicU32::new(ONE);
pub static CARS: AtomicU32 = AtomicU32::new(ONE);

/// What was asked, and whether every detour of the people's and of the cars' is in place: half a
/// group's would thin out one kind of them alone.
struct Asked {
    people: f32,
    cars: f32,
    placed: Option<(bool, bool)>,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked {
    people: 1.0,
    cars: 1.0,
    placed: None,
});

impl Asked {
    /// The parts for the people, the people wanted at once and the cars.
    fn parts(&self) -> [f32; 3] {
        let (people, cars) = self.placed.unwrap_or((false, false));
        let people = if people { self.people } else { 1.0 };
        let cars = if cars { self.cars } else { 1.0 };
        [people, people.min(1.0), cars]
    }
}

fn change(f: impl FnOnce(&mut Asked)) {
    let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    f(&mut asked);
    for (part, to) in [&PEOPLE, &PEOPLE_WANTED, &CARS]
        .into_iter()
        .zip(asked.parts())
    {
        part.store(to.to_bits(), Ordering::Relaxed);
    }
}

/// `part` of the title's people from now on, 0 to 1.5.
pub(crate) fn ask_people(part: f64) {
    change(|a| a.people = part as f32);
}

/// `part` of the title's cars from now on, 0 to 1.5.
pub(crate) fn ask_cars(part: f64) {
    change(|a| a.cars = part as f32);
}

/// The part of the title's people its places have.
pub fn people() -> f32 {
    f32::from_bits(PEOPLE.load(Ordering::Relaxed))
}

/// Whether every detour of the people's, and every one of the cars', is in place. Told once,
/// before the title runs.
pub fn placed(people: bool, cars: bool) {
    change(|a| a.placed = Some((people, cars)));
}

/// Whether the people's, or the cars', option can do nothing in this run.
pub(crate) fn missing(cars: bool) -> bool {
    let placed = ASKED.lock().unwrap_or_else(PoisonError::into_inner).placed;
    placed.is_some_and(|(people, the_cars)| !if cars { the_cars } else { people })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_short_of_a_detour_stays_at_the_title_s_own() {
        let mut asked = Asked {
            people: 1.5,
            cars: 0.5,
            placed: None,
        };
        assert_eq!(asked.parts(), [1.0; 3], "nothing in place yet");
        asked.placed = Some((true, false));
        assert_eq!(asked.parts(), [1.5, 1.0, 1.0]);
        asked.people = 0.0;
        asked.placed = Some((true, true));
        assert_eq!(asked.parts(), [0.0, 0.0, 0.5]);
    }
}

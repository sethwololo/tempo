//! The detours of the title's five density getters (`tempo_game::hooks::Population`): each calls
//! the function as it was and multiplies the float it returns by a part of the player's
//! (`tempo_hle::population`).
//!
//! From vodka's `apps/larp/src/hooks.rs` (`population`; skuza-oss/vodka, GPL-3.0-or-later, its
//! pull request #2563).

use std::sync::atomic::AtomicUsize;

use tempo_game::hooks::{Function, Population};
use tempo_hle::population::{CARS, PEOPLE, PEOPLE_WANTED};

/// `$name`, in place of a function whose own code goes on at `$original`: what that returns in
/// xmm0 times the float `$part`. The flags are kept: these are leaves of a few instructions, and
/// the detour changes no register one of them does not.
macro_rules! getter {
    ($name:ident, $original:ident, $part:ident) => {
        static $original: AtomicUsize = AtomicUsize::new(0);

        #[unsafe(naked)]
        extern "C" fn $name() {
            core::arch::naked_asm!(
                "pushfq",
                "sub rsp, 0x20",
                "call qword ptr [rip + {original}]",
                "vmulss xmm0, xmm0, dword ptr [rip + {part}]",
                "add rsp, 0x20",
                "popfq",
                "ret",
                original = sym $original,
                part = sym $part,
            )
        }
    };
}

getter!(ped_desired_scale, PED_DESIRED_SCALE, PEOPLE_WANTED);
getter!(ped_density, PED_DENSITY, PEOPLE);
getter!(ped_scenario_density, PED_SCENARIO_DENSITY, PEOPLE);
getter!(vehicle_density, VEHICLE_DENSITY, CARS);
getter!(vehicle_parked_density, VEHICLE_PARKED_DENSITY, CARS);

/// Places the detours in the image at `base`, if it is a build we have them for. Call before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(p) = tempo_game::hooks::hooks(blake3_hex).and_then(|h| h.population) else {
        tracing::warn!(
            "hook: none for this build (population): people and traffic stay as they are"
        );
        tempo_hle::population::placed(false, false);
        return;
    };
    let Population {
        ped_desired_scale: desired,
        ped_density: people,
        ped_scenario_density: scenario,
        vehicle_density: driven,
        vehicle_parked_density: parked,
    } = p;
    let place = |name: &str, f: Function, hook: extern "C" fn(), original: &'static AtomicUsize| {
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, whose code
        // does not run yet; the entry's bytes are compared first. The hook calls the function
        // with the stack aligned and its shadow space, and passes on every register it got.
        let done = unsafe {
            tempo_loader::detour(
                base + f.rva,
                f.entry,
                f.rip_relative,
                hook as *const () as usize,
                original,
            )
        };
        match &done {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x}", f.rva),
            Err(e) => tracing::warn!("hook: {name} at title+{:#x} not placed: {e}", f.rva),
        }
        done.is_ok()
    };
    let the_people = place(
        "ped desired scale",
        desired,
        ped_desired_scale,
        &PED_DESIRED_SCALE,
    ) & place("ped density", people, ped_density, &PED_DENSITY)
        & place(
            "ped scenario density",
            scenario,
            ped_scenario_density,
            &PED_SCENARIO_DENSITY,
        );
    let the_cars = place("vehicle density", driven, vehicle_density, &VEHICLE_DENSITY)
        & place(
            "vehicle parked density",
            parked,
            vehicle_parked_density,
            &VEHICLE_PARKED_DENSITY,
        );
    tempo_hle::population::placed(the_people, the_cars);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// The getter as the title's leaves are: a float of its own in xmm0.
    extern "C" fn own() -> f32 {
        0.8
    }

    #[test]
    fn a_getter_returns_its_own_value_times_the_part() {
        VEHICLE_DENSITY.store(own as *const () as usize, Ordering::Release);
        // SAFETY: the hook returns what `own` does, a float in xmm0, by the same convention.
        let hooked: extern "C" fn() -> f32 =
            unsafe { std::mem::transmute(vehicle_density as extern "C" fn()) };
        assert_eq!(hooked(), 0.8);
        CARS.store(0.5f32.to_bits(), Ordering::Relaxed);
        assert_eq!(hooked(), 0.4);
        CARS.store(1.0f32.to_bits(), Ordering::Relaxed);
    }
}

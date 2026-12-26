//! The title's script functions, called as its own scripts call them: each takes the script
//! machine's call, whose arguments and results are cells of eight bytes
//! (`tempo_game::benchmark::ScriptFunctions`).
//!
//! After VIrage 0.7.3's `crates/virage/src/natives.rs` (GPL-3.0-or-later).

use tempo_game::benchmark::{Benchmark, ScriptFunctions, name_hash};

/// The script machine's call.
#[repr(C)]
struct Call {
    args: *mut u64,
    results: *mut u64,
    arg_count: u32,
    result_count: u32,
}

/// A script's reference to something of the world: two cells.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Entity([u64; 2]);

impl Entity {
    pub fn exists(self) -> bool {
        self.0 != [0, 0]
    }
}

/// The functions of the title mapped at `base`.
#[derive(Clone, Copy)]
pub struct Script {
    base: usize,
    table: &'static Benchmark,
}

/// The order the title's cameras turn in.
const ORDER: u64 = 2;

fn number(v: f32) -> u64 {
    u64::from(v.to_bits())
}

fn vector([x, y, z]: [f32; 3]) -> [u64; 2] {
    [number(x) | number(y) << 32, number(z)]
}

fn of_vector(cells: [u64; 4]) -> [f32; 3] {
    [cells[0], cells[0] >> 32, cells[1]].map(|c| f32::from_bits(c as u32))
}

impl Script {
    /// # Safety
    /// `table` is of the exact image mapped at `base`; the functions are called only on a thread
    /// that runs the title's scripts, right after one of them.
    pub unsafe fn new(base: usize, table: &'static Benchmark) -> Script {
        Script { base, table }
    }

    fn call(&self, function: impl Fn(&ScriptFunctions) -> usize, args: &[&[u64]]) -> [u64; 4] {
        let mut args = args.concat();
        let mut results = [0; 4];
        let mut call = Call {
            args: args.as_mut_ptr(),
            results: results.as_mut_ptr(),
            arg_count: args.len() as u32,
            result_count: 3,
        };
        let at = self.base + function(&self.table.calls);
        // SAFETY: the function at `at` takes this call ([`Script::new`]), whose cells outlive it.
        unsafe {
            let function: unsafe extern "C" fn(*mut Call) = std::mem::transmute(at);
            function(&mut call);
        }
        results
    }

    /// The script that would own what is made now, 0 for none: a camera needs one.
    pub fn owner(&self) -> u32 {
        let mut owner = 0u32;
        // SAFETY: the title's own question ([`Script::new`]), which writes one number.
        unsafe {
            let owner_of: unsafe extern "C" fn(*mut u32) -> u8 =
                std::mem::transmute(self.base + self.table.owner);
            owner_of(&mut owner);
        }
        owner
    }

    /// The player's character, once the player plays in a world that shows.
    pub fn player(&self) -> Option<Entity> {
        let playing = self.call(|c| c.player_is_playing, &[&[0]])[0] as u8 != 0;
        if !playing || !self.faded_in() {
            return None;
        }
        let [a, b, ..] = self.call(|c| c.player_ped, &[]);
        let ped = Entity([a, b]);
        // Early on it reads as playing at the world's origin: not in it yet.
        let [x, y, _] = ped.exists().then(|| self.position(ped))?;
        (x.is_finite() && y.is_finite() && x.abs() + y.abs() > 10.0).then_some(ped)
    }

    pub fn position(&self, entity: Entity) -> [f32; 3] {
        of_vector(self.call(|c| c.entity_position, &[&entity.0, &[1]]))
    }

    pub fn faded_in(&self) -> bool {
        self.call(|c| c.faded_in, &[])[0] as u8 != 0
    }

    pub fn teleport(&self, to: [f32; 3], heading: f32) {
        let player = self.call(|c| c.player_index, &[])[0] & 0xFFFF_FFFF;
        self.call(
            |c| c.teleport,
            &[&[player], &vector(to), &[number(heading), 0, 0, 0, 0, 0, 0]],
        );
    }

    pub fn freeze(&self, entity: Entity, frozen: bool) {
        self.call(|c| c.freeze_entity, &[&entity.0, &[frozen.into()]]);
    }

    pub fn show(&self, entity: Entity, visible: bool) {
        self.call(|c| c.show_entity, &[&entity.0, &[visible.into()]]);
    }

    /// A camera of ours, which the picture is drawn from: at `position`, turned `heading` and
    /// `pitch` radians, `view` degrees high. 0 where the title makes none.
    pub fn make_camera(&self, position: [f32; 3], heading: f32, pitch: f32, view: f32) -> u64 {
        let kind = u64::from(name_hash("DEFAULT_SCRIPTED_CAMERA"));
        let camera = self.call(
            |c| c.make_camera,
            &[
                &[kind],
                &vector(position),
                &vector([pitch, 0.0, heading]),
                &[number(view), 1, ORDER],
            ],
        )[0] & 0xFFFF_FFFF;
        if camera != 0 {
            self.call(|c| c.use_camera, &[&[camera, 1]]);
            self.call(|c| c.draw_from_script_camera, &[&[1, 0, 0, 1, 0, 0]]);
        }
        camera
    }

    pub fn place_camera(&self, camera: u64, position: [f32; 3], heading: f32, pitch: f32) {
        self.call(|c| c.move_camera, &[&[camera], &vector(position), &[0]]);
        self.call(
            |c| c.turn_camera,
            &[&[camera], &vector([pitch, 0.0, heading]), &[ORDER, 0]],
        );
    }

    /// Whether the title still has `camera`: it goes with the script that owned it.
    pub fn camera_exists(&self, camera: u64) -> bool {
        // SAFETY: the title's own look-up ([`Script::new`]), which reads its table of cameras.
        unsafe {
            let camera_of: unsafe extern "C" fn(u32) -> usize =
                std::mem::transmute(self.base + self.table.camera);
            camera_of(camera as u32) != 0
        }
    }

    pub fn camera_drawn_at(&self) -> [f32; 3] {
        of_vector(self.call(|c| c.camera_drawn_at, &[]))
    }

    /// The world is loaded around `position`, which moves at `velocity`.
    pub fn focus(&self, position: [f32; 3], velocity: [f32; 3]) {
        self.call(|c| c.focus, &[&vector(position), &vector(velocity)]);
    }

    pub fn hour(&self) -> i32 {
        self.call(|c| c.hour, &[])[0] as i32
    }

    pub fn set_hour(&self, hour: i32) {
        self.call(|c| c.set_time, &[&[hour as u64, 0, 0, 0]]);
    }

    pub fn set_weather(&self, name: &str) {
        let weather = u64::from(name_hash(name));
        self.call(|c| c.set_weather, &[&[weather, 1, 1, 0, number(0.0), 0, 1]]);
    }

    /// How full the streets' puddles are, 0 to 1; without it, as the rain left them.
    pub fn set_puddles(&self, level: Option<f32>) {
        match level {
            Some(level) => self.call(|c| c.set_puddles, &[&[number(level)]]),
            None => self.call(|c| c.clear_puddles, &[]),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_is_two_cells_there_and_back() {
        let v = [-1782.7, -1913.0, 5.5];
        let [a, b] = vector(v);
        assert_eq!(of_vector([a, b, 0, 0]), v);
        assert_eq!(b, u64::from(5.5f32.to_bits()));
    }
}

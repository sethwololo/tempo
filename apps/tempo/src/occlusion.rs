//! The title's software occlusion with 512-bit vectors, on the processors that have them.
//!
//! Each frame the title draws some thousand simple occluder meshes into a small depth buffer on the
//! processor, and leaves out of the frame the objects it finds hidden there. Its functions work four
//! and eight numbers at a time; ours ([`raster`]) sixteen, and give the same bits, so what is left
//! out is the same. A processor without AVX-512 keeps the title's. What they do and what they cost:
//! `docs/notes/occlusion.md`.
//!
//! `TEMPO_OCCLUSION=0` keeps the title's functions. The switch is read at each call, so `TEMPO_AB`
//! can alternate it: a call may be anyone's, whoever made the others of the frame.

mod raster;
#[cfg(test)]
mod reference;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use tempo_game::hooks::Occlusion;

type Mesh = unsafe extern "win64" fn(*mut u8, *const [f32; 4], *const u8, i32, i32, u8);
type Small = unsafe extern "win64" fn(*const u16, u32, *const u8, *mut f32, *const [f32; 4]);
type Large = unsafe extern "win64" fn(*const u16, i32, *const u8, *mut f32, *const [f32; 4]);

/// The title's own functions: mesh, small triangles, large ones.
static TITLE: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

fn ours() -> bool {
    tempo_switch::flag!("TEMPO_OCCLUSION", on)
}

unsafe extern "win64" fn mesh(
    graph: *mut u8,
    vertices: *const [f32; 4],
    indices: *const u8,
    index_count: i32,
    vertex_count: i32,
    clip: u8,
) {
    // SAFETY: the title's call as it was made, to its own function or to the one that does the same.
    unsafe {
        let function: Mesh = if ours() {
            raster::mesh
        } else {
            std::mem::transmute::<usize, Mesh>(TITLE[0].load(Relaxed))
        };
        function(graph, vertices, indices, index_count, vertex_count, clip);
    }
}

unsafe extern "win64" fn small(
    list: *const u16,
    count: u32,
    records: *const u8,
    depth: *mut f32,
    origin: *const [f32; 4],
) {
    // SAFETY: as in [`mesh`].
    unsafe {
        let function: Small = if ours() {
            raster::raster_small
        } else {
            std::mem::transmute::<usize, Small>(TITLE[1].load(Relaxed))
        };
        function(list, count, records, depth, origin);
    }
}

unsafe extern "win64" fn large(
    list: *const u16,
    count: i32,
    records: *const u8,
    depth: *mut f32,
    origin: *const [f32; 4],
) {
    // SAFETY: as in [`mesh`].
    unsafe {
        let function: Large = if ours() {
            raster::raster_large
        } else {
            std::mem::transmute::<usize, Large>(TITLE[2].load(Relaxed))
        };
        function(list, count, records, depth, origin);
    }
}

pub fn install(blake3_hex: &str, base: usize) {
    if !raster::supported() {
        tracing::info!("hook: the title's occlusion stays its own: no AVX-512 here");
        return;
    }
    let Some(o) = tempo_game::hooks::hooks(blake3_hex).and_then(|h| h.occlusion) else {
        tracing::warn!("hook: none for this build (occlusion): the title's own is kept");
        return;
    };
    match place(&o, base) {
        Ok(()) => tracing::info!("hook: the title's occlusion with 512-bit vectors"),
        Err(e) => {
            tracing::warn!("hook: the title's occlusion: {e}; where not placed, its own is kept");
        }
    }
}

fn place(o: &Occlusion, base: usize) -> Result<(), tempo_loader::DetourError> {
    // SAFETY: the title's functions of this exact image (its hash), mapped at `base`, with the
    // signature [`raster::Cut`].
    raster::set_cutters(
        o.cutters
            .map(|rva| unsafe { std::mem::transmute::<usize, raster::Cut>(base + rva) }),
    );
    let hooks = [
        (&o.mesh, mesh as *const () as usize),
        (&o.small, small as *const () as usize),
        (&o.large, large as *const () as usize),
    ];
    for ((function, hook), title) in hooks.into_iter().zip(&TITLE) {
        // SAFETY: as above, and no title code runs yet; the hook takes and does what the function
        // does.
        unsafe {
            tempo_loader::detour(
                base + function.rva,
                function.entry,
                function.rip_relative,
                hook,
                title,
            )?;
        }
    }
    Ok(())
}

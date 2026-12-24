//! Barriers on a compute list (`crate::queues::compute_lists`): the stages,
//! accesses and layouts only a graphics queue has go, as D3D12 refuses the
//! list that names one (it does not close, or the device is lost). What a
//! compute queue may name is the enhanced barriers specification's:
//! <https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html>
//! ("Command Queue Layout Compatibility", "Access Bits Barrier Sync
//! Compatibility").
//!
//! From vodka `crates/larp-gpu/src/barriers.rs` (`compute_sync`,
//! `compute_global_side`, `compute_layout`, `compute_texture_side`; its
//! issue #206), as CoinTosser carries it.

use super::*;

/// The syncs a compute queue has.
const SYNCS: u32 = SYNC_ALL
    | SYNC_COMPUTE_SHADING
    | SYNC_RAYTRACING
    | SYNC_COPY
    | SYNC_EXECUTE_INDIRECT
    | SYNC_ALL_SHADING
    | SYNC_NON_PIXEL_SHADING
    | SYNC_POSTBUILD
    | SYNC_CLEAR_UAV
    | SYNC_BUILD_RTAS
    | SYNC_COPY_RTAS
    | SYNC_SPLIT;
const SYNC_NON_PIXEL_SHADING: u32 = 0x2000;
/// EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO.
const SYNC_POSTBUILD: u32 = 0x4000;

/// The accesses a compute queue has.
const ACCESSES: u32 = ACCESS_CONSTANT_BUFFER
    | ACCESS_UNORDERED_ACCESS
    | ACCESS_SHADER_RESOURCE
    | ACCESS_INDIRECT_ARGUMENT
    | ACCESS_COPY_DEST
    | ACCESS_COPY_SOURCE
    | ACCESS_RTAS_READ
    | ACCESS_RTAS_WRITE;

/// `sync` of what a compute queue has; a stage it has not stands for its
/// compute shaders.
fn sync_of(sync: u32) -> u32 {
    let kept = sync & SYNCS;
    if kept & SYNC_ALL != 0 {
        SYNC_ALL
    } else if sync & !SYNCS != 0 {
        kept | SYNC_COMPUTE_SHADING
    } else {
        kept
    }
}

/// One side of a global barrier. An access of the graphics stages alone
/// goes with its sync: nothing of it is on the queue (and no access left,
/// COMMON, would be every access).
fn global_side(sync: u32, access: u32) -> (u32, u32) {
    let sync = sync_of(sync);
    if sync == SYNC_NONE || access == ACCESS_NO_ACCESS {
        return (sync, ACCESS_NO_ACCESS);
    }
    match access & ACCESSES {
        _ if access == ACCESS_COMMON => (sync, ACCESS_COMMON),
        0 => (SYNC_NONE, ACCESS_NO_ACCESS),
        kept => (sync, kept),
    }
}

/// A global barrier as a compute list takes it.
pub(super) fn global(b: &Global) -> Global {
    let [before, after] = [0, 1].map(|i| global_side(b.sync[i], b.access[i]));
    Global {
        sync: [before.0, after.0],
        access: [before.1, after.1],
    }
}

/// A buffer barrier as a compute list takes it.
pub(super) fn buffer(b: &Buffer) -> Buffer {
    let [before, after] = [0, 1].map(|i| global_side(b.sync[i], b.access[i]));
    Buffer {
        sync: [before.0, after.0],
        access: [before.1, after.1],
        ..*b
    }
}

/// `layout` on a compute queue: the direct queue's own as the compute
/// queue's in the same place, those of the graphics stages COMMON.
fn layout_of(layout: u32) -> u32 {
    match layout {
        LAYOUT_UNDEFINED
        | LAYOUT_COMMON
        | LAYOUT_GENERIC_READ
        | LAYOUT_UNORDERED_ACCESS
        | LAYOUT_SHADER_RESOURCE
        | LAYOUT_COPY_SOURCE
        | LAYOUT_COPY_DEST
        | 24..=29 => layout,
        // DIRECT_QUEUE_* (18 to 23) to COMPUTE_QUEUE_*.
        18..=23 => layout + 6,
        _ => LAYOUT_COMMON,
    }
}

/// The accesses a compute queue has in `layout` ([`layout_of`]'s).
fn accesses_in(layout: u32) -> u32 {
    const COMMON: u32 = ACCESS_SHADER_RESOURCE | ACCESS_COPY_DEST | ACCESS_COPY_SOURCE;
    match layout {
        LAYOUT_COMMON => COMMON,
        24 => COMMON | ACCESS_UNORDERED_ACCESS,
        LAYOUT_GENERIC_READ | 25 => ACCESS_SHADER_RESOURCE | ACCESS_COPY_SOURCE,
        LAYOUT_UNORDERED_ACCESS | 26 => ACCESS_UNORDERED_ACCESS,
        LAYOUT_SHADER_RESOURCE | 27 => ACCESS_SHADER_RESOURCE,
        LAYOUT_COPY_SOURCE | 28 => ACCESS_COPY_SOURCE,
        LAYOUT_COPY_DEST | 29 => ACCESS_COPY_DEST,
        _ => 0,
    }
}

/// One side of a texture barrier.
fn texture_side(sync: u32, access: u32, layout: u32) -> (u32, u32, u32) {
    let layout = layout_of(layout);
    if layout == LAYOUT_UNDEFINED {
        return (SYNC_NONE, ACCESS_NO_ACCESS, layout);
    }
    let mut sync = sync_of(sync);
    if sync == SYNC_NONE || access == ACCESS_NO_ACCESS {
        return (sync, ACCESS_NO_ACCESS, layout);
    }
    let common = matches!(layout, LAYOUT_COMMON | 24);
    let kept = match access {
        ACCESS_COMMON if common => return (sync, ACCESS_COMMON, layout),
        // (Every access of the layout: COMMON goes with a common layout only.)
        ACCESS_COMMON => accesses_in(layout),
        _ => access & accesses_in(layout),
    };
    if kept == 0 {
        return if common {
            (sync, ACCESS_COMMON, layout)
        } else {
            (SYNC_NONE, ACCESS_NO_ACCESS, layout)
        };
    }
    // An access goes with a sync that may do it.
    if sync & (SYNC_ALL | SYNC_SPLIT) == 0 {
        const SHADING: u32 = SYNC_COMPUTE_SHADING | SYNC_ALL_SHADING | SYNC_RAYTRACING;
        if kept & (ACCESS_COPY_SOURCE | ACCESS_COPY_DEST) != 0 {
            sync |= SYNC_COPY;
        }
        if (kept & ACCESS_SHADER_RESOURCE != 0 && sync & (SHADING | SYNC_BUILD_RTAS) == 0)
            || (kept & ACCESS_UNORDERED_ACCESS != 0 && sync & (SHADING | SYNC_CLEAR_UAV) == 0)
        {
            sync |= SYNC_COMPUTE_SHADING;
        }
    }
    (sync, kept, layout)
}

/// A texture barrier as a compute list takes it.
pub(super) fn texture(b: &Texture) -> Texture {
    let [before, after] = [0, 1].map(|i| texture_side(b.sync[i], b.access[i], b.layout[i]));
    Texture {
        sync: [before.0, after.0],
        access: [before.1, after.1],
        layout: [before.2, after.2],
        ..*b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(sync: [u32; 2], access: [u32; 2], layout: [u32; 2]) -> ([u32; 2], [u32; 2], [u32; 2]) {
        let t = texture(&Texture {
            sync,
            access,
            layout,
            resource: std::ptr::null_mut(),
            sub: WHOLE,
            flags: 0,
        });
        (t.sync, t.access, t.layout)
    }

    #[test]
    fn what_only_graphics_has_does_not_become_every_access() {
        let g = global(&Global {
            sync: [SYNC_RENDER_TARGET, SYNC_COMPUTE_SHADING],
            access: [ACCESS_RENDER_TARGET, ACCESS_SHADER_RESOURCE],
        });
        assert_eq!(g.sync, [SYNC_NONE, SYNC_COMPUTE_SHADING]);
        assert_eq!(g.access, [ACCESS_NO_ACCESS, ACCESS_SHADER_RESOURCE]);
        // The depth read of a generic read: no access is left there, and
        // COMMON does not go with the layout.
        assert_eq!(
            moved(
                [SYNC_DEPTH_STENCIL, SYNC_COMPUTE_SHADING],
                [ACCESS_DEPTH_STENCIL_READ, ACCESS_UNORDERED_ACCESS],
                [LAYOUT_GENERIC_READ, LAYOUT_UNORDERED_ACCESS],
            ),
            (
                [SYNC_NONE, SYNC_COMPUTE_SHADING],
                [ACCESS_NO_ACCESS, ACCESS_UNORDERED_ACCESS],
                [LAYOUT_GENERIC_READ, LAYOUT_UNORDERED_ACCESS],
            )
        );
    }

    #[test]
    fn the_full_wait_stays_whole() {
        assert_eq!(global(&FULL), FULL);
    }

    #[test]
    fn undefined_has_no_access_and_the_direct_queue_s_layouts_become_the_compute_queue_s() {
        assert_eq!(
            moved(
                [SYNC_ALL, SYNC_COMPUTE_SHADING],
                [ACCESS_COMMON, ACCESS_UNORDERED_ACCESS],
                [LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS],
            ),
            (
                [SYNC_NONE, SYNC_COMPUTE_SHADING],
                [ACCESS_NO_ACCESS, ACCESS_UNORDERED_ACCESS],
                [LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS],
            )
        );
        assert_eq!(
            moved(
                [SYNC_PIXEL_SHADING, SYNC_COPY],
                [
                    ACCESS_DEPTH_STENCIL_READ | ACCESS_SHADER_RESOURCE,
                    ACCESS_COPY_DEST
                ],
                [LAYOUT_DIRECT_GENERIC_READ, LAYOUT_COPY_DEST],
            ),
            (
                [SYNC_COMPUTE_SHADING, SYNC_COPY],
                [ACCESS_SHADER_RESOURCE, ACCESS_COPY_DEST],
                [25, LAYOUT_COPY_DEST],
            )
        );
    }

    #[test]
    fn the_layouts_are_the_sdk_s() {
        use windows::Win32::Graphics::Direct3D12::*;
        for (direct, compute) in [
            (
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON,
                D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COMMON,
            ),
            (
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ,
                D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_GENERIC_READ,
            ),
            (
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_UNORDERED_ACCESS,
                D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_UNORDERED_ACCESS,
            ),
            (
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_SHADER_RESOURCE,
                D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_SHADER_RESOURCE,
            ),
            (
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_SOURCE,
                D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_SOURCE,
            ),
            (
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_DEST,
                D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_DEST,
            ),
        ] {
            assert_eq!(layout_of(direct.0 as u32), compute.0 as u32);
            assert_eq!(layout_of(compute.0 as u32), compute.0 as u32);
            assert_ne!(accesses_in(compute.0 as u32), 0);
        }
        for layout in [
            LAYOUT_RENDER_TARGET,
            LAYOUT_DEPTH_STENCIL_WRITE,
            LAYOUT_RESOLVE_DEST,
        ] {
            assert_eq!(layout_of(layout), LAYOUT_COMMON);
        }
    }
}

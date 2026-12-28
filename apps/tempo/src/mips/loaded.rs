//! Loaded textures, those that come inside a resource: the title places them itself, under a handle of
//! the layer's in the place of their memory (`tempo_gpu::mips::hand_out_loaded`), and its code that
//! reads their texels on the processor reads a copy.
//!
//! The copy has the bytes as the title placed them, tiled, so that the title's own layout objects
//! say where a texel is. It is made the first time the title asks where the texture's memory is, and
//! goes with the texture.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Once, PoisonError, RwLock};

use super::layer;
use super::title::*;

/// What the hooks here stand before, to be called for the functions as they were.
pub(super) static RELEASE: AtomicUsize = AtomicUsize::new(0);
pub(super) static ADDRESS_OF: AtomicUsize = AtomicUsize::new(0);
pub(super) static NEW_ITEM: AtomicUsize = AtomicUsize::new(0);

/// The copies, by the texture's handle.
static COPIES: LazyLock<RwLock<HashMap<u64, Box<[u8]>>>> = LazyLock::new(Default::default);

/// At the title's call that makes the resource of a texture it is placing: a handle takes the place
/// of the memory, which has the texture's bytes whole at this moment.
pub(super) extern "system" fn create_resource(texture: u64, placement: u64) -> u64 {
    let t = at();
    let (object, place) = (texture as usize, placement as usize);
    // SAFETY: the title's texture, and its block with the memory and its size.
    let (bind, memory, size) = unsafe {
        (
            get::<u16>(object + 0xE),
            get::<u64>(place + 0x10),
            get::<u64>(place + 0x18),
        )
    };
    if memory == 0 || layer::is_handle(memory) {
        // Seen of no texture yet. Placed as the title says, with no bytes of the layer's.
        static SAID: Once = Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                "mips: texture {texture:#x} is placed at {memory:#x}: no handle is given"
            );
        });
        // SAFETY: the function the title calls here, with its arguments.
        return unsafe { call2(t.called(&t.m.create_loaded), texture, placement) };
    }
    let handle = layer::hand_out_loaded(&layer::Loaded {
        texture: object,
        desc: t.d3d_desc(object + 0x38, bind),
        memory: memory as usize,
        size,
    });
    // SAFETY: as above, the block being the caller's, which does not read it again; then the function
    // the title calls here, with its arguments.
    let made = unsafe {
        put(place + 0x10, handle);
        call2(t.called(&t.m.create_loaded), texture, placement)
    };
    layer::field_names(handle, super::title::memory(texture) == handle);
    made
}

/// Before the title's release of a texture's resource and memory.
pub(super) extern "system" fn release(texture: u64) -> u64 {
    let handle = memory(texture);
    // SAFETY: the function as it was.
    let r = unsafe { call1(RELEASE.load(Ordering::Relaxed), texture) };
    if layer::is_handle(handle) {
        layer::field_names(handle, false);
        let copy = COPIES
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&handle);
        if let Some(copy) = copy
            && in_a_view(copy.as_ptr() as usize)
        {
            // A view the title filled still names it.
            std::mem::forget(copy);
        }
    }
    r
}

/// Whether one of the title's views for its processor's samplers has its texels at `address`.
fn in_a_view(address: usize) -> bool {
    let t = at();
    // SAFETY: the title's views.
    t.m.cpu_views
        .iter()
        .any(|&view| unsafe { get::<usize>(t.of(view) + 8) } == address)
}

/// Where the bytes of the loaded texture under `handle` can be read, as the title placed them: 0 for
/// one the title made a resource object of, as its lists may have changed it (the layer says so).
/// None for a handle of another kind.
fn copy(handle: u64) -> Option<usize> {
    if let Some(copy) = COPIES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&handle)
    {
        return Some(copy.as_ptr() as usize);
    }
    if !layer::is_loaded(handle) {
        return None;
    }
    let Some(bytes) = layer::memory_start(handle, usize::MAX) else {
        return Some(0);
    };
    let mut copies = COPIES.write().unwrap_or_else(PoisonError::into_inner);
    Some(copies.entry(handle).or_insert(bytes.into()).as_ptr() as usize)
}

/// After the title's answer to where the processor reads a texture's memory: 0, with which its readers
/// leave a texture alone, for a loaded texture with no copy to be had.
pub(super) extern "system" fn address_of(memory: u64, resource: u64) -> u64 {
    // SAFETY: the function as it was, with its arguments.
    let address = unsafe { call2(ADDRESS_OF.load(Ordering::Relaxed), memory, resource) };
    match layer::is_handle(address).then(|| copy(address)).flatten() {
        Some(copy) => copy as u64,
        None => address,
    }
}

/// After the title makes an item that reads a texture's texels: it took the address from the texture.
pub(super) extern "system" fn new_item(texture: u64, plane: u64, level: u64) -> u64 {
    // SAFETY: the function as it was, with its arguments; the item it made.
    unsafe {
        let item = call3(NEW_ITEM.load(Ordering::Relaxed), texture, plane, level);
        if item != 0 {
            let texels = item as usize + 0x18;
            let handle = get::<u64>(texels);
            if layer::is_handle(handle)
                && let Some(copy) = copy(handle)
            {
                assert!(
                    copy != 0,
                    "mips: the title reads texture {texture:#x}, which has no bytes to be had"
                );
                put(texels, copy);
            }
        }
        item
    }
}

/// What [`drawable`] answers: as much of a drawable as the title's reader of rows looks at.
#[derive(Default)]
struct StandIn {
    drawable: [usize; 3],
    group: [usize; 7],
    textures: [usize; 2],
    texture: [u64; 8],
    bytes: Vec<u8>,
}

/// At the title's reader of the rows of numbers that an artist's tool kept in a texture, where it asks
/// for the drawable that has the texture. It reads the rows itself where the texture's memory field
/// says: where that is a handle, it is given a drawable with that one texture, whose field has the
/// bytes' address.
pub(super) extern "system" fn drawable(archetype: u64) -> u64 {
    thread_local! {
        static GIVEN: RefCell<StandIn> = RefCell::default();
    }
    let t = at();
    // SAFETY: the function the title calls here, with its argument.
    let drawable = unsafe { call1(t.called(&t.m.rows_drawable), archetype) };
    let Some((texture, width)) = (drawable != 0)
        .then(|| rows_texture(t, drawable as usize))
        .flatten()
    else {
        return drawable;
    };
    let handle = memory(texture as u64);
    if !(layer::is_handle(handle) && layer::is_loaded(handle)) {
        return drawable;
    }
    let len = layer::rows_bytes(width);
    let Some(mut bytes) = layer::memory_start(handle, len) else {
        panic!("mips: the rows in texture {texture:#x} have no bytes to be had");
    };
    bytes.resize(len, 0);
    GIVEN.with_borrow_mut(|s| {
        s.bytes = bytes;
        // SAFETY: the title's texture.
        s.texture = unsafe { get(texture) };
        s.texture[3] = s.bytes.as_ptr() as u64;
        s.textures = [&raw const s.texture as usize, 0];
        s.group[6] = &raw const s.textures as usize;
        s.drawable[2] = &raw const s.group as usize;
        &raw const s.drawable as u64
    })
}

/// The texture the title's reader of rows takes of a drawable's, and its width: the first with memory
/// and a view of its own that is wide enough for a row.
fn rows_texture(t: &At, drawable: usize) -> Option<(usize, u32)> {
    // SAFETY: the title's drawable, its list of textures (a pointer with low bits of its own, ended by
    // 0) and the view that stands in for a missing texture's.
    unsafe {
        let list = get::<usize>(get::<usize>(drawable + 0x10) + 0x30) & !7;
        if list == 0 {
            return None;
        }
        let none = get::<usize>(t.of(t.m.default_view));
        (0..)
            .map(|i| get::<usize>(list + 8 * i))
            .take_while(|&texture| texture != 0)
            .map(|texture| (texture, u32::from(get::<u16>(texture + 0x38))))
            .find(|&(texture, width)| {
                get::<usize>(texture + 0x28) != none
                    && get::<u64>(texture + 0x18) != 0
                    && width >> (8 - (width & 7)) != 0
            })
    }
}

/// At the title's call that makes the item for the one streamed texture it reads itself: 0, for which
/// it asks again later, until the layer has the texture's finest level; then the title's item over a
/// plain image of it.
pub(super) extern "system" fn new_streamed_item(texture: u64) -> u64 {
    let t = at();
    if texture == 0 {
        return 0;
    }
    let Some(image) = layer::cpu_image(memory(texture)) else {
        return 0;
    };
    // SAFETY: the function the title calls here; its item and the item's layout object; memory of the
    // title's own, which the item then frees.
    unsafe {
        let item = call1(t.called(&t.m.streamed_item), texture);
        if item == 0 {
            return 0;
        }
        let i = item as usize;
        let layout = get::<usize>(i + 0x38);
        let (row, rows) = (get::<u32>(layout + 0x20), get::<u32>(layout + 0x28));
        assert!(
            (row, rows) == (image.row_bytes, image.rows),
            "mips: the image of texture {texture:#x} has {} rows of {} bytes, its item reads {rows} of {row}",
            image.rows,
            image.row_bytes
        );
        let texels = call1(t.of(t.m.new16), image.bytes.len() as u64);
        assert!(
            texels != 0,
            "mips: no memory for the image of texture {texture:#x}"
        );
        std::ptr::copy_nonoverlapping(image.bytes.as_ptr(), texels as *mut u8, image.bytes.len());
        put(i + 0x18, texels);
        put(i + 0x24, image.bytes.len() as u32);
        // The texels are the item's own, and a plain image.
        put(i + 0x49, [1u8, 1]);
        item
    }
}

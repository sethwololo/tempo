//! The renderer's own functions in the engine's place (`TEMPO_NATIVE=1`,
//! docs/notes/native-renderer.md): so far, the one that binds a draw's arguments.
//!
//! The engine's writes a table of views into memory for each draw and has the console's list bind
//! it. Ours reads what the engine's context has bound (`tempo_render::engine`) and hands it to the
//! list's notes as the host wants it (`tempo_gpu::native`): no table is written, and none read
//! back. A draw that wants more than that is left to the engine's own function.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use tempo_gpu::native::{self, Answer, Table};
use tempo_render::engine::bindings::{Bindings, Line, Shows};
use tempo_render::engine::block::Block;
use tempo_render::engine::calls::Engine;
use tempo_render::engine::context::{Context, Pipe, bits};
use tempo_render::engine::functions::{BUILD, DRAW_ARGUMENTS};

/// The engine's own function.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENGINE: OnceLock<Engine> = OnceLock::new();

/// Puts ours in place in the image at `base`, where `TEMPO_NATIVE` asks for it (or `TEMPO_AB`
/// alternates it). Another build keeps the layer whole. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let alternated = std::env::var("TEMPO_AB").is_ok_and(|v| v.contains("TEMPO_NATIVE"));
    if !native::on() && !alternated {
        return;
    }
    if blake3_hex != BUILD {
        tracing::warn!("native recording: not for this build of the title; the layer draws");
        return;
    }
    // SAFETY: the image is of that build and stays mapped.
    let engine = unsafe { Engine::of_image(base) };
    if ENGINE.set(engine).is_err() {
        return;
    }
    let f = &DRAW_ARGUMENTS;
    // SAFETY: the function of this build, whose first bytes are compared; no title code runs yet.
    let placed = unsafe {
        let hook = draw_arguments as *const () as usize;
        tempo_loader::detour(base + f.rva as usize, f.entry, &[], hook, &ORIGINAL)
    };
    match placed {
        Ok(()) => tracing::info!("native recording: draws' arguments are ours (TEMPO_NATIVE=1)"),
        Err(e) => tracing::warn!(
            "native recording: title+{:#x} not placed: {e}; the layer draws",
            f.rva
        ),
    }
}

/// In place of the engine's function for a draw's arguments, `fn(context, raised bits)`.
extern "system" fn draw_arguments(context: usize, raised: u64) {
    let again = match ENGINE.get() {
        // SAFETY: the engine calls this with a context of its own, on the thread that records there.
        Some(engine) => match unsafe { arguments(engine, Context::new(context), raised) } {
            Answer::Done => return,
            Answer::Engine { all } => all,
        },
        None => false,
    };
    let tables = (0..native::TABLES).fold(0, |all, i| all | bits::table(i));
    // SAFETY: the function as it was, with its own arguments.
    let original: extern "system" fn(usize, u64) =
        unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    original(context, raised | if again { tables } else { 0 });
}

/// # Safety
/// As [`Context::new`]; `engine` is that of the context's image.
unsafe fn arguments(engine: &Engine, context: Context, raised: u64) -> Answer {
    let left = Answer::Engine { all: false };
    let Some(bindings) = Bindings::of(context, Pipe::Draws) else {
        return left;
    };
    // SAFETY: the caller's.
    let list = unsafe { Block::of(context, false).open_list(engine) };
    if list == 0 {
        return left;
    }
    let mut tables = [Table::default(); native::TABLES];
    let mut changed = 0;
    for (i, layout, param) in bindings.tables() {
        let ready = match bindings.ready(i) {
            0 => 0,
            table => engine.ready_records(table),
        };
        tables[i] = Table {
            param,
            layout: layout.address() as u64,
            ready,
        };
        changed |= u32::from(Bindings::table_raised(raised, i)) << i;
    }
    let record = |shows, word| {
        let shows = match shows {
            native::Shows::Read => Shows::Read,
            native::Shows::Written => Shows::Written,
            native::Shows::Constants => Shows::Constants,
        };
        // SAFETY: the caller's.
        unsafe { bindings.record(engine, shows, Line::of(word)) }
    };
    let quads = context.quad_mask() != u64::MAX;
    let pipeline = context.pipeline_set();
    let answer = native::draw(list, pipeline, &tables, changed, quads, record);
    if answer != Answer::Done {
        return answer;
    }
    // (In the engine's order: views that are read, those written, constants.)
    for (raised, written) in [
        (Bindings::read_raised(raised), false),
        (Bindings::written_raised(raised), true),
    ] {
        if raised {
            for (param, address) in bindings.root_views(written) {
                native::view(list, false, param, address, written);
            }
        }
    }
    let constants = bindings.constants;
    if Bindings::constants_raised(raised) && constants.count != 0 {
        let mut values = [0u32; u8::MAX as usize];
        let values = &mut values[..usize::from(constants.count)];
        bindings.constants_into(values);
        native::constants(list, false, constants.first, values);
    }
    answer
}

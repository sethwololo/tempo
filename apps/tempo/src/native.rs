//! The renderer's own functions in the engine's place (the `native_renderer` option,
//! docs/notes/native-renderer.md): so far, those that bind a draw's or a dispatch's arguments.
//!
//! The engine's write each table of views into memory and have the console's list bind it. Ours
//! read what the engine's context has bound (`tempo_render::engine`) and hand it to the list's
//! notes as the host wants it (`tempo_gpu::native`): no table is written, and none read back. Work
//! that wants more than that is left to the engine's own function, and so is all of it where the
//! option is off: that function binds a root view by its address alone, so the layer is told the
//! view's size beside it, which the context has (`tempo_gpu::rootsize`).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use tempo_gpu::native::{self, Answer, Table, Work, check};
use tempo_gpu::rootsize;
use tempo_render::engine::bindings::{self, Bindings, Line, Shows};
use tempo_render::engine::block::Block;
use tempo_render::engine::calls::Engine;
use tempo_render::engine::context::{Context, Pipe, bits};
use tempo_render::engine::functions::{BUILD, DISPATCH_ARGUMENTS, DRAW_ARGUMENTS};

/// The engine's own functions: for draws, for dispatches between them, for a compute queue's.
static ORIGINALS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static ENGINE: OnceLock<Engine> = OnceLock::new();

/// Puts ours in place in the image at `base`. Where the option is off, ours leave each call to the
/// engine's (which card draws is not known yet). Another build keeps the layer whole. Call before
/// the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        tracing::warn!("native recording: not for this build of the title; the layer draws");
        return;
    }
    // SAFETY: the image is of that build and stays mapped.
    let engine = unsafe { Engine::of_image(base) };
    if ENGINE.set(engine).is_err() {
        return;
    }
    let [between, compute_queue] = &DISPATCH_ARGUMENTS;
    for (f, hook, original) in [
        (&DRAW_ARGUMENTS, draw_arguments as *const () as usize, 0),
        (between, dispatch_arguments as *const () as usize, 1),
        (compute_queue, async_arguments as *const () as usize, 2),
    ] {
        // SAFETY: a function of this build, whose first bytes are compared; no title code runs yet.
        let placed = unsafe {
            let at = base + f.rva as usize;
            tempo_loader::detour(at, f.entry, &[], hook, &ORIGINALS[original])
        };
        match placed {
            Ok(()) => tracing::info!("native recording: placed where {}", f.what),
            Err(e) => tracing::warn!(
                "native recording: title+{:#x} not placed: {e}; the layer has it",
                f.rva
            ),
        }
    }
}

/// In place of the engine's function for a draw's arguments, `fn(context, raised bits)`.
extern "system" fn draw_arguments(context: usize, raised: u64) {
    let again = match ENGINE.get().filter(|_| !native::stays_off()) {
        // SAFETY: the engine calls this with a context of its own, on the thread that records there.
        Some(engine) => match unsafe { of_draw(engine, Context::new(context), raised) } {
            (Answer::Done, list) if check::on() => {
                check::against(list, false, || engines_draw(context, raised, true));
                return;
            }
            (Answer::Done, _) => return,
            (Answer::Engine { all }, _) => all,
        },
        None => false,
    };
    engines_draw(context, raised, again);
}

/// Runs `original`, the engine's own function that binds the arguments of the work of `pipe` in
/// `context`, one of the engine's: the layer is told the size of the root view it may bind.
fn engines(context: usize, pipe: Pipe, original: impl FnOnce()) {
    // SAFETY: the engine calls these functions with a context of its own, on the thread that
    // records there.
    let (address, size) = bindings::first_read(unsafe { Context::new(context) }, pipe);
    rootsize::told(pipe != Pipe::Draws, address, size, original);
}

/// The engine's own function for a draw's arguments; `all`: it binds every table again.
fn engines_draw(context: usize, raised: u64, all: bool) {
    let tables = (0..native::TABLES).fold(0, |all, i| all | bits::table(i));
    // SAFETY: the function as it was, with its own arguments.
    let original: extern "system" fn(usize, u64) =
        unsafe { std::mem::transmute(ORIGINALS[0].load(Ordering::Acquire)) };
    let raised = raised | if all { tables } else { 0 };
    engines(context, Pipe::Draws, || original(context, raised));
}

/// In place of the engine's functions for a dispatch's arguments, `fn(context)`.
extern "system" fn dispatch_arguments(context: usize) {
    of_dispatch(context, Pipe::Dispatches, &ORIGINALS[1]);
}

extern "system" fn async_arguments(context: usize) {
    of_dispatch(context, Pipe::Async, &ORIGINALS[2]);
}

/// The dispatch's tables are found here, and the engine's `original` binds the rest: its pipeline,
/// its root views and constants, after the barriers that wait.
fn of_dispatch(context: usize, pipe: Pipe, original: &AtomicUsize) {
    // SAFETY: the function as it was, with its own argument.
    let original: extern "system" fn(usize) =
        unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    let original = |context| engines(context, pipe, || original(context));
    let Some(engine) = ENGINE.get().filter(|_| !native::stays_off()) else {
        return original(context);
    };
    // SAFETY: the engine calls this with a context of its own, on the thread that records there.
    let (answer, bound, context) = unsafe {
        let context = Context::new(context);
        let work = Work {
            list: 0,
            pipeline: engine.dispatch_object(context),
            compute: true,
            quads: false,
            changed: context.dispatch_tables_changed(pipe),
            context: context.address(),
            place,
        };
        let (answer, bound) = tables(engine, context, pipe, work);
        (answer, bound, context)
    };
    if answer == Answer::Done
        && check::on()
        && let Some((list, _)) = bound
    {
        context.forget_tables(pipe);
        check::against(list, true, || original(context.address()));
        return context.forget_tables(pipe);
    }
    match answer {
        Answer::Done => context.leave_tables(pipe),
        Answer::Engine { all: true } => context.forget_tables(pipe),
        Answer::Engine { all: false } => {}
    }
    original(context.address());
    if answer == Answer::Done {
        context.forget_tables(pipe);
    }
}

fn shows(shows: native::Shows) -> Shows {
    match shows {
        native::Shows::Read => Shows::Read,
        native::Shows::Written => Shows::Written,
        native::Shows::Constants => Shows::Constants,
    }
}

/// Where a context names what a line of a layout shows.
fn place(s: native::Shows, word: u32) -> native::Place {
    let at = bindings::Place::of(shows(s), Line::of(word));
    // (All lie in the context's first 64 KiB.)
    let near = |at: usize| u16::try_from(at).expect("a slot's place in the engine's context");
    native::Place {
        object: near(at.object),
        waits: near(at.waits.unwrap_or(0)),
        view: near(at.view),
    }
}

/// The draw's arguments, written down if they can be: with the list they are in.
///
/// # Safety
/// As [`Context::new`]; `engine` is that of the context's image.
unsafe fn of_draw(engine: &Engine, context: Context, raised: u64) -> (Answer, usize) {
    let work = Work {
        list: 0,
        pipeline: context.pipeline_set(),
        compute: false,
        quads: context.quad_mask() != u64::MAX,
        changed: (0..native::TABLES)
            .filter(|&i| Bindings::table_raised(raised, i))
            .fold(0, |all, i| all | 1 << i),
        context: context.address(),
        place,
    };
    // SAFETY: the caller's.
    let (answer, bound) = unsafe { tables(engine, context, Pipe::Draws, work) };
    let Some((list, bindings)) = bound.filter(|_| answer == Answer::Done) else {
        return (answer, 0);
    };
    // (In the engine's order: views that are read, those written, constants.)
    for (raised, written) in [
        (Bindings::read_raised(raised), false),
        (Bindings::written_raised(raised), true),
    ] {
        if raised {
            for view in bindings.root_views(written) {
                native::view(list, false, view.param, view.address, view.size);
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
    (answer, list)
}

/// The tables of the work that comes next in `context`, `work` but for its list, found and written
/// down if they can be; with the list, the engine's open one, and what is bound for the work.
///
/// # Safety
/// As [`Context::new`]; `engine` is that of the context's image.
unsafe fn tables(
    engine: &Engine,
    context: Context,
    pipe: Pipe,
    work: Work,
) -> (Answer, Option<(usize, Bindings)>) {
    let left = (Answer::Engine { all: false }, None);
    let Some(bindings) = Bindings::of(context, pipe) else {
        return left;
    };
    // SAFETY: the caller's.
    let list = unsafe { Block::of(context, pipe == Pipe::Async).open_list(engine) };
    if list == 0 {
        return left;
    }
    let mut tables = [Table::default(); native::TABLES];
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
    }
    // SAFETY: the caller's.
    let record = |s, word| unsafe { bindings.record(engine, shows(s), Line::of(word)) };
    // SAFETY: the caller's; the tables are those of this context.
    let answer = unsafe { native::tables(Work { list, ..work }, &tables, record) };
    (answer, Some((list, bindings)))
}

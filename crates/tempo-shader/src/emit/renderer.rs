//! The renderer form: a program translated for our own renderer
//! (`crates/tempo-render`, `docs/notes/native-renderer.md`), which binds its
//! draws itself instead of following the console's descriptors.
//!
//! What a program reads its resources through is the module's own contract
//! (`super`), and most of it holds here as it is: the lists of view slots, the
//! root constants, the bindings a stage has of its own. The renderer knows
//! more than the layer does when it records a draw, so four things differ:
//!
//! * **A list's word says where a buffer begins to the dword.** A raw view
//!   begins on 16 bytes and the engine's buffers on 4; the layer keeps those
//!   bytes in a table by heap slot ([`super::SLOT_SHIFTS`]), a read of its own
//!   behind the list's. Here they are two bits of the word ([`list_word_of_view`],
//!   [`list_word_of_arena`]), so a buffer read through a list is one read less.
//!   A view a program picks from the heap by an index it computes has no word:
//!   its bytes are still in the table by slot.
//! * **Constants begin on 256 bytes**, as the renderer's frame memory hands
//!   them out: a root CBV begins at the constants themselves
//!   ([`super::PromotedCbv::early`] is false) and there is no dword of shifts
//!   ([`super::USER_PROMOTED_SHIFTS`]).
//! * **A buffer view read as constants is bound by its address**
//!   ([`super::HostShader::promoted_buffers`]): a root SRV begins on any dword,
//!   so neither a view nor a shift is needed. Only where every offset is fixed
//!   in the code: a root SRV has no end, and the renderer can check the bytes
//!   read against the buffer's only when it knows them.
//! * **Stages hand on only what is read.** A pixel program declares the inputs
//!   it reads and no others. A mesh program that hands on more than D3D12 lets
//!   one ([`hands_on_too_much`]; the validator refuses it and a driver may) is
//!   translated for the pixel program it draws with ([`for_reader`]), without
//!   the values that one does not read. Whole values only: a mesh program's
//!   must have as many components as the pixel program declares. The idea is
//!   Darner's (`crates/darner-shader/src/emit/handed.rs`, GPL-3.0-or-later),
//!   which also shortens values.
//! * **The heap is laid out once**, the same on every card: the numbers below,
//!   not the ones the layer picks when its device is made
//!   ([`super::set_view_heap_limit`]).
//!
//! The form is a scope around a translation, as the other variants are
//! ([`super::as_rr_variant`]), so it goes with any of them. Nothing outside the
//! scope changes.

use std::cell::{Cell, RefCell};

use super::HostShader;
use super::bitcode::elements::Side;
use super::container::{MESH_OUTPUT_LIMIT, SigElement, mesh_output_bytes};
use super::shader::Shader;
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};
use crate::native::StageIo;

/// The renderer's view heap: the most every D3D12 device takes, the last slot
/// null (what an index past the heap reads).
pub const HEAP_VIEWS: u32 = 1_000_000;

/// Where the engine's own views end in it, itself a null slot: the engine's
/// view `n` is at slot `n`, and an index a program computes stops here. The
/// layer's number on a card whose heaps end at [`HEAP_VIEWS`], which the title
/// has kept its views below since it runs there.
pub const ENGINE_VIEWS: u32 = 606_782;

/// The bits of a list's word that hold a view's slot, or an offset in the
/// arena's view in units of 16 bytes.
pub const WORD_PLACE: u32 = (1 << 28) - 1;

/// Where the word holds the dwords (0 to 3) between what [`WORD_PLACE`] names
/// and the buffer's first byte.
const WORD_DWORDS: u32 = 28;

/// The list word of the view at heap slot `slot` whose buffer begins `bytes`
/// (0, 4, 8 or 12) into it. `None` for what no word says.
pub const fn list_word_of_view(slot: u32, bytes: u32) -> Option<u32> {
    if slot > WORD_PLACE || bytes > 12 || !bytes.is_multiple_of(4) {
        return None;
    }
    Some(slot | (bytes / 4) << WORD_DWORDS)
}

/// The list word of the bytes at `offset` (on 4 bytes) of the arena's raw view
/// ([`super::heap_view_slot`]). `None` for what no word says.
pub const fn list_word_of_arena(offset: u64) -> Option<u32> {
    if offset >= super::CONSTANTS_REACH || !offset.is_multiple_of(4) {
        return None;
    }
    let place = (offset / 16) as u32;
    let dwords = (offset % 16 / 4) as u32;
    Some(super::CONSTANTS_IN_HEAP | place | dwords << WORD_DWORDS)
}

/// How far right a word goes for its dwords to be bytes, and the mask that
/// leaves them alone (`(word >> 26) & 12`).
pub(super) const WORD_BYTES: (u32, u32) = (WORD_DWORDS - 2, 12);

/// The kind of a signature element that is the program's own, not the hardware's.
const OWN: u8 = 0;

/// A value one stage hands on to the next, as D3D12 finds it: its semantic's
/// name (in lower case) and index.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Handed {
    pub name: String,
    pub index: u32,
}

impl Handed {
    fn of(e: &SigElement) -> Handed {
        Handed {
            name: e.name.to_ascii_lowercase(),
            index: e.index,
        }
    }
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    /// What the pixel program reads of the mesh program this thread translates
    /// ([`for_reader`]).
    static READ: RefCell<Option<Vec<Handed>>> = const { RefCell::new(None) };
}

/// The values of its own a pixel program in the renderer form reads, in order:
/// the ones it declares.
pub fn read_by(pixel: &HostShader) -> Result<Vec<Handed>, ShaderError> {
    let c = Container::parse(&pixel.dxil)?;
    let Some(inputs) = c.part(FourCC::ISG1) else {
        return Ok(Vec::new());
    };
    let mut read: Vec<Handed> = super::signature(inputs.data)?
        .iter()
        .filter(|e| e.kind == OWN)
        .map(Handed::of)
        .collect();
    read.sort();
    Ok(read)
}

/// Whether the console's mesh program in `container` hands on more than D3D12
/// lets a mesh shader, even with its maxima down to its lane count
/// (`docs/notes/mesh-output-limit.md`). False for a program of another stage.
pub fn hands_on_too_much(container: &[u8]) -> Result<bool, ShaderError> {
    let c = Container::parse(container)?;
    let native = super::translated_program(&c)?;
    let StageIo::Ms(ms) = &native.io else {
        return Ok(false);
    };
    let of = |part| match c.part(part) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    };
    let (vertex, mut primitive) = (of(FourCC::OSG1)?, of(FourCC::PSG1)?);
    // (as the translation leaves them out)
    primitive.retain(|e| !matches!(e.kind, 10 | 30));
    let bytes = mesh_output_bytes(
        &vertex,
        &primitive,
        ms.max_vertices.min(ms.threads),
        ms.max_primitives.min(ms.threads),
    );
    Ok(bytes > MESH_OUTPUT_LIMIT)
}

/// Runs `f` (a [`super::translate`] in [`as_renderer_form`]) with a mesh program
/// handing on, of its own values per vertex, only those in `read`
/// ([`read_by`]; none for a pass without a pixel program).
pub fn for_reader<R>(read: Vec<Handed>, f: impl FnOnce() -> R) -> R {
    struct Before(Option<Vec<Handed>>);
    impl Drop for Before {
        fn drop(&mut self) {
            READ.set(self.0.take());
        }
    }
    let _before = Before(READ.replace(Some(read)));
    f()
}

/// Takes what no stage reads out of the program under construction: a pixel
/// program's unread inputs, and a mesh program's vertex outputs its pixel
/// program does not read ([`for_reader`]). The rows of the rest stay, by which
/// a vertex program's outputs are matched.
pub(super) fn leave_out_unread(s: &mut Shader) {
    if !on() {
        return;
    }
    let side = if s.pixel { Side::Inputs } else { Side::Outputs };
    let kept: Vec<bool> = if s.pixel {
        s.inputs
            .iter()
            .map(|e| e.kind != OWN || e.usage != 0)
            .collect()
    } else {
        let Some(read) = s.mesh.and_then(|_| READ.with_borrow(Clone::clone)) else {
            return;
        };
        let keep = |e: &SigElement| e.kind != OWN || read.contains(&Handed::of(e));
        s.outputs.iter().map(keep).collect()
    };
    let mut next = 0..;
    let places: Vec<Option<u32>> = kept
        .iter()
        .map(|&k| k.then(|| next.next()).flatten())
        .collect();
    // (an input without a use has no read, and the lowering names every element
    // by a number: a program that does otherwise keeps its signature whole)
    if !s.m.place_elements(side, &places) {
        return;
    }
    let mut kept = kept.into_iter();
    let elements = match side {
        Side::Inputs => &mut s.inputs,
        Side::Outputs => &mut s.outputs,
    };
    elements.retain(|_| kept.next().unwrap_or(true));
}

/// Whether this thread translates the renderer form.
pub(crate) fn on() -> bool {
    ON.get()
}

/// Runs `f` (a [`super::translate`], or a variant of it) as the renderer form.
pub fn as_renderer_form<R>(f: impl FnOnce() -> R) -> R {
    // (given back whatever `f` does: a translation that panics is caught by
    // the census, and its thread goes on)
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            ON.set(self.0);
        }
    }
    let _before = Before(ON.replace(true));
    f()
}

#[cfg(test)]
mod tests {
    use super::super::bitcode::{Attr, Term};
    use super::super::shader::Mesh;
    use super::super::validator::Validator;
    use super::*;
    use crate::harness::bindings;
    use crate::native::RootType;

    fn validate(dxil: &[u8]) {
        match Validator::load(Validator::default_path().as_deref()) {
            Ok(mut v) => v.validate(&mut dxil.to_vec()).expect("the validator"),
            Err(e) => eprintln!("skipped: no validator: {e}"),
        }
    }

    /// The four differences of the form, on one program: what the renderer is told to bind.
    #[test]
    fn a_program_in_the_form_asks_for_no_shifts_and_takes_its_buffer_by_address() {
        let at = bindings::Reads {
            buffer: 20,
            constants: 8,
        };
        let program = bindings::program(at);
        let usual = bindings::translate(&program).expect("translate");
        let form = as_renderer_form(|| bindings::translate(&program)).expect("translate");
        validate(&form.dxil);
        let shifts = |s: &HostShader| {
            let dword = RootType::Other(super::super::USER_PROMOTED_SHIFTS);
            (
                s.root_srvs.contains(&super::super::SLOT_SHIFTS),
                s.user_data.iter().any(|u| u.root == dword),
            )
        };
        assert_eq!(shifts(&usual), (true, true));
        assert_eq!(shifts(&form), (false, false));

        // Both views are root CBVs in the usual form; in this one the buffer is a root SRV.
        assert_eq!(usual.promoted_cbvs.len(), 2);
        assert!(usual.promoted_buffers.is_empty());
        let [constants] = form.promoted_cbvs[..] else {
            panic!("{:?}", form.promoted_cbvs);
        };
        let [buffer] = form.promoted_buffers[..] else {
            panic!("{:?}", form.promoted_buffers);
        };
        let place = |p: super::super::PromotedCbv| (p.slot, p.entry, p.reach, p.early);
        let table = bindings::TABLE;
        assert_eq!(place(constants), (table, bindings::CONSTANTS, 12, false));
        assert_eq!(place(buffer), (table, bindings::BUFFER, 24, false));
        assert_eq!(buffer.register, super::super::PROMOTED_BUFFER_BASE);
        assert!(form.root_srvs.contains(&buffer.register));
        assert!(form.root_dwords() <= super::super::root_budget(form.stage));
    }

    /// The heap's numbers are the form's own, whatever the layer said.
    #[test]
    fn the_heap_is_the_renderers_inside_the_scope() {
        let outside = (
            super::super::view_heap_limit(),
            super::super::view_title_limit(),
        );
        as_renderer_form(|| {
            assert_eq!(super::super::view_heap_limit(), HEAP_VIEWS - 1);
            assert_eq!(super::super::view_title_limit(), ENGINE_VIEWS);
            assert_eq!(super::super::heap_view_slot(), ENGINE_VIEWS + 1);
        });
        let after = (
            super::super::view_heap_limit(),
            super::super::view_title_limit(),
        );
        assert_eq!(outside, after);
    }

    fn element(name: &str, index: u32, kind: u8, row: u32, cols: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index,
            kind,
            comp: 9,
            interp: if kind == 3 { 4 } else { 2 },
            row: Some(row),
            col: 0,
            cols,
            usage: 0,
            half: false,
        }
    }

    /// A pixel program that declares a position, `A0`, `B0` and `B1`, and writes `B1.y`.
    fn pixel() -> Vec<u8> {
        let mut s = Shader::new(true);
        s.inputs = vec![
            element("SV_Position", 0, 3, 0, 4),
            element("A", 0, 0, 1, 3),
            element("B", 0, 0, 2, 4),
            element("B", 1, 0, 3, 2),
        ];
        s.inputs[3].usage = 2;
        s.outputs = vec![element("SV_Target", 0, 16, 0, 1)];
        s.outputs[0].interp = 0;
        s.outputs[0].usage = 1;
        let b = s.entry;
        let (id, row, col) = (s.m.i32(3), s.m.i32(0), s.m.i8(1));
        let vertex = s.m.undef(s.t.i32);
        let args = [id, row, col, vertex];
        let x = s.op(b, "loadInput.f32", Attr::ReadNone, s.t.f32, 4, &args);
        let (id, col) = (s.m.i32(0), s.m.i8(0));
        let args = [id, row, col, x];
        s.op(b, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
        s.m.terminate(b, Term::Ret);
        s.finish()
    }

    fn declared(dxil: &[u8], part: FourCC) -> Vec<(String, u32, Option<u32>)> {
        let c = Container::parse(dxil).expect("a container");
        let part = c.part(part).expect("a signature");
        let elements = super::super::signature(part.data).expect("a signature");
        elements
            .into_iter()
            .map(|e| (e.name, e.index, e.row))
            .collect()
    }

    #[test]
    fn a_pixel_program_declares_only_the_inputs_it_reads() {
        let names = |dxil: &[u8]| declared(dxil, FourCC::ISG1);
        let usual = pixel();
        assert_eq!(names(&usual).len(), 4);
        let form = as_renderer_form(pixel);
        validate(&form);
        // (the hardware's stay, and each in its row)
        let kept = [
            ("SV_Position".to_owned(), 0, Some(0)),
            ("B".to_owned(), 1, Some(3)),
        ];
        assert_eq!(names(&form), kept);
    }

    /// A mesh program of one thread that hands on a position, `A0`, `B0` and `B1`.
    fn mesh() -> Vec<u8> {
        let mut s = Shader::new(false);
        s.threads = Some([1, 1, 1]);
        s.mesh = Some(Mesh {
            max_vertices: 3,
            max_primitives: 1,
            topology: 2,
        });
        s.outputs = vec![
            element("SV_Position", 0, 3, 0, 4),
            element("A", 0, 0, 1, 1),
            element("B", 0, 0, 2, 1),
            element("B", 1, 0, 3, 1),
        ];
        let b = s.entry;
        let void = s.t.void;
        let counts = [s.m.i32(3), s.m.i32(1)];
        s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &counts);
        let corners = [0, 0, 1, 2].map(|n| s.m.i32(n));
        s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &corners);
        for vertex in 0..3 {
            for id in 0..4u32 {
                for col in 0..s.outputs[id as usize].cols {
                    s.outputs[id as usize].usage |= 1 << col;
                    let value = s.m.f32((10 * id + vertex) << 20);
                    let args = [s.m.i32(id), s.m.i32(0), s.m.i8(col), value, s.m.i32(vertex)];
                    let name = "storeVertexOutput.f32";
                    s.op(b, name, Attr::NoUnwind, void, 171, &args);
                }
            }
        }
        s.m.terminate(b, Term::Ret);
        s.finish()
    }

    #[test]
    fn a_mesh_program_for_a_reader_hands_on_only_what_it_reads() {
        let names = |dxil: &[u8]| declared(dxil, FourCC::OSG1);
        let whole = as_renderer_form(mesh);
        assert_eq!(names(&whole).len(), 4);
        // (names are matched whatever their case)
        let read = vec![Handed {
            name: "b".to_owned(),
            index: 1,
        }];
        let cut = as_renderer_form(|| for_reader(read, mesh));
        validate(&whole);
        validate(&cut);
        let kept = [
            ("SV_Position".to_owned(), 0, Some(0)),
            ("B".to_owned(), 1, Some(3)),
        ];
        assert_eq!(names(&cut), kept);
        // A pass without a pixel program: the position alone. And outside the form, nothing.
        let alone = as_renderer_form(|| for_reader(Vec::new(), mesh));
        assert_eq!(names(&alone).len(), 1);
        assert_eq!(names(&for_reader(Vec::new(), mesh)).len(), 4);
    }

    /// A word read back as a program reads it: the slot or the arena's offset, and the
    /// bytes to the buffer's start.
    fn read(word: u32) -> (bool, u32, u32) {
        let bytes = word >> WORD_BYTES.0 & WORD_BYTES.1;
        match word & super::super::CONSTANTS_IN_HEAP {
            0 => (false, word & WORD_PLACE, bytes),
            _ => (true, (word << 4) + bytes, bytes),
        }
    }

    #[test]
    fn a_list_word_reads_back_as_what_it_was_made_of() {
        for slot in [0, 1, ENGINE_VIEWS, HEAP_VIEWS - 1, WORD_PLACE] {
            for bytes in [0, 4, 8, 12] {
                let word = list_word_of_view(slot, bytes).unwrap();
                assert_eq!(read(word), (false, slot, bytes));
            }
        }
        for offset in [
            0,
            4,
            252,
            256,
            0x1234_5678,
            super::super::CONSTANTS_REACH - 4,
        ] {
            let word = list_word_of_arena(offset).unwrap();
            let (arena, at, _) = read(word);
            assert_eq!((arena, u64::from(at)), (true, offset));
        }
    }

    #[test]
    fn what_a_list_word_cannot_say_is_refused() {
        assert_eq!(list_word_of_view(WORD_PLACE + 1, 0), None);
        assert_eq!(list_word_of_view(0, 16), None);
        assert_eq!(list_word_of_view(0, 2), None);
        assert_eq!(list_word_of_arena(2), None);
        assert_eq!(list_word_of_arena(super::super::CONSTANTS_REACH), None);
    }

    #[test]
    fn the_form_ends_with_its_scope() {
        assert!(!on());
        as_renderer_form(|| {
            assert!(on());
            as_renderer_form(|| assert!(on()));
            assert!(on());
        });
        assert!(!on());
        let caught = std::panic::catch_unwind(|| as_renderer_form(|| panic!("a translation")));
        assert!(caught.is_err() && !on());
    }
}

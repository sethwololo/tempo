//! What one stage hands on to the next, cut down to what the next one reads
//! where the host does not take what the console's programs declare
//! (`docs/notes/mesh-output-limit.md`):
//!
//! * **A mesh program that hands on more than D3D12 lets one**
//!   ([`hands_on_too_much`]; the validator refuses it and a driver may) is
//!   translated for the pixel program it draws with ([`for_reader`]), without
//!   the values that one does not read. Whole values only: a mesh program's
//!   must have as many components as the pixel program declares. The pixel
//!   program then declares only what it reads as well ([`only_what_is_read`]),
//!   for D3D12 wants every declared input handed on.
//! * **A pixel program that declares inputs of two interpolation modes in one
//!   row**, which the validator refuses too, declares only what it reads.
//!
//! * **A mesh program that hands on many 16-bit values** (`docs/notes/mesh-output-halves.md`)
//!   hands them on as the console does, two to a component, where that spares the card enough
//!   ([`worth_pairing`], [`in_pairs`]): the pixel program weighs the vertices' values itself.
//!
//! No pixel comes out another by the first two: what is left out was read by nobody. The idea of
//! translating the mesh program for its reader is Darner's
//! (`crates/darner-shader/src/emit/handed.rs`, GPL-3.0-or-later), which also
//! shortens values.

use std::cell::{Cell, RefCell};

use super::HostShader;
use super::bitcode::elements::Side;
use super::container::{MESH_OUTPUT_LIMIT, SigElement, mesh_output_bytes};
use super::shader::Shader;
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};
use crate::native::StageIo;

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
    /// Whether the pixel program this thread translates declares only what it
    /// reads ([`only_what_is_read`]).
    static ONLY_READ: Cell<bool> = const { Cell::new(false) };
    /// What the pixel program reads of the mesh program this thread translates
    /// ([`for_reader`]).
    static READ: RefCell<Option<Vec<Handed>>> = const { RefCell::new(None) };
    /// The 16-bit values this thread's translation hands on, or takes, two to a component
    /// ([`in_pairs`]).
    static PAIRED: RefCell<Vec<Handed>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` (a [`super::translate`], or a variant of it) with the 16-bit values `paired`
/// ([`worth_pairing`]) handed on two to a component, as whole numbers the pixel program weighs by
/// its barycentrics: both programs of a pair are translated so, or neither.
pub fn in_pairs<R>(paired: Vec<Handed>, f: impl FnOnce() -> R) -> R {
    struct Before(Vec<Handed>);
    impl Drop for Before {
        fn drop(&mut self) {
            PAIRED.set(std::mem::take(&mut self.0));
        }
    }
    let _before = Before(PAIRED.replace(paired));
    f()
}

/// Whether the program under construction hands `e` on two values to a component.
pub(super) fn is_paired(e: &SigElement) -> bool {
    e.half && e.kind == OWN && PAIRED.with_borrow(|p| !p.is_empty() && p.contains(&Handed::of(e)))
}

/// Declares the paired values of `elements` as the whole numbers they travel as, which nothing
/// interpolates. Their columns stay the console's until the program is made ([`close_pairs`]).
pub(super) fn declare_pairs(elements: &mut [SigElement]) {
    for e in elements.iter_mut().filter(|e| is_paired(e)) {
        (e.comp, e.interp) = (5, 1);
    }
}

/// With the program made: the paired elements have the columns that hold their pairs.
pub(super) fn close_pairs(s: &mut Shader) {
    let elements = if s.pixel {
        &mut s.inputs
    } else {
        &mut s.outputs
    };
    for e in elements.iter_mut().filter(|e| is_paired(e)) {
        (e.cols, e.half) = (e.cols.div_ceil(2), false);
    }
}

/// The components a pixel program may read before a mesh program's draws cost more for them, and
/// the fewest that pairing must spare: measured on NVIDIA (`docs/notes/mesh-output-halves.md`).
const FREE_COMPONENTS: u32 = 36;
const SPARED: u32 = 4;

/// The 16-bit values that the console programs in `mesh` and `pixel` are better translated to
/// hand on two to a component ([`in_pairs`]); none for a pair that would gain nothing. `reads` is
/// the pixel program's own translation, by what it reads.
pub fn worth_pairing(
    mesh: &[u8],
    pixel: &[u8],
    reads: &HostShader,
) -> Result<Vec<Handed>, ShaderError> {
    let (mesh, pixel) = (Container::parse(mesh)?, Container::parse(pixel)?);
    if !matches!(super::translated_program(&mesh)?.io, StageIo::Ms(_)) {
        return Ok(Vec::new());
    }
    let signature = |c: &Container, part| match c.part(part) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    };
    let outputs = signature(&mesh, FourCC::OSG1)?;
    let inputs = signature(&pixel, FourCC::ISG1)?;
    // (each value with the components of it that are read, by its place in the row)
    let read: Vec<(Handed, u8)> = {
        let made = Container::parse(&reads.dxil)?;
        let Some(part) = made.part(FourCC::ISG1) else {
            return Ok(Vec::new());
        };
        let elements = super::signature(part.data)?;
        let masks = (0..).map(|i| part.data.get(8 + 32 * i + 25).copied().unwrap_or(0));
        elements
            .iter()
            .zip(masks)
            .filter(|(e, _)| e.kind == OWN)
            .map(|(e, mask)| (Handed::of(e), mask))
            .collect()
    };
    Ok(pairs_of(&outputs, &inputs, &read))
}

/// [`worth_pairing`] of the mesh program's outputs, the pixel program's inputs and what it reads.
fn pairs_of(outputs: &[SigElement], inputs: &[SigElement], read: &[(Handed, u8)]) -> Vec<Handed> {
    let mask = |e: &SigElement| {
        let of = Handed::of(e);
        read.iter().find(|r| r.0 == of).map_or(0, |r| r.1)
    };
    let float_half = |e: &SigElement| e.half && e.comp == 9 && e.kind == OWN && e.row.is_some();
    // The same 16-bit floats in the same place on both sides.
    let alike = |e: &SigElement| {
        let place = |e: &SigElement| (e.row, e.col, e.cols);
        float_half(e)
            && [outputs, inputs].iter().all(|side| {
                side.iter().any(|o| {
                    Handed::of(o) == Handed::of(e) && float_half(o) && place(o) == place(e)
                })
            })
    };
    // D3D12 interpolates a row one way: a row is paired whole, or is not.
    let whole_row = |row: Option<u32>| {
        [outputs, inputs].iter().all(|side| {
            side.iter()
                .filter(|e| e.row == row)
                .all(|e| alike(e) || e.kind == OWN && e.comp != 9)
        })
    };
    let spared = |row: Option<u32>| -> u32 {
        let of = inputs.iter().filter(|e| e.row == row && alike(e));
        of.map(|e| {
            let m = u32::from(mask(e) >> e.col);
            m.count_ones() - ((m | m >> 1) & 0b0101).count_ones()
        })
        .sum()
    };
    let gains = |e: &&SigElement| alike(e) && whole_row(e.row) && spared(e.row) > 0;
    let paired: Vec<&SigElement> = inputs.iter().filter(gains).collect();
    let rows: std::collections::BTreeSet<_> = paired.iter().map(|e| e.row).collect();
    let spared: u32 = rows.into_iter().map(spared).sum();
    let reads: u32 = read.iter().map(|r| r.1.count_ones()).sum();
    if reads <= FREE_COMPONENTS || spared < SPARED {
        return Vec::new();
    }
    let mut paired: Vec<Handed> = paired.into_iter().map(Handed::of).collect();
    paired.sort();
    paired
}

/// The values of its own a pixel program declares, in order: the ones it reads,
/// for one translated by [`only_what_is_read`] or in the renderer form.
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
/// (`docs/notes/mesh-output-limit.md`): all of it, or what of it is in `read`.
/// False for a program of another stage.
pub fn hands_on_too_much(container: &[u8], read: Option<&[Handed]>) -> Result<bool, ShaderError> {
    let c = Container::parse(container)?;
    let native = super::translated_program(&c)?;
    let StageIo::Ms(ms) = &native.io else {
        return Ok(false);
    };
    let of = |part| match c.part(part) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    };
    let (mut vertex, mut primitive) = (of(FourCC::OSG1)?, of(FourCC::PSG1)?);
    vertex.retain(|e| read.is_none_or(|read| is_kept(e, read)));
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

/// Runs `f` (a [`super::translate`], or a variant of it) with a mesh program
/// handing on, of its own values per vertex, only those in `read`
/// ([`read_by`]; none for a pass without a pixel program).
pub fn for_reader<R>(read: Vec<Handed>, f: impl FnOnce() -> R) -> R {
    // (given back whatever `f` does: a translation that panics is caught by
    // the census, and its thread goes on)
    struct Before(Option<Vec<Handed>>);
    impl Drop for Before {
        fn drop(&mut self) {
            READ.set(self.0.take());
        }
    }
    let _before = Before(READ.replace(Some(read)));
    f()
}

/// Runs `f` (a [`super::translate`], or a variant of it) with a pixel program
/// declaring the inputs it reads and no others.
pub fn only_what_is_read<R>(f: impl FnOnce() -> R) -> R {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            ONLY_READ.set(self.0);
        }
    }
    let _before = Before(ONLY_READ.replace(true));
    f()
}

/// Whether a mesh program for a reader of `read` hands `e` on: its own values
/// that are read, and the hardware's.
fn is_kept(e: &SigElement, read: &[Handed]) -> bool {
    e.kind != OWN || read.contains(&Handed::of(e))
}

/// Whether two of `inputs` share a row and are interpolated in different ways,
/// which D3D12 does not have.
fn mix_a_row(inputs: &[SigElement]) -> bool {
    let differ =
        |a: &SigElement, b: &SigElement| a.row.is_some() && a.row == b.row && a.interp != b.interp;
    let mut rest = inputs;
    while let [first, others @ ..] = rest {
        if others.iter().any(|e| differ(first, e)) {
            return true;
        }
        rest = others;
    }
    false
}

/// Takes what no stage reads out of the program under construction: a pixel
/// program's unread inputs ([`only_what_is_read`], the renderer form, and where
/// its declaration mixes a row), and a mesh program's vertex outputs its pixel
/// program does not read ([`for_reader`]). The rows of the rest stay, by which
/// a vertex program's outputs are matched.
pub(super) fn leave_out_unread(s: &mut Shader) {
    let (side, kept): (Side, Vec<bool>) = if s.pixel {
        if !(ONLY_READ.get() || super::renderer::on() || mix_a_row(&s.inputs)) {
            return;
        }
        let read = |e: &SigElement| e.kind != OWN || e.usage != 0;
        (Side::Inputs, s.inputs.iter().map(read).collect())
    } else {
        let Some(read) = s.mesh.and_then(|_| READ.with_borrow(Clone::clone)) else {
            return;
        };
        let kept = s.outputs.iter().map(|e| is_kept(e, &read)).collect();
        (Side::Outputs, kept)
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

#[cfg(test)]
mod tests {
    use super::super::as_renderer_form;
    use super::super::bitcode::{Attr, Term};
    use super::super::shader::Mesh;
    use super::super::validator::Validator;
    use super::*;

    fn validate(dxil: &[u8]) {
        match Validator::load(Validator::default_path().as_deref()) {
            Ok(mut v) => v.validate(&mut dxil.to_vec()).expect("the validator"),
            Err(e) => eprintln!("skipped: no validator: {e}"),
        }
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
        pixel_with(|_| ())
    }

    fn pixel_with(change: impl FnOnce(&mut [SigElement])) -> Vec<u8> {
        let mut s = Shader::new(true);
        s.inputs = vec![
            element("SV_Position", 0, 3, 0, 4),
            element("A", 0, 0, 1, 3),
            element("B", 0, 0, 2, 4),
            element("B", 1, 0, 3, 2),
        ];
        s.inputs[3].usage = 2;
        change(&mut s.inputs);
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

    /// What is left of [`pixel`] and [`mesh`] when only `B1` is read: the hardware's
    /// stay, and each in its row.
    fn position_and_b1() -> [(String, u32, Option<u32>); 2] {
        [
            ("SV_Position".to_owned(), 0, Some(0)),
            ("B".to_owned(), 1, Some(3)),
        ]
    }

    #[test]
    fn a_pixel_program_declares_only_the_inputs_it_reads_where_it_is_asked_to() {
        let names = |dxil: &[u8]| declared(dxil, FourCC::ISG1);
        assert_eq!(names(&pixel()).len(), 4);
        for cut in [only_what_is_read(pixel), as_renderer_form(pixel)] {
            validate(&cut);
            assert_eq!(names(&cut), position_and_b1());
        }
        assert_eq!(names(&pixel()).len(), 4);
    }

    /// `B0` shares `A0`'s row, interpolated another way: refused as it is declared, and
    /// neither is read.
    #[test]
    fn a_pixel_program_that_mixes_a_row_declares_only_the_inputs_it_reads() {
        let mixed = pixel_with(|inputs| {
            (inputs[1].cols, inputs[2].cols) = (2, 1);
            (inputs[2].row, inputs[2].col, inputs[2].interp) = (Some(1), 2, 1);
        });
        validate(&mixed);
        assert_eq!(declared(&mixed, FourCC::ISG1), position_and_b1());
        // One way for the whole row is no reason.
        let shared = pixel_with(|inputs| {
            (inputs[1].cols, inputs[2].cols) = (2, 1);
            (inputs[2].row, inputs[2].col) = (Some(1), 2);
        });
        validate(&shared);
        assert_eq!(declared(&shared, FourCC::ISG1).len(), 4);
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
        let whole = mesh();
        validate(&whole);
        assert_eq!(names(&whole).len(), 4);
        // (names are matched whatever their case)
        let read = vec![Handed {
            name: "b".to_owned(),
            index: 1,
        }];
        let cut = for_reader(read.clone(), mesh);
        validate(&cut);
        assert_eq!(names(&cut), position_and_b1());
        let form = as_renderer_form(|| for_reader(read, mesh));
        assert_eq!(names(&form), position_and_b1());
        // A pass without a pixel program: the position alone.
        assert_eq!(names(&for_reader(Vec::new(), mesh)).len(), 1);
        // And none of it stays when the scope is left.
        assert_eq!(names(&mesh()).len(), 4);
        assert_eq!(names(&as_renderer_form(mesh)).len(), 4);
    }

    /// `T<index>`, 16-bit floats in `cols` columns of `row` from `col` on.
    fn half(index: u32, row: u32, col: u8, cols: u8) -> SigElement {
        SigElement {
            col,
            half: true,
            ..element("T", index, 0, row, cols)
        }
    }

    fn t(index: u32) -> Handed {
        Handed {
            name: "t".to_owned(),
            index,
        }
    }

    /// What is read of `inputs`: every component.
    fn all_of(inputs: &[SigElement]) -> Vec<(Handed, u8)> {
        let own = inputs.iter().filter(|e| e.kind == OWN);
        own.map(|e| (Handed::of(e), ((1 << e.cols) - 1) << e.col))
            .collect()
    }

    /// Ten rows of four 16-bit values: 40 components read, 20 spared.
    #[test]
    fn values_of_16_bits_are_paired_where_the_card_is_spared_enough() {
        let rows = |n| (0..n).map(|k| half(k, k, 0, 4)).collect::<Vec<_>>();
        let pairs = |s: &[SigElement]| pairs_of(s, s, &all_of(s)).len();
        assert_eq!(pairs(&rows(10)), 10);
        // Few enough components are read for the card not to mind.
        assert_eq!(pairs(&rows(9)), 0);
        // Values of 32 bits stay as they are, and count as read.
        let mut mixed = rows(10);
        for e in &mut mixed[2..] {
            e.half = false;
        }
        assert_eq!(pairs_of(&mixed, &mixed, &all_of(&mixed)), [t(0), t(1)]);
        // One row pairs two components: too few.
        mixed[1].half = false;
        assert_eq!(pairs(&mixed), 0);
        // One of a pair's two is read: nothing is spared.
        let s = rows(20);
        let one: Vec<_> = all_of(&s).into_iter().map(|(h, _)| (h, 0b0101)).collect();
        assert_eq!(pairs_of(&s, &s, &one), []);
    }

    /// A value both programs do not have alike stays as it is, with those of its row.
    #[test]
    fn a_row_is_paired_whole_and_alike_on_both_sides_or_not_at_all() {
        let outputs: Vec<_> = (0..10)
            .flat_map(|k| [half(2 * k, k, 0, 2), half(2 * k + 1, k, 2, 2)])
            .collect();
        let read = all_of(&outputs);
        let left = |change: fn(&mut SigElement)| {
            let mut inputs = outputs.clone();
            change(&mut inputs[0]);
            let paired = pairs_of(&outputs, &inputs, &read);
            assert_eq!(pairs_of(&inputs, &outputs, &read), paired);
            (0..20)
                .filter(|&k| !paired.contains(&t(k)))
                .collect::<Vec<_>>()
        };
        assert_eq!(left(|_| ()), []);
        assert_eq!(left(|e| e.half = false), [0, 1]);
        assert_eq!(left(|e| e.cols = 1), [0, 1]);
        assert_eq!(left(|e| e.index = 99), [0, 1]);
        // (on the other side it still shares the row)
        assert_eq!(left(|e| e.row = Some(30)), [0, 1]);
    }

    /// Three 16-bit values travel in two components, whole numbers nothing interpolates, in the
    /// mesh program and in its pixel program.
    #[test]
    fn paired_values_travel_as_whole_numbers() {
        let elements = || {
            let mut all = vec![element("SV_Position", 0, 3, 0, 4), half(0, 1, 0, 3)];
            declare_pairs(&mut all);
            all
        };
        let mesh = || {
            let mut s = Shader::new(false);
            s.threads = Some([1, 1, 1]);
            s.mesh = Some(Mesh {
                max_vertices: 3,
                max_primitives: 1,
                topology: 2,
            });
            s.outputs = elements();
            let (b, void) = (s.entry, s.t.void);
            let counts = [s.m.i32(3), s.m.i32(1)];
            s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &counts);
            let corners = [0, 0, 1, 2].map(|n| s.m.i32(n));
            s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &corners);
            for vertex in 0..3 {
                for (id, cols, name) in [(0, 4, "f32"), (1, 2, "i32")] {
                    for col in 0..cols {
                        s.outputs[id].usage |= 1 << col;
                        let value = match name {
                            "f32" => s.m.f32(vertex << 20),
                            _ => s.m.i32(vertex),
                        };
                        let at = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), value];
                        let args = [at[0], at[1], at[2], at[3], s.m.i32(vertex)];
                        let name = format!("storeVertexOutput.{name}");
                        s.op(b, &name, Attr::NoUnwind, void, 171, &args);
                    }
                }
            }
            s.m.terminate(b, Term::Ret);
            s.finish()
        };
        let pixel = || {
            let mut s = Shader::new(true);
            s.inputs = elements();
            s.inputs[1].usage = 0b10;
            s.outputs = vec![element("SV_Target", 0, 16, 0, 1)];
            (s.outputs[0].interp, s.outputs[0].usage) = (0, 1);
            let (b, i32t, f32t, void) = (s.entry, s.t.i32, s.t.f32, s.t.void);
            let args = [s.m.i32(1), s.m.i32(0), s.m.i8(1), s.m.undef(i32t)];
            let both = s.op(b, "loadInput.i32", Attr::ReadNone, i32t, 4, &args);
            let name = "legacyF16ToF32";
            let x = s.op(b, name, Attr::ReadNone, f32t, 131, &[both]);
            let args = [s.m.i32(0), s.m.i32(0), s.m.i8(0), x];
            s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &args);
            s.m.terminate(b, Term::Ret);
            s.finish()
        };
        let made = [
            (in_pairs(vec![t(0)], mesh), FourCC::OSG1),
            (in_pairs(vec![t(0)], pixel), FourCC::ISG1),
        ];
        for (dxil, part) in made {
            validate(&dxil);
            let c = Container::parse(&dxil).expect("a container");
            let elements = super::super::signature(c.part(part).expect("a signature").data);
            let elements = elements.expect("a signature");
            let e = elements.iter().find(|e| e.name == "T").expect("T0");
            assert_eq!((e.comp, e.cols, e.half, e.row), (5, 2, false, Some(1)));
        }
    }
}

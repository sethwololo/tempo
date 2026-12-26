//! The renderer form: a program translated for our own renderer
//! (`crates/tempo-render`, `docs/notes/native-renderer.md`), which binds its
//! draws itself instead of following the console's descriptors.
//!
//! What a program reads its resources through is the module's own contract
//! (`super`), and most of it holds here as it is: the lists of view slots, the
//! root constants, the bindings a stage has of its own. The renderer knows
//! more than the layer does when it records a draw, so three things differ:
//!
//! * **A list's word says where a buffer begins to the dword.** A raw view
//!   begins on 16 bytes and the engine's buffers on 4; the layer keeps those
//!   bytes in a table by heap slot ([`super::SLOT_SHIFTS`]), a read of its own
//!   behind the list's. Here they are two bits of the word ([`list_word_of_view`],
//!   [`list_word_of_arena`]), so a buffer read through a list is one read less.
//!   A view a program picks from the heap by an index it computes has no word:
//!   its bytes are still in the table by slot.
//! * **Every pixel program declares only the inputs it reads**, and a mesh
//!   program that hands on more than D3D12 lets one is translated for the pixel
//!   program it draws with ([`super::handed`]). The layer does so only with the
//!   programs that need it.
//! * **The heap is laid out once**, the same on every card: the numbers below,
//!   not the ones the layer picks when its device is made
//!   ([`super::set_view_heap_limit`]).
//!
//! What a table's views read as constants are read through is the same in both:
//! root CBVs that may begin early ([`super::HostShader::promoted_cbvs`]), with
//! the rows between in a dword ([`super::USER_PROMOTED_SHIFTS`]). The
//! renderer's own constants begin on 256 bytes and need no such row, but on an
//! RTX 4090 a root CBV read at rows fixed in the code takes 7 to 24 ns more for
//! each draw that binds it anew than one read at a row the program adds, and a
//! root SRV takes more to read (`docs/notes/constants-bindings.md`).
//!
//! The form is a scope around a translation, as the other variants are
//! ([`super::as_rr_variant`]), so it goes with any of them. Nothing outside the
//! scope changes.

use std::cell::Cell;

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

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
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
    use super::super::HostShader;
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

    /// The bindings of one program in both forms: the renderer is asked for no table of shifts by
    /// slot, and for the same root CBVs.
    #[test]
    fn a_program_in_the_form_asks_for_no_table_of_shifts() {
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
        assert_eq!(shifts(&form), (false, true));

        assert_eq!(form.promoted_cbvs, usual.promoted_cbvs);
        let places: Vec<_> = form
            .promoted_cbvs
            .iter()
            .map(|p| (p.slot, p.entry, p.reach, p.early))
            .collect();
        let table = bindings::TABLE;
        let buffer = (table, bindings::BUFFER, 24, true);
        assert_eq!(places, [buffer, (table, bindings::CONSTANTS, 12, true)]);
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

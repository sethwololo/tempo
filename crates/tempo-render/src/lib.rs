//! The native renderer (docs/notes/native-renderer.md): the engine's functions that wrote the
//! console's commands are replaced by ours, which record host D3D12 at once, with the title's
//! programs translated ahead. The layer (`tempo-gpu`), which translates the console's commands
//! each frame, stays beside it: a run takes one of the two at its start.
//!
//! Four modules, each of which knows only those before it (a test here reads their sources):
//!
//! - [`core`] decides: state, handles, allocators, barriers. No COM, no addresses of the title's,
//!   no threads, no clock, so all of it is tested without a card.
//! - [`d3d12`] executes: the device, queues, lists, heaps and pipelines. It does not know that
//!   there is a game.
//! - [`record`] joins the two: a recorder a context of the engine's.
//! - [`engine`] adapts the title's engine: the only place with addresses and layouts of its
//!   structures.

pub mod core;
pub mod d3d12;
pub mod engine;
pub mod record;

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// Each module and those it may name. The compiler does not hold modules of one crate apart.
    const LAYERS: [(&str, &[&str]); 4] = [
        ("core", &[]),
        ("d3d12", &["core"]),
        ("record", &["core", "d3d12"]),
        ("engine", &["core", "d3d12", "record"]),
    ];

    fn sources(folder: &Path, all: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(folder).expect("a folder of the sources") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, all);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                all.push((path.display().to_string(), text));
            }
        }
    }

    #[test]
    fn a_module_names_only_those_below_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for (layer, may) in LAYERS {
            let mut all = Vec::new();
            sources(&root.join(layer), &mut all);
            assert!(!all.is_empty(), "{layer} has sources");
            for (file, text) in all {
                for (other, _) in LAYERS {
                    let names = text.contains(&format!("crate::{other}"));
                    let allowed = other == layer || may.contains(&other);
                    assert!(!names || allowed, "{file} names {other}");
                }
            }
        }
    }

    /// The deciding half may use the API's plain data (formats, states), never its objects.
    #[test]
    fn the_core_has_no_objects_of_the_api() {
        let mut all = Vec::new();
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/core");
        sources(&folder, &mut all);
        for (file, text) in all {
            for object in [
                "ID3D12",
                "IDXGI",
                "unsafe ",
                // (a clock; a length of time that is handed in is plain data)
                "Instant",
                "SystemTime",
                "std::thread::spawn",
            ] {
                let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                assert!(!code.contains(object), "{file} has {object}");
            }
        }
    }
}

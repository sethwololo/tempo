//! Hashes the translator's own sources into `SOURCES_HASH` (`src/lib.rs`), by which translations
//! kept on disk tell whether this translator made them (`tempo-gpu` `shader_cache`): a rebuild that
//! changed no source keeps them (the fork tempo-amd, 4436f8f1).
//!
//! Every `.rs` file under `src/` is a source but the data files of the rules by hash
//! (`emit/by_hash/*.rs` and `emit/sites/table.rs`, which begin with `// The entries of `): each
//! translation is kept by what of them applies to its program instead (`emit::rules_for`). Hashed
//! here, the sources' text no longer has to be in the program.

use std::path::{Path, PathBuf};

/// What a file of data entries begins with.
const DATA_ENTRIES: &str = "// The entries of ";

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn main() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    println!("cargo:rerun-if-changed={}", src.display());
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let mut named: Vec<(String, PathBuf)> = files
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(&src)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            (name, path)
        })
        .collect();
    named.sort();
    let mut hash = blake3::Hasher::new();
    for (name, path) in &named {
        let text =
            std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if text.starts_with(DATA_ENTRIES) {
            assert!(
                name.starts_with("emit/by_hash/") || name == "emit/sites/table.rs",
                "{name}: data entries outside `emit/by_hash/` and `emit/sites/table.rs`"
            );
            continue;
        }
        // Line ends as written in the repository, whatever the checkout made of them.
        let text = text.replace("\r\n", "\n");
        hash.update(name.as_bytes());
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("sources_hash.rs");
    std::fs::write(&out, format!("{:?}", hash.finalize().as_bytes()))
        .unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

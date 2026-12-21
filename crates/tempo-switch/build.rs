//! Writes the names of the switches the documents list (`docs/switches.md`, `docs/bandaid.md`) into
//! `$OUT_DIR/names.rs`, for `tempo_switch::strangers`: the documents are the one list of the
//! switches (a test of this crate holds them against the sources).

use std::collections::BTreeSet;
use std::path::Path;

fn main() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut names = BTreeSet::new();
    for file in ["switches.md", "bandaid.md"] {
        let path = docs.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("the switches' document {}: {e}", path.display()));
        let bytes = text.as_bytes();
        let mut at = 0;
        while let Some(found) = text[at..].find("TEMPO_") {
            let start = at + found;
            let mut end = start + "TEMPO_".len();
            while end < bytes.len()
                && (bytes[end].is_ascii_uppercase()
                    || bytes[end].is_ascii_digit()
                    || bytes[end] == b'_')
            {
                end += 1;
            }
            let name = text[start..end].trim_end_matches('_');
            let whole = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            if whole && name.len() > "TEMPO_".len() {
                names.insert(name.to_owned());
            }
            at = end;
        }
    }
    let list: String = names.iter().map(|n| format!("    {n:?},\n")).collect();
    let out = Path::new(&std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("names.rs");
    std::fs::write(
        out,
        format!(
            "/// Every switch the documents list, sorted.\nconst NAMES: &[&str] = &[\n{list}];\n"
        ),
    )
    .expect("the list of names");
}

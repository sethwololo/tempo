//! Every `TEMPO_*` variable the sources name is documented, in `docs/switches.md` or, for those
//! merged from bandaid, in `docs/bandaid.md`, and `docs/switches.md` names none they do not. The
//! names not documented yet are in `undocumented.txt`, which may only shrink: a name documented,
//! or no longer read, leaves it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `TEMPO_*` names in `text`: runs of capitals, digits and underscores after `TEMPO_`.
fn names(text: &str, quoted: bool) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(i) = text[at..].find("TEMPO_") {
        let start = at + i;
        let mut end = start + "TEMPO_".len();
        while end < bytes.len()
            && (bytes[end].is_ascii_uppercase()
                || bytes[end].is_ascii_digit()
                || bytes[end] == b'_')
        {
            end += 1;
        }
        let whole = (start == 0 || !bytes[start - 1].is_ascii_alphanumeric())
            && end > start + "TEMPO_".len()
            && !text[..end].ends_with('_');
        let in_quotes = start > 0 && bytes[start - 1] == b'"' && bytes.get(end) == Some(&b'"');
        if whole && (!quoted || in_quotes) {
            found.insert(text[start..end].to_owned());
        }
        at = end;
    }
    found
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a source folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_variable_read_is_documented() {
    let repo = repo();
    let mut files = Vec::new();
    for dir in ["apps", "crates"] {
        sources(&repo.join(dir), &mut files);
    }
    // The names quoted in the sources (a variable is read by its name as a string), but those
    // of tests.
    let mut read = BTreeSet::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("a source file");
        read.extend(
            names(&text, true)
                .into_iter()
                .filter(|n| !n.starts_with("TEMPO_TEST_")),
        );
    }
    let doc = |name: &str| {
        let text = std::fs::read_to_string(repo.join("docs").join(name)).expect(name);
        names(&text, false)
    };
    let listed = doc("switches.md");
    let documented: BTreeSet<String> = listed.union(&doc("bandaid.md")).cloned().collect();
    let known: BTreeSet<String> = include_str!("undocumented.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect();

    let missing: Vec<_> = read
        .iter()
        .filter(|n| !documented.contains(*n) && !known.contains(*n))
        .collect();
    assert!(
        missing.is_empty(),
        "read but not documented (add a row to docs/switches.md): {missing:?}"
    );
    let stale: Vec<_> = listed.difference(&read).collect();
    assert!(
        stale.is_empty(),
        "in docs/switches.md but read nowhere (remove the row): {stale:?}"
    );
    let done: Vec<_> = known
        .iter()
        .filter(|n| documented.contains(*n) || !read.contains(*n))
        .collect();
    assert!(
        done.is_empty(),
        "documented or no longer read: take them out of tests/undocumented.txt: {done:?}"
    );
}

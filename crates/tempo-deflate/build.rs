//! Builds libdeflate's decompression (Eric Biggers, MIT; its COPYING beside its sources) from the source folder
//! `TEMPO_DEFLATE_SRC` names, by default `third-party/libdeflate-1.27` of this workspace: the DEFLATE
//! and zlib decompressors, Adler-32, its utilities and its processors' feature detection (x86 and ARM; the fast paths
//! are chosen at run time, so one binary suits every processor). No compression, no gzip, no CRC-32.
//!
//! With clang where there is one: the program `TEMPO_DEFLATE_CC` names, else a `clang-cl` in the path, else the
//! build's own C compiler. (The library's author tunes its decoder on clang's and gcc's code.)

use std::path::PathBuf;
use std::process::Command;

/// The clang to build with, if any.
fn clang() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("TEMPO_DEFLATE_CC") {
        return Some(PathBuf::from(named));
    }
    let answers = |c: &str| {
        Command::new(c)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    answers("clang-cl").then(|| PathBuf::from("clang-cl"))
}

fn main() {
    let root = std::env::var_os("TEMPO_DEFLATE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("third-party")
                .join("libdeflate-1.27")
        });
    println!("cargo:rerun-if-env-changed=TEMPO_DEFLATE_SRC");
    println!("cargo:rerun-if-env-changed=TEMPO_DEFLATE_CC");
    println!("cargo:rerun-if-changed={}", root.display());
    if !root.join("libdeflate.h").exists() {
        panic!(
            "libdeflate: no sources at {} (set TEMPO_DEFLATE_SRC)",
            root.display()
        );
    }
    let lib = root.join("lib");
    let mut build = cc::Build::new();
    if let Some(clang) = clang() {
        build.compiler(clang);
    }
    build
        .include(&root)
        // (Its atomics, `stdatomic.h`, need C11: `/std:c11` under MSVC.)
        .std("c11")
        .files([
            lib.join("utils.c"),
            lib.join("x86").join("cpu_features.c"),
            lib.join("arm").join("cpu_features.c"),
            lib.join("deflate_decompress.c"),
            lib.join("zlib_decompress.c"),
            lib.join("adler32.c"),
        ])
        .warnings(false)
        .opt_level(2)
        .compile("tempo_deflate");
}

//! Compiles D3D12 Memory Allocator and the layer's two C functions over it (`d3d12ma/`), for
//! `src/texheap.rs`, and the layer's own shaders (`src/hlsl/`, `src/mvfg.hlsl`, `src/nis/`) into
//! DXIL, for `src/hlsl.rs`. Only a Windows target has D3D12.
//!
//! The shaders' compiler is dxc: the one `DXC` names, else on a Windows host the newest of the
//! Windows Kits, else `dxc` on the path (as `apps/tempo/build.rs` finds it for the replacement
//! shaders). Each row of [`PROGRAMS`] is one program: a file, an entry, a profile, and the macros
//! it is compiled with; its DXIL is `$OUT_DIR/hlsl/<name>.dxil`. Flags: `-HV 2018` (the language
//! the texts were written in for the system's older compiler, which they still compile with:
//! `TEMPO_LAYER_FXC`), `-O3`, validation on, which also writes the container's hash (native
//! D3D12 refuses a container without one outside developer mode), `-Qstrip_reflect` and
//! `-Qstrip_debug` (no runtime reads those parts). A program that does not compile fails the
//! build with dxc's words. The texts in `src/hlsl/own/` (`src/own_shaders.rs`) are of a later
//! language, `-HV 2021 -enable-16bit-types`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The macros of a program: name and value.
type Macros = &'static [(&'static str, &'static str)];

/// A program of the layer's: the name of its DXIL, its file under `src/`, its entry, dxc's
/// profile, its macros.
type Program = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Macros,
);

/// NVIDIA Image Scaling's options as `src/sharpen.rs` writes them ahead of the text for the
/// older compiler (`sharpen::source`; a test there holds the two together).
const NIS_SDR: Macros = &[
    ("NIS_SCALER", "0"),
    ("NIS_HDR_MODE", "0"),
    ("NIS_CLAMP_OUTPUT", "1"),
    ("NIS_BLOCK_WIDTH", "32"),
    ("NIS_BLOCK_HEIGHT", "32"),
    ("NIS_THREAD_GROUP_SIZE", "128"),
];
const NIS_HDR: Macros = &[
    ("NIS_SCALER", "0"),
    ("NIS_HDR_MODE", "1"),
    ("NIS_CLAMP_OUTPUT", "0"),
    ("NIS_BLOCK_WIDTH", "32"),
    ("NIS_BLOCK_HEIGHT", "32"),
    ("NIS_THREAD_GROUP_SIZE", "128"),
];

/// The argument clamp's part count, `indirect::SPLIT` (a test there holds the two together).
const INDIRECT: Macros = &[("SPLIT", "4u")];

/// Our own programs name two views of the host's by slot, which differ by the size of its view
/// heap (`src/descriptor/host.rs`: 1,000,000 views where the driver takes no more, else 2^21; a
/// test in `src/own_shaders.rs` holds these to it).
const VIEWS_CAPPED: Macros = &[("NULL_SLOT", "999999u"), ("HEAP_VIEW", "606783u")];
const VIEWS_UNCAPPED: Macros = &[("NULL_SLOT", "2097151u"), ("HEAP_VIEW", "1703935u")];

/// The Ray Reconstruction decode's root signature, `rrdecode::ROOT` (a test there holds the two
/// together).
const RR_DECODE: Macros = &[(
    "RR_ROOT",
    "\"RootConstants(num32BitConstants=20, b0), DescriptorTable(SRV(t0, numDescriptors=7), UAV(u0, numDescriptors=4))\"",
)];

const PROGRAMS: &[Program] = &[
    (
        "plane_corners.corner",
        "hlsl/plane_corners.hlsl",
        "corner",
        "vs_6_0",
        &[],
    ),
    (
        "plane_steps.plane",
        "hlsl/plane_steps.hlsl",
        "plane",
        "ps_6_0",
        &[],
    ),
    (
        "plane_floats.plane",
        "hlsl/plane_floats.hlsl",
        "plane",
        "ps_6_0",
        &[],
    ),
    (
        "card_compare",
        "hlsl/card_compare.hlsl",
        "main",
        "cs_6_0",
        &[],
    ),
    ("card_fetch", "hlsl/card_fetch.hlsl", "main", "cs_6_0", &[]),
    (
        "indirect_clamp",
        "hlsl/indirect_clamp.hlsl",
        "main",
        "cs_6_0",
        INDIRECT,
    ),
    ("rt_decode", "hlsl/rt_decode.hlsl", "main", "cs_6_0", &[]),
    ("rt_inputs", "hlsl/rt_inputs.hlsl", "main", "cs_6_0", &[]),
    (
        "rt_positions",
        "hlsl/rt_positions.hlsl",
        "main",
        "cs_6_0",
        &[],
    ),
    (
        "rt_instances",
        "hlsl/rt_instances.hlsl",
        "main",
        "cs_6_0",
        &[],
    ),
    (
        "rt_triangles",
        "hlsl/rt_triangles.hlsl",
        "main",
        "cs_6_0",
        &[],
    ),
    ("rt_copy", "hlsl/rt_copy.hlsl", "main", "cs_6_0", &[]),
    ("planes.corner", "hlsl/planes.hlsl", "corner", "vs_6_0", &[]),
    ("planes.texel", "hlsl/planes.hlsl", "texel", "ps_6_0", &[]),
    (
        "planes.opacity",
        "hlsl/planes.hlsl",
        "opacity",
        "ps_6_0",
        &[],
    ),
    (
        "planes.composite",
        "hlsl/planes.hlsl",
        "composite",
        "ps_6_0",
        &[],
    ),
    ("postfx.vs", "hlsl/postfx.hlsl", "vs", "vs_6_0", &[]),
    ("postfx.ps", "hlsl/postfx.hlsl", "ps", "ps_6_0", &[]),
    (
        "overlay_glass.vs",
        "hlsl/overlay_glass.hlsl",
        "vs",
        "vs_6_0",
        &[],
    ),
    (
        "overlay_glass.ps",
        "hlsl/overlay_glass.hlsl",
        "ps",
        "ps_6_0",
        &[],
    ),
    (
        "start_screen.vs",
        "hlsl/start_screen.hlsl",
        "vs",
        "vs_6_0",
        &[],
    ),
    (
        "start_screen.ps",
        "hlsl/start_screen.hlsl",
        "ps",
        "ps_6_0",
        &[],
    ),
    (
        "overlay_backdrop.vs",
        "hlsl/overlay_backdrop.hlsl",
        "vs",
        "vs_6_0",
        &[],
    ),
    (
        "overlay_backdrop.ps",
        "hlsl/overlay_backdrop.hlsl",
        "ps",
        "ps_6_0",
        &[],
    ),
    (
        "rr_decode",
        "hlsl/rr_decode.hlsl",
        "tempo_rr_decode",
        "cs_6_0",
        RR_DECODE,
    ),
    (
        "tonemap_bake",
        "hlsl/tonemap_bake.hlsl",
        "main",
        "cs_6_0",
        &[],
    ),
    (
        "rr_outliers",
        "hlsl/rr_outliers.hlsl",
        "main",
        "cs_6_0",
        &[],
    ),
    ("memprobe", "hlsl/memprobe.hlsl", "main", "cs_6_0", &[]),
    ("mvfg.0", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "0")]),
    ("mvfg.1", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "1")]),
    ("mvfg.2", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "2")]),
    ("mvfg.3", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "3")]),
    ("mvfg.4", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "4")]),
    ("mvfg.5", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "5")]),
    ("mvfg.6", "mvfg.hlsl", "main", "cs_6_0", &[("PASS", "6")]),
    (
        "own.ray_batches.capped",
        "hlsl/own/ray_batches.hlsl",
        "main",
        "cs_6_6",
        VIEWS_CAPPED,
    ),
    (
        "own.ray_batches.uncapped",
        "hlsl/own/ray_batches.hlsl",
        "main",
        "cs_6_6",
        VIEWS_UNCAPPED,
    ),
    ("nis.sdr", "nis/NIS_Main.hlsl", "main", "cs_6_0", NIS_SDR),
    ("nis.hdr", "nis/NIS_Main.hlsl", "main", "cs_6_0", NIS_HDR),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=d3d12ma");
    println!("cargo:rerun-if-changed=src/hlsl");
    println!("cargo:rerun-if-changed=src/mvfg.hlsl");
    println!("cargo:rerun-if-changed=src/nis");
    println!("cargo:rerun-if-env-changed=DXC");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include("d3d12ma")
        .file("d3d12ma/D3D12MemAlloc.cpp")
        .file("d3d12ma/shim.cpp")
        .warnings(false)
        .compile("tempo_d3d12ma");
    shaders();
}

/// Every row of [`PROGRAMS`] compiled into `$OUT_DIR/hlsl/`.
fn shaders() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("hlsl");
    std::fs::create_dir_all(&out).expect("the shaders' output folder");
    let dxc = dxc();
    let mut failed = Vec::new();
    for (name, file, entry, profile, macros) in PROGRAMS {
        let from = Path::new("src").join(file);
        let to = out.join(format!("{name}.dxil"));
        if let Err(e) = compile(&dxc, &from, &to, entry, profile, macros) {
            failed.push(e);
        }
        // What the program was compiled with, for the tests that hold a module's constants
        // and its macros together (`hlsl::macros`).
        if !macros.is_empty() {
            let said: Vec<String> = macros.iter().map(|(n, v)| format!("{n}={v}")).collect();
            println!(
                "cargo:rustc-env=TEMPO_HLSL_{}={}",
                name.replace('.', "_").to_uppercase(),
                said.join(";")
            );
        }
    }
    if !failed.is_empty() {
        panic!(
            "the layer's shaders did not compile:\n{}",
            failed.join("\n")
        );
    }
}

fn dxc() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    #[cfg(windows)]
    {
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("x64").join("dxc.exe"))
            .filter(|exe| exe.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return newest;
        }
    }
    "dxc".into()
}

/// One program compiled; written beside the output and renamed, so a reader never sees half a
/// file.
fn compile(
    dxc: &Path,
    from: &Path,
    to: &Path,
    entry: &str,
    profile: &str,
    macros: Macros,
) -> Result<(), String> {
    let part = to.with_extension("dxil.part");
    let mut run = Command::new(dxc);
    let language: &[&str] = if from.parent().is_some_and(|p| p.ends_with("own")) {
        &["-HV", "2021", "-enable-16bit-types"]
    } else {
        &["-HV", "2018"]
    };
    run.args(language).args([
        "-nologo",
        "-T",
        profile,
        "-E",
        entry,
        "-O3",
        "-Qstrip_reflect",
        "-Qstrip_debug",
    ]);
    for (name, value) in macros {
        run.arg("-D").arg(format!("{name}={value}"));
    }
    if let Some(folder) = from.parent() {
        run.arg("-I").arg(folder);
    }
    let run = run.arg(from).arg("-Fo").arg(&part).output().map_err(|e| {
        format!(
            "dxc ({}) did not start: {e}; name the compiler in DXC",
            dxc.display()
        )
    })?;
    if !run.status.success() {
        return Err(format!(
            "{} ({entry}, {profile}):\n{}",
            from.display(),
            String::from_utf8_lossy(&run.stderr)
        ));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

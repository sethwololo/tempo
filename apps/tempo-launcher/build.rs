//! Puts the launcher's resources into its executable (`launcher.rc`): its icon
//! (`tempo-theme`'s `assets/tempo.ico`, the mark on the launcher's body
//! colour) for Explorer, the taskbar and its shortcuts; its application
//! manifest (`launcher.manifest`); and its version, the package's, which
//! Explorer shows in the file's properties.
//!
//! The linker also writes that version and the file's checksum into the PE
//! header, which it otherwise leaves at 0.0 and 0, and marks the launcher to
//! load the libraries it imports from the system's folder alone
//! (`/DEPENDENTLOADFLAG:0x800`, `LOAD_LIBRARY_SEARCH_SYSTEM32`): the launcher
//! sits beside `tempo.exe`, where mods leave their own `winmm.dll`,
//! `dxgi.dll` or `version.dll` for the game to load, and Windows looks in an
//! executable's folder first. Its `main` limits the loads made after the
//! start the same way (`only_system_libraries`). The C runtime the launcher
//! imports (`VCRUNTIME140.dll`) comes from the system's folder too: a copy
//! beside the launcher no longer serves it. From funk-larp v1.8.0 (its
//! 269de6f, `launcher/src-tauri/build.rs`), which has it from VODKA v0.8.1
//! (its 1b58668); both link the C runtime into the executable.

fn main() {
    println!("cargo:rerun-if-changed=launcher.rc");
    println!("cargo:rerun-if-changed=launcher.manifest");
    println!("cargo:rerun-if-changed=../../crates/tempo-theme/assets/tempo.ico");
    let (major, minor, patch) = (
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    );
    let macros = [
        format!("TEMPO_MAJOR={major}"),
        format!("TEMPO_MINOR={minor}"),
        format!("TEMPO_PATCH={patch}"),
        format!("TEMPO_VERSION={}", env!("CARGO_PKG_VERSION")),
    ];
    embed_resource::compile("launcher.rc", &macros)
        .manifest_required()
        .expect("the launcher's resources");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/VERSION:{major}.{minor}");
        println!("cargo:rustc-link-arg-bins=/RELEASE");
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}

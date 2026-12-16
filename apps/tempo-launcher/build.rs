//! Puts the launcher's resources into its executable (`launcher.rc`): its icon
//! (`tempo-theme`'s `assets/tempo.ico`, the mark on the launcher's body
//! colour) for Explorer, the taskbar and its shortcuts; its application
//! manifest (`launcher.manifest`); and its version, the package's, which
//! Explorer shows in the file's properties.
//!
//! The linker also writes that version and the file's checksum into the PE
//! header, which it otherwise leaves at 0.0 and 0.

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
    }
}

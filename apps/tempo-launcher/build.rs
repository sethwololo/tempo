//! Puts the launcher's icon (`tempo-theme`'s `assets/tempo.ico`, the mark on
//! the launcher's body colour) into its executable, for Explorer, the taskbar
//! and its shortcuts.

fn main() {
    println!("cargo:rerun-if-changed=launcher.rc");
    println!("cargo:rerun-if-changed=../../crates/tempo-theme/assets/tempo.ico");
    embed_resource::compile("launcher.rc", embed_resource::NONE)
        .manifest_required()
        .expect("the launcher's icon resource");
}

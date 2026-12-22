//! Gives `fstack.exe` its icon. GPUI takes a window's icon from the same resource, number 1.

fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    embed_resource::compile("icon.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("icon.rc compiles");
}

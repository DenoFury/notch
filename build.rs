fn main() {
    println!("cargo:rerun-if-changed=assets/notch.rc");
    println!("cargo:rerun-if-changed=assets/notch.ico");
    println!("cargo:rerun-if-changed=assets/notch.manifest");
    // only needed while recording the screen or in Setup, so not loaded at every start
    for dll in ["d3d11.dll", "mfplat.dll", "mfreadwrite.dll", "comctl32.dll"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // DLLs only come from Windows' own folder, never from the folder the program (or Setup) is in
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    embed_resource::compile("assets/notch.rc", [format!("VERSION_TEXT=\"{v}\""), format!("VERSION_NUMBERS={},0", v.replace('.', ","))]).manifest_required().unwrap();
}

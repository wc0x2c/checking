//! Puts the icon in the Windows binary.

fn main() {
    println!("cargo::rerun-if-changed=icon");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").expect("Cargo sets the target OS");
    if target_os == "windows" {
        embed_resource::compile(
            "icon/checking.rc",
            embed_resource::ParamsIncludeDirs(["icon"]),
        )
        .manifest_required()
        .expect("a resource compiler must be installed, because gpui also needs one");
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/termite.rc");
    println!("cargo:rerun-if-changed=assets/Termite.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile(
            "assets/termite.rc",
            embed_resource::ParamsIncludeDirs(["assets"]),
        )
        .manifest_optional()
        .unwrap();
    }
}

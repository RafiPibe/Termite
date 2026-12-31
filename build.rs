use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/termite.rc");
    println!("cargo:rerun-if-changed=assets/Termite.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let major = std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".to_string());
        let minor = std::env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".to_string());
        let patch = std::env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".to_string());
        let pkg_version =
            std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| format!("{major}.{minor}.{patch}"));
        let numeric_version = format!("{major},{minor},{patch},0");
        let dotted_version = format!("{major}.{minor}.{patch}.0");

        let rc_contents = format!(
            r#"1 ICON "Termite.ico"

1 VERSIONINFO
FILEVERSION {numeric_version}
PRODUCTVERSION {numeric_version}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Termite"
            VALUE "FileDescription", "Termite GPU-accelerated terminal"
            VALUE "FileVersion", "{dotted_version}"
            VALUE "InternalName", "termite"
            VALUE "OriginalFilename", "termite.exe"
            VALUE "ProductName", "Termite"
            VALUE "ProductVersion", "{pkg_version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
        );

        let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR must be set"));
        let generated_rc = out_dir.join("termite.rc");
        std::fs::write(&generated_rc, rc_contents).expect("failed to write generated termite.rc");

        embed_resource::compile(&generated_rc, embed_resource::ParamsIncludeDirs(["assets"]))
            .manifest_optional()
            .unwrap();
    }
}

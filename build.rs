use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    println!("cargo:rustc-env=SNOWTALE_VERSION={version}");

    let mut parts = version.split('.');
    let major = parts.next().unwrap_or("0");
    let minor = parts.next().unwrap_or("0");
    let patch_digits: String = parts
        .next()
        .unwrap_or("0")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let patch = if patch_digits.is_empty() {
        "0"
    } else {
        patch_digits.as_str()
    };

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = manifest
        .join("assets/app.ico")
        .display()
        .to_string()
        .replace('\\', "/");

    let rc = format!(
        r#"1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "SnowTale Contributors\0"
            VALUE "FileDescription", "SnowTale for Windows\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "snowtale-win\0"
            VALUE "LegalCopyright", "MIT License\0"
            VALUE "OriginalFilename", "snowtale-win.exe\0"
            VALUE "ProductName", "SnowTale\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out.join("snowtale.rc");
    std::fs::write(&rc_path, rc).expect("write snowtale.rc");

    if let embed_resource::CompilationResult::Failed(msg) =
        embed_resource::compile(&rc_path, embed_resource::NONE)
    {
        panic!("failed to compile snowtale.rc: {msg}");
    }
}

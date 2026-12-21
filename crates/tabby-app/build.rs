include!("../../build_version.rs");

fn main() {
    emit_rabby_version_env();
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        println!("cargo:rustc-link-arg=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg=/ENTRY:mainCRTStartup");
        println!("cargo:rerun-if-changed=resources/rabby-terminal.rc");
        println!("cargo:rerun-if-changed=../../assets/icons/app/icon.ico");
        embed_resource::compile(
            "resources/rabby-terminal.rc",
            embed_resource::NONE,
        )
        .manifest_optional()
        .unwrap();
    }
}

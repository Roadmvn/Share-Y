fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/main.slint", config)
        .expect("Cannot build the ShareY interface");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/ShareY.ico");
        println!("cargo:rerun-if-changed=assets/app.manifest");
        winresource::WindowsResource::new()
            .set("FileDescription", "ShareY")
            .set("ProductName", "ShareY")
            .set_icon("assets/ShareY.ico")
            .set_manifest_file("assets/app.manifest")
            .compile()
            .expect("Cannot build Windows resources");
    }
}

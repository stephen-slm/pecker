fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/pecker.rc");
        println!("cargo:rerun-if-changed=assets/pecker.ico");
        embed_resource::compile("assets/pecker.rc", embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the app icon");
    }
}

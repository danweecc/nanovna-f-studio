fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/studio.ico");
        println!("cargo:rerun-if-changed=packaging/windows/studio.rc");
        embed_resource::compile("packaging/windows/studio.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Studio icon");
    }
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/kit.rc");
        println!("cargo:rerun-if-changed=windows/kit.ico");
        embed_resource::compile("windows/kit.rc", embed_resource::NONE)
            .manifest_required()
            .expect("could not embed the Kit window icon");
    }
}

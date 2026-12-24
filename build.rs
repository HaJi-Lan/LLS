fn main() {
    println!("cargo:rerun-if-changed=assets/branding/lls.rc");
    println!("cargo:rerun-if-changed=assets/branding/lls.ico");
    embed_resource::compile_for("assets/branding/lls.rc", ["LLS"], embed_resource::NONE)
        .manifest_required()
        .expect("failed to embed the Windows application icon");
}

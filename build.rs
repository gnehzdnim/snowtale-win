fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    if let embed_resource::CompilationResult::Failed(msg) =
        embed_resource::compile("app.rc", embed_resource::NONE)
    {
        panic!("failed to compile app.rc: {msg}");
    }
}

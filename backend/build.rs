use std::path::Path;

fn main() {
    // rust-embed needs the folder to exist at compile time. When the frontend
    // has not been built yet we create an empty dist/ so the daemon still
    // compiles; it then answers with a clear "web UI not built" message.
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/dist");
    if !dist.exists() {
        std::fs::create_dir_all(&dist).expect("failed to create frontend/dist");
    }
    println!("cargo:rerun-if-changed=../frontend/dist");
    println!("cargo:rerun-if-changed=migrations");
}

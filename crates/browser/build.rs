fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("wasi") {
        // A runaway job must not grow its Rust heap to the full wasm32 address space.
        println!("cargo:rustc-link-arg=--max-memory=536870912");
    }
}

// A WASI command, invoked once inside each isolated browser job.
#[cfg(target_os = "wasi")]
mod wasm;
#[cfg(target_os = "wasi")]
fn main() {
    wasm::run()
}
#[cfg(not(target_os = "wasi"))]
fn main() {
    eprintln!("Build this worker for wasm32-wasip1.");
}

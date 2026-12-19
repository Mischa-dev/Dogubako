//! `cargo run -p dogubako-markup --example convert -- FROM TO FILE [--standalone]`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = dogubako_markup::Reader::named(&a[1]).expect("reader");
    let w = dogubako_markup::Writer::named(&a[2]).expect("writer");
    let input = std::fs::read(&a[3]).expect("input");
    let opts = dogubako_markup::Options {
        standalone: a.iter().any(|x| x == "--standalone"),
        fallback_title: "doc".into(),
    };
    match dogubako_markup::convert(&input, r, w, &opts) {
        Ok(s) => {
            use std::io::Write;
            std::io::stdout().write_all(&s).unwrap()
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}

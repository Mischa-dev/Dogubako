use hayro::hayro_interpret::hayro_syntax::Pdf;
use std::sync::Arc;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let data = Arc::new(std::fs::read(&args[1]).unwrap());
    let pdf = Pdf::new(data).unwrap();
    let layout = args.get(2).is_some_and(|a| a == "layout");
    let mode = if layout {
        dogubako_pdf_text::Mode::Layout
    } else {
        dogubako_pdf_text::Mode::Reading
    };
    print!(
        "{}",
        dogubako_pdf_text::extract(&pdf, 1, u32::MAX, mode, |_, _| true)
    );
}

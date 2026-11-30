use dogubako_core::prelude::*;
pub(crate) use dogubako_core::wasm_poppler::PopplerCommands;
use std::path::Path;

pub async fn page_count(ctx: &ToolContext, path: &Path) -> ToolResult<u32> {
    let info = ctx
        .command_sibling("poppler", "pdfinfo")?
        .arg(path)
        .run()
        .await?;
    info.stdout_text()
        .lines()
        .find_map(|l| l.strip_prefix("Pages:")?.trim().parse().ok())
        .ok_or_else(|| ToolError::input("could not determine the PDF page count"))
}

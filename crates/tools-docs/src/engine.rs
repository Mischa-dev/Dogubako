//! Choosing between our own PDF code and qpdf while qpdf is phased out.

/// Whether `DOGUBAKO_PDF_ENGINE=qpdf` asks for qpdf and qpdf is installed.
/// Kept for one release after a tool moves to our own code. Never in the
/// browser.
#[cfg(not(target_os = "wasi"))]
pub fn qpdf_asked(ctx: &dogubako_core::prelude::ToolContext) -> bool {
    ctx.command("qpdf").is_ok()
        && std::env::var("DOGUBAKO_PDF_ENGINE").is_ok_and(|v| v.eq_ignore_ascii_case("qpdf"))
}

/// Run `$builtin(&ctx, &params)` off the async runtime, or the qpdf version
/// `$qpdf(&ctx, &params).await` when [`qpdf_asked`].
macro_rules! dispatch {
    ($ctx:ident, $p:ident, $builtin:path, $qpdf:path) => {{
        #[cfg(not(target_os = "wasi"))]
        if $crate::engine::qpdf_asked(&$ctx) {
            return $qpdf(&$ctx, &$p).await;
        }
        let c = $ctx.clone();
        $ctx.blocking(move || $builtin(&c, &$p)).await
    }};
}
pub(crate) use dispatch;

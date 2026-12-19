//! Readers: source formats into a [`crate::Doc`].

pub mod csv;
pub mod docx;
pub mod epub;
pub mod html;
pub mod ipynb;
pub mod markdown;
pub(crate) mod mathml;
pub mod odt;
mod omml;

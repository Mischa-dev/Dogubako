//! Jupyter notebooks: Markdown cells as Markdown, code cells as code blocks
//! followed by their text output.

use crate::read::markdown::{self, Flavor};
use crate::util::normalize;
use crate::{Block, Doc, Error, Inline};
use serde_json::Value;

fn source(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

pub fn read(input: &[u8]) -> Result<Doc, Error> {
    let nb: Value = serde_json::from_slice(input)
        .map_err(|e| Error::Input(format!("not a Jupyter notebook: {e}")))?;
    let cells = nb["cells"]
        .as_array()
        .ok_or_else(|| Error::Input("not a Jupyter notebook: no cells".into()))?;
    let lang = nb["metadata"]["language_info"]["name"]
        .as_str()
        .or_else(|| nb["metadata"]["kernelspec"]["language"].as_str())
        .unwrap_or("python")
        .to_string();
    let mut doc = Doc::default();
    if let Some(t) = nb["metadata"]["title"].as_str() {
        doc.meta.title = Some(normalize(vec![Inline::Text(t.into())]));
    }
    for cell in cells {
        let src = source(&cell["source"]);
        match cell["cell_type"].as_str() {
            Some("markdown") => {
                let d = markdown::read(&src, Flavor::Pandoc);
                doc.blocks.push(Block::Div {
                    class: "cell markdown".into(),
                    blocks: d.blocks,
                });
            }
            Some("code") => {
                let mut blocks = vec![Block::Code {
                    lang: lang.clone(),
                    text: src.trim_end_matches('\n').to_string(),
                }];
                for out in cell["outputs"].as_array().into_iter().flatten() {
                    let text = match out["output_type"].as_str() {
                        Some("stream") => source(&out["text"]),
                        Some("execute_result" | "display_data") => {
                            source(&out["data"]["text/plain"])
                        }
                        Some("error") => source(&out["traceback"]),
                        _ => String::new(),
                    };
                    let text = text.trim_end_matches('\n');
                    if !text.is_empty() {
                        blocks.push(Block::Code {
                            lang: String::new(),
                            text: text.to_string(),
                        });
                    }
                }
                doc.blocks.push(Block::Div {
                    class: "cell code".into(),
                    blocks,
                });
            }
            Some("raw") if !src.trim().is_empty() => doc.blocks.push(Block::Code {
                lang: String::new(),
                text: src,
            }),
            _ => {}
        }
    }
    crate::util::assign_ids(&mut doc.blocks);
    Ok(doc)
}

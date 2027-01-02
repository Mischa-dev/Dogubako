use dogubako_core::params::{validate, FileResolver};
use dogubako_core::policy::FsPolicy;
use dogubako_core::prelude::*;
use dogubako_core::tool::ProgressEvent;
use serde::Deserialize;
use serde_json::Map;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Deserialize)]
struct ChosenFile {
    name: String,
    slot: u32,
}

#[derive(Deserialize)]
struct Request {
    id: String,
    params: Map<String, Value>,
    files: HashMap<String, ChosenFile>,
    #[serde(default)]
    roots: Vec<PathBuf>,
}

impl FileResolver for Request {
    fn resolve(&self, param: &str, value: &str) -> ToolResult<InputFile> {
        let chosen = self.files.get(value).ok_or_else(|| {
            ToolError::invalid(param, "select the file again in this browser session")
        })?;
        // Codecs sometimes use a file extension to select a demuxer. The
        // synthetic slot, never the user's filename, identifies the input.
        let mut path = PathBuf::from(format!("/input/{}", chosen.slot));
        if let Some((_, ext)) = chosen.name.rsplit_once('.') {
            if (1..=12).contains(&ext.len()) && ext.bytes().all(|c| c.is_ascii_alphanumeric()) {
                path.set_extension(ext);
            }
        }
        Ok(InputFile {
            name: chosen.name.clone(),
            path,
        })
    }
}

#[link(wasm_import_module = "dogubako")]
extern "C" {
    fn report_progress(fraction: f32, message: *const u8, length: usize);
}

fn progress(event: ProgressEvent) {
    let message = event.message.as_deref().unwrap_or_default();
    // The host reads the UTF-8 slice synchronously, while the event owns it.
    unsafe {
        report_progress(
            event.fraction.unwrap_or(-1.0),
            message.as_ptr(),
            message.len(),
        )
    };
}

fn execute() -> ToolResult<Value> {
    let mut tools = dogubako_tools_text::tools();
    tools.extend(dogubako_tools_net::tools());
    tools.extend(dogubako_tools_files::tools());
    tools.extend(dogubako_tools_docs::tools());
    tools.extend(dogubako_tools_image::tools());
    tools.extend(dogubako_tools_media::tools());
    // The same catalog as the native registry (see `dogubako_core::merged`).
    let tools = dogubako_core::merged::merge(tools);
    if std::env::args().nth(1).as_deref() == Some("catalog") {
        return Ok(json!(tools
            .iter()
            .map(|tool| tool.spec())
            .collect::<Vec<_>>()));
    }
    let mut request: Request = serde_json::from_slice(&std::fs::read("/job/request.json")?)?;
    if let Some(id) = dogubako_core::aliases::apply(&request.id, &mut request.params) {
        request.id = id.to_string();
    }
    let tool = tools
        .iter()
        .find(|t| t.spec().id == request.id)
        .ok_or_else(|| ToolError::NotFound {
            id: request.id.clone(),
        })?;
    let params = validate(
        tool.spec(),
        &request.params,
        &request,
        &FsPolicy::roots(request.roots.clone()),
    )?;
    let ctx = ToolContext::browser("/tmp".into(), "/output".into(), Arc::new(progress));
    let output = futures::executor::block_on(tool.run(ctx, params))?;
    Ok(serde_json::to_value(output)?)
}

pub fn run() {
    // JSON is kept separate from the files so a binary input/output is never
    // expanded into a base64 string or JSON number array.
    let reply = match execute() {
        Ok(output) => json!({ "output": output }),
        Err(error) => json!({ "error": error, "message": error.to_string() }),
    };
    let bytes = serde_json::to_vec(&reply).expect("serialize job result");
    std::fs::write("/job/result.json", bytes).expect("write job result");
}

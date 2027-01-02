//! The one shared model runner behind Dogubako's AI tools
//! (docs/decisions/2027-01-02-engine-questions.md, decision 2).
//!
//! Every tool that runs a neural network hands an ONNX file and its input
//! tensors to [`run`]. Sessions are built once per model file and kept, so a
//! batch of images pays the model load once. On macOS the runner asks Core ML
//! first (GPU and Neural Engine) and ONNX Runtime falls back to the CPU for
//! any operator Core ML can't take.
//!
//! The browser edition will use ONNX Runtime Web with the same model files.

use dogubako_core::prelude::*;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// A dense f32 tensor: its shape and its values in row-major order.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor32 {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

impl Tensor32 {
    pub fn new(shape: Vec<usize>, data: Vec<f32>) -> ToolResult<Self> {
        let n: usize = shape.iter().product();
        if n != data.len() {
            return Err(ToolError::failed(format!(
                "tensor shape {shape:?} needs {n} values, got {}",
                data.len()
            )));
        }
        Ok(Tensor32 { shape, data })
    }
}

fn env() -> ToolResult<&'static ort::environment::Environment> {
    static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        ort::init()
            .with_name("dogubako")
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| ToolError::failed(format!("could not start the model runner: {e}")))
}

type Shared = Arc<Mutex<Session>>;

fn sessions() -> &'static Mutex<HashMap<PathBuf, Shared>> {
    static S: OnceLock<Mutex<HashMap<PathBuf, Shared>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn load(model: &Path) -> ToolResult<Shared> {
    let key = model.to_path_buf();
    if let Some(s) = sessions().lock().unwrap().get(&key) {
        return Ok(s.clone());
    }
    let fail = |e: ort::Error| {
        ToolError::failed(format!(
            "could not load the model {}: {e}",
            model.file_name().unwrap_or_default().to_string_lossy()
        ))
    };
    let mut b = Session::builder(env()?)
        .map_err(fail)?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| fail(e.into()))?;
    #[cfg(target_os = "macos")]
    {
        use ort::ep::CoreML;
        b = b
            .with_execution_providers([CoreML::default().build()])
            .map_err(|e| fail(e.into()))?;
    }
    let session = Arc::new(Mutex::new(b.commit_from_file(model).map_err(fail)?));
    sessions().lock().unwrap().insert(key, session.clone());
    Ok(session)
}

/// Run `model` on `inputs` (in the model's input order) and return every
/// output as f32. Blocking: call it from the blocking pool.
pub fn run(model: &Path, inputs: Vec<Tensor32>) -> ToolResult<Vec<Tensor32>> {
    let session = load(model)?;
    let mut session = session.lock().unwrap();
    if inputs.len() != session.inputs().len() {
        return Err(ToolError::failed(format!(
            "the model takes {} inputs, got {}",
            session.inputs().len(),
            inputs.len()
        )));
    }
    let names: Vec<String> = session
        .inputs()
        .iter()
        .map(|i| i.name().to_string())
        .collect();
    let mut values = Vec::with_capacity(inputs.len());
    for (name, t) in names.into_iter().zip(inputs) {
        let shape: Vec<i64> = t.shape.iter().map(|&d| d as i64).collect();
        let v = Tensor::from_array((shape, t.data))
            .map_err(|e| ToolError::failed(format!("input {name}: {e}")))?;
        values.push((name, v.into_dyn()));
    }
    let outputs = session
        .run(values)
        .map_err(|e| ToolError::failed(format!("the model failed: {e}")))?;
    let mut out = vec![];
    for (name, v) in outputs.iter() {
        let (shape, data) = v
            .try_extract_tensor::<f32>()
            .map_err(|e| ToolError::failed(format!("output {name}: {e}")))?;
        out.push(Tensor32 {
            shape: shape.iter().map(|&d| d.max(0) as usize).collect(),
            data: data.to_vec(),
        });
    }
    Ok(out)
}

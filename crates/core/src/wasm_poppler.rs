//! Adapter for the Poppler utilities packaged in the static web application.
use crate::prelude::*;
use std::ffi::OsStr;

#[link(wasm_import_module = "dogubako")]
extern "C" {
    fn run_poppler() -> i32;
}

pub trait PopplerCommands {
    fn command(&self, id: &str) -> ToolResult<Command>;
    fn command_sibling(&self, id: &str, name: &str) -> ToolResult<Command>;
}

impl PopplerCommands for ToolContext {
    fn command(&self, id: &str) -> ToolResult<Command> {
        let program = match id {
            "poppler" => "pdftoppm",
            "qpdf" => "qpdf",
            _ => return Err(ToolError::unsupported("unknown PDF program")),
        };
        Ok(Command::new(program))
    }

    fn command_sibling(&self, id: &str, name: &str) -> ToolResult<Command> {
        if id == "poppler" && matches!(name, "pdftotext" | "pdfimages" | "pdfinfo" | "pdffonts") {
            Ok(Command::new(name))
        } else {
            Err(ToolError::unsupported(format!(
                "{name} is unavailable in the browser"
            )))
        }
    }
}

pub struct Command {
    program: String,
    args: Vec<String>,
    accepted: Vec<i32>,
}

pub struct Output {
    pub exit_code: Option<i32>,
    pub stderr: String,
    stdout: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }

    pub fn stdout_text(&self) -> String {
        self.stdout.clone()
    }
}

impl Command {
    fn new(program: &str) -> Self {
        Self {
            program: program.into(),
            args: vec![],
            accepted: vec![0],
        }
    }

    pub fn arg(mut self, value: impl AsRef<OsStr>) -> Self {
        self.args
            .push(value.as_ref().to_string_lossy().into_owned());
        self
    }

    pub fn args<S: AsRef<OsStr>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.args.extend(
            args.into_iter()
                .map(|s| s.as_ref().to_string_lossy().into_owned()),
        );
        self
    }

    pub fn arg_if(self, yes: bool, value: impl AsRef<OsStr>) -> Self {
        if yes {
            self.arg(value)
        } else {
            self
        }
    }

    pub fn ok_codes(mut self, codes: &[i32]) -> Self {
        self.accepted.extend_from_slice(codes);
        self
    }

    pub async fn run(self) -> ToolResult<Output> {
        let req = json!({ "program": self.program, "args": self.args });
        std::fs::write("/job/poppler.json", serde_json::to_vec(&req)?)?;
        // SAFETY: no pointers cross the boundary. Both sides share a private, in-memory filesystem.
        let code = unsafe { run_poppler() };
        let stderr = std::fs::read_to_string("/job/poppler.stderr")?;
        if !self.accepted.contains(&code) {
            return Err(ToolError::External {
                program: self.program,
                exit_code: Some(code),
                stderr,
            });
        }
        Ok(Output {
            exit_code: Some(code),
            stdout: std::fs::read_to_string("/job/poppler.stdout")?,
            stderr,
        })
    }
}

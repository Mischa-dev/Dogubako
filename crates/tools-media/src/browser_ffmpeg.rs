//! Execute only the two bundled media programs inside the browser worker.
//! The worker reads this request and writes its reply inside the private job
//! directory. Media bytes stay in the two engines' in-memory filesystems.
use dogubako_core::prelude::*;
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

#[link(wasm_import_module = "dogubako")]
extern "C" {
    fn run_media() -> i32;
}

pub(crate) trait MediaCommands {
    fn command(&self, program: &'static str) -> ToolResult<BrowserCommand>;
}

impl MediaCommands for ToolContext {
    fn command(&self, program: &'static str) -> ToolResult<BrowserCommand> {
        if !matches!(program, "ffmpeg" | "ffprobe") {
            return Err(ToolError::unsupported("unknown browser media program"));
        }
        Ok(BrowserCommand {
            program,
            args: Vec::new(),
            cwd: PathBuf::from("/tmp"),
            timeout: Duration::from_secs(4 * 3600),
            on_stdout: None,
            on_stderr: None,
        })
    }
}

// Reuse the font already embedded by the Rust image tools. libass and
// drawtext cannot use fonts installed on the browser's host.
pub(crate) fn prepare_font() -> ToolResult<()> {
    let directory = std::path::Path::new("/tmp/fonts");
    fs::create_dir_all(directory)?;
    let path = directory.join("DejaVuSans.ttf");
    if !path.exists() {
        fs::write(
            path,
            include_bytes!("../../tools-image/assets/DejaVuSans.ttf"),
        )?;
    }
    Ok(())
}

type LineFn = Box<dyn FnMut(&str) + Send>;

pub(crate) struct BrowserCommand {
    program: &'static str,
    args: Vec<String>,
    cwd: PathBuf,
    timeout: Duration,
    on_stdout: Option<LineFn>,
    on_stderr: Option<LineFn>,
}

pub(crate) struct Output {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn success(&self) -> bool {
        self.exit_code == 0
    }
}

impl BrowserCommand {
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_string_lossy().into_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args.extend(
            args.into_iter()
                .map(|arg| arg.as_ref().to_string_lossy().into_owned()),
        );
        self
    }

    pub fn current_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.cwd = path.into();
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn on_stdout_line(mut self, callback: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_stdout = Some(Box::new(callback));
        self
    }

    pub fn on_stderr_line(mut self, callback: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_stderr = Some(Box::new(callback));
        self
    }

    pub async fn run_unchecked(mut self) -> ToolResult<Output> {
        let args = if self.program == "ffmpeg" {
            crate::ffmpeg::browser_safe_args(std::mem::take(&mut self.args))
        } else {
            std::mem::take(&mut self.args)
        };
        let request = json!({
            "program": self.program, "args": args, "cwd": self.cwd,
            "timeout_ms": self.timeout.as_millis().min(i32::MAX as u128) as u32,
        });
        fs::write("/job/media.json", serde_json::to_vec(&request)?)?;
        // SAFETY: the import accepts no pointers. All data crosses via job-local files.
        let exit_code = unsafe { run_media() };
        let stdout = fs::read("/job/media.stdout")?;
        let stderr = fs::read_to_string("/job/media.stderr")?;
        if let Some(callback) = &mut self.on_stdout {
            String::from_utf8_lossy(&stdout).lines().for_each(callback);
        }
        if let Some(callback) = &mut self.on_stderr {
            stderr.lines().for_each(callback);
        }
        Ok(Output {
            exit_code,
            stdout,
            stderr,
        })
    }

    pub async fn run(self) -> ToolResult<Output> {
        let program = self.program;
        let out = self.run_unchecked().await?;
        if !out.success() {
            return Err(ToolError::External {
                program: program.to_string(),
                exit_code: Some(out.exit_code),
                stderr: out.stderr,
            });
        }
        Ok(out)
    }
}

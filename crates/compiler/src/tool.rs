use crate::{artifact::TempDir, CompileError, Result};
use serde::Serialize;
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Serialize)]
pub struct ToolOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub json: Option<Value>,
}
pub struct ExternalToolRunner {
    pub timeout: Duration,
}

impl ExternalToolRunner {
    pub fn run(
        &self,
        program: &Path,
        args: &[impl AsRef<OsStr>],
        cwd: &Path,
    ) -> Result<ToolOutput> {
        let name = program
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "cmd" | "pwsh" | "powershell"
        ) || program.extension().is_some_and(|s| {
            matches!(
                s.to_string_lossy().to_ascii_lowercase().as_str(),
                "cmd" | "bat"
            )
        }) {
            return Err(CompileError::new("shell_forbidden", name));
        }
        let dir = TempDir::new(&std::env::temp_dir())?;
        let stdout = dir.0.join("stdout");
        let stderr = dir.0.join("stderr");
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(File::create(&stdout)?)
            .stderr(File::create(&stderr)?)
            .env_clear();
        for key in ["PATH", "SystemRoot", "LANG"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command.spawn()?;
        let start = Instant::now();
        let status = loop {
            let too_large = [&stdout, &stderr]
                .iter()
                .any(|p| fs::metadata(p).is_ok_and(|m| m.len() > 16 * 1024 * 1024));
            if start.elapsed() >= self.timeout || too_large {
                #[cfg(unix)]
                // process_group(0) creates a new group owned by this child.
                unsafe {
                    libc::killpg(child.id() as i32, libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(CompileError::new(
                    if too_large {
                        "tool_output_limit"
                    } else {
                        "tool_timeout"
                    },
                    name,
                ));
            }
            if let Some(status) = child.try_wait()? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let read = |p| fs::read(p).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let stdout = read(stdout)?;
        Ok(ToolOutput {
            code: status.code(),
            json: serde_json::from_str(&stdout).ok(),
            stdout,
            stderr: read(stderr)?,
        })
    }
}

use crate::{CompileError, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use studio_actor_pack::pack;
use studio_delivery::pack::Files;

pub(crate) struct TempDir(pub PathBuf);
impl TempDir {
    pub fn new(parent: &Path) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(parent)?;
        loop {
            let dir = parent.join(format!(
                ".tickstage-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn relative(path: &str) -> Result<()> {
    if path.contains(['\\', ':', '\0']) || path.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return Err(CompileError::new("invalid_path", path));
    }
    Ok(())
}

#[derive(Default)]
pub struct ArtifactWriter {
    files: Files,
}

impl ArtifactWriter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn write(&mut self, path: &str, data: impl Into<Vec<u8>>) -> Result<()> {
        relative(path)?;
        let data = data.into();
        if let Some(old) = self.files.get(path) {
            if old != &data {
                return Err(CompileError::new("resource_conflict", path));
            }
        } else {
            self.files.insert(path.to_owned(), data);
        }
        Ok(())
    }
    pub fn json(&mut self, path: &str, value: &impl serde::Serialize) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(value)?;
        bytes.push(b'\n');
        self.write(path, bytes)
    }
    pub fn zip(&mut self, path: &str, files: &Files) -> Result<Value> {
        for name in files.keys() {
            relative(name)?;
        }
        let bytes = pack::zip(files);
        let hashes = pack::hashes(&bytes);
        self.write(path, bytes)?;
        Ok(hashes)
    }
    pub fn merge_packs(base: &Files, added: &Files, description: &str) -> Result<Files> {
        let (merged, report) = pack::merge(base, added, description);
        merged.ok_or_else(|| CompileError::new("resource_conflict", report.to_json().to_string()))
    }
    pub fn ledger(&self) -> BTreeMap<String, Value> {
        self.files
            .iter()
            .map(|(p, b)| (p.clone(), pack::hashes(b)))
            .collect()
    }
    pub fn files(&self) -> &Files {
        &self.files
    }
    pub fn publish(&self, dir: &Path) -> Result<()> {
        let parent = dir
            .parent()
            .ok_or_else(|| CompileError::new("invalid_path", dir.display().to_string()))?;
        let stage = TempDir::new(parent)?;
        for (name, bytes) in &self.files {
            let p = stage.0.join(name);
            fs::create_dir_all(p.parent().unwrap())?;
            fs::write(p, bytes)?;
        }
        if dir.is_symlink() || (dir.exists() && !dir.is_dir()) {
            return Err(CompileError::new("invalid_path", dir.display().to_string()));
        }
        if dir.exists() {
            if fs::read_dir(dir)?.next().is_some() && !dir.join("compile-report.json").is_file() {
                return Err(CompileError::new(
                    "unmanaged_output",
                    dir.display().to_string(),
                ));
            }
            exchange(&stage.0, dir)?;
        } else {
            fs::rename(&stage.0, dir)?;
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self, mut report: Value) -> Result<()> {
        report["files"] = json!(self.ledger());
        self.json("compile-report.json", &report)?;
        let digest = pack::sha256_hex(&self.files["compile-report.json"]);
        self.write("compile-report.sha256", format!("{digest}\n"))
    }
}

// A pair of renames would temporarily remove the last successful delivery.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // Both C strings live until the system call returns.
    #[cfg(target_os = "macos")]
    let rc = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
    #[cfg(target_os = "linux")]
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn exchange(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "atomic directory exchange unavailable",
    ))
}

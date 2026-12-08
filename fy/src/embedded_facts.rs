//! License-selected host data, read exclusively through SpData.
//! Private temporary roots preserve SpData's file-based facts request contract.
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/host_facts.rs"));
static ROOT: OnceLock<Result<PathBuf, String>> = OnceLock::new();

#[cfg(unix)]
fn mode(path: &Path, value: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(value))
}

#[cfg(not(unix))]
fn mode(_: &Path, _: u32) -> std::io::Result<()> { Ok(()) }

fn writable(path: &Path) {
    let _ = mode(path, 0o700);
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry.path().is_dir() { writable(&entry.path()); }
        }
    }
}

extern "C" fn cleanup() {
    if let Some(Ok(root)) = ROOT.get() {
        writable(root);
        let _ = std::fs::remove_dir_all(root);
    }
}

fn materialize() -> Result<PathBuf, String> {
    use std::fs::DirBuilder;
    #[cfg(unix)] use std::os::unix::fs::DirBuilderExt;
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?.as_nanos();
    let root = std::env::temp_dir().join(format!("fy-facts-{}-{nonce}", std::process::id()));
    let mut builder = DirBuilder::new();
    #[cfg(unix)] builder.mode(0o700);
    builder.create(&root).map_err(|e| format!("embedded facts: {e}"))?;
    let result = (|| -> std::io::Result<()> {
        for (name, bytes) in BUILTIN_FILES.iter().chain(FILES.iter()) {
            let path = root.join(name);
            let relative = Path::new(name);
            if relative.is_absolute() || relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                return Err(std::io::Error::other("unsafe corpus member"));
            }
            if path.exists() {
                writable(&path);
            }
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, bytes)?;
            mode(&path, 0o400)?;
        }
        fn readonly(dir: &Path) -> std::io::Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() { readonly(&path)?; }
            }
            mode(dir, 0o500)
        }
        readonly(&root)
    })();
    if let Err(error) = result {
        writable(&root);
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!("embedded facts: {error}"));
    }
    // std::process::exit also executes C exit callbacks, unlike Rust destructors.
    extern "C" { fn atexit(callback: extern "C" fn()) -> i32; }
    if unsafe { atexit(cleanup) } != 0 {
        writable(&root);
        let _ = std::fs::remove_dir_all(&root);
        return Err("cannot register embedded corpus cleanup".into());
    }
    Ok(root)
}

pub fn root() -> Result<Option<PathBuf>, String> {
    if FILES.is_empty() && BUILTIN_FILES.is_empty() { return Ok(None); }
    ROOT.get_or_init(materialize).clone().map(Some)
}

pub fn entries() -> usize {
    FILES
        .iter()
        .chain(BUILTIN_FILES.iter())
        .filter(|(name, _)| name.split('/').count() == 2 && name.ends_with(".jsonld"))
        .count()
}

/// Built-in zero-copyright synthetic device IDs and raw JSON-LD bytes.
pub fn builtin_devices() -> Vec<(&'static str, &'static [u8])> {
    BUILTIN_FILES
        .iter()
        .filter_map(|(name, bytes)| {
            let slug = name.strip_prefix("device/")?.strip_suffix(".jsonld")?;
            Some((slug, *bytes))
        })
        .collect()
}

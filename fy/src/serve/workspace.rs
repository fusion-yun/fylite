use super::{hex, random, sha256, Error, Result};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

const EDIT_LIMIT: usize = 4 * 1024 * 1024;
const MAX_FILES: usize = 2000;

pub fn checked(roots: &[PathBuf], path: &Path) -> Result<PathBuf> {
    let root = roots
        .iter()
        .find(|root| path.starts_with(root))
        .ok_or_else(|| Error::new(403, "Path is outside the personal workspace"))?;
    let relative = path.strip_prefix(root).expect("matching root");
    if relative.as_os_str().is_empty() {
        return Err(Error::new(403, "Select a file below the workspace root"));
    }
    let mut current = root.clone();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(Error::new(403, "Relative path segments are not allowed"));
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_symlink() => {
                return Err(Error::new(403, "Symlinks are not allowed"))
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => (),
        }
    }
    Ok(current)
}

pub fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let info = fs::symlink_metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::new(404, "File not found")
        } else {
            err.into()
        }
    })?;
    if !info.is_file() {
        return Err(Error::new(403, "The selected path is not a regular file"));
    }
    if info.len() > limit as u64 {
        return Err(Error::new(413, "File exceeds the size limit"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(Error::new(413, "File exceeds the size limit"));
    }
    Ok(bytes)
}

pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::bad("File path has no parent"))?;
    let temp = parent.join(format!(".fy-{}.tmp", hex(&random::<12>()?)));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    Ok(result?)
}

fn format(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jsonld" => Some("jsonld"),
        "json" => Some("json"),
        "toml" => Some("toml"),
        "yaml" | "yml" => Some("yaml"),
        _ => None,
    }
}

fn walk(root: &Path, dir: &Path, depth: usize, files: &mut Vec<Value>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() && depth < 4 && !(depth == 0 && name == "runs") {
            walk(root, &path, depth + 1, files)?;
        } else if kind.is_file() {
            if let Some(format) = format(&path) {
                let metadata = entry.metadata()?;
                files.push(json!({"path": path, "name": name.to_string_lossy(),
                    "rel_path": path.strip_prefix(root).expect("walked below root"),
                    "format": format, "size": metadata.len(),
                    "mtime_ms": metadata.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0)}));
            }
        }
        if files.len() >= MAX_FILES {
            break;
        }
    }
    Ok(())
}

pub fn tree(roots: &[PathBuf]) -> Result<Value> {
    let mut files = Vec::new();
    for root in roots {
        if files.len() >= MAX_FILES {
            break;
        }
        walk(root, root, 0, &mut files)?;
    }
    files.sort_by_key(|entry| std::cmp::Reverse(entry["mtime_ms"].as_u64()));
    Ok(json!({"roots": roots, "files": files, "templates": []}))
}

pub fn get(roots: &[PathBuf], name: &str) -> Result<Value> {
    let path = checked(roots, Path::new(name))?;
    let format = format(&path).ok_or_else(|| Error::bad("Unsupported workspace format"))?;
    let bytes = read_file(&path, EDIT_LIMIT)?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| Error::bad("Workspace file must be UTF-8"))?;
    Ok(
        json!({"path": path, "format": format, "content": text, "size": bytes.len(), "sha256": sha256(&bytes)}),
    )
}

pub fn put(roots: &[PathBuf], body: &Value) -> Result<Value> {
    let path = checked(roots, Path::new(super::required(body, "path")?))?;
    let format = format(&path).ok_or_else(|| Error::bad("Unsupported workspace format"))?;
    let content = body["content"]
        .as_str()
        .ok_or_else(|| Error::bad("Missing content"))?;
    if content.len() > EDIT_LIMIT {
        return Err(Error::new(413, "File exceeds the workspace size limit"));
    }
    if let Some(expected) = body["expected_sha256"].as_str() {
        let actual = read_file(&path, EDIT_LIMIT).map(|bytes| sha256(&bytes));
        if actual.as_ref().is_err_and(|err| err.status != 404) {
            return actual.map(|_| Value::Null);
        }
        if actual.ok().as_deref() != Some(expected) {
            return Err(Error::new(409, "Workspace file changed"));
        }
    } else if !body["expected_sha256"].is_null() {
        return Err(Error::bad("Invalid expected_sha256"));
    } else if path.exists() {
        return Err(Error::new(
            409,
            "Specify the current SHA-256 to replace a workspace file",
        ));
    }
    fs::create_dir_all(path.parent().expect("checked file path"))?;
    write_atomic(&path, content.as_bytes())?;
    Ok(
        json!({"path": path, "format": format, "content": content, "size": content.len(), "sha256": sha256(content.as_bytes())}),
    )
}

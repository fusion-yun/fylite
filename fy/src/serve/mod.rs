//! The single-user, loopback FyLite workbench. Native runs reuse this executable.
mod http;
mod jobs;
mod mesh;
mod views;
mod workspace;

use crate::cli::Args;
use http::Request;
use jobs::{strings, Jobs, Native};
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, OnceLock,
};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WORKSPACE_BODY_LIMIT: usize = 4 * 1024 * 1024;

struct Error {
    status: u16,
    message: String,
}
type Result<T> = std::result::Result<T, Error>;
impl Error {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
    fn bad(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }
    fn internal(message: impl Into<String>) -> Self {
        Self::new(500, message)
    }
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::new(404, "Requested file was not found"),
            std::io::ErrorKind::PermissionDenied => Self::new(403, "Permission denied"),
            std::io::ErrorKind::UnexpectedEof => Self::bad("Incomplete request or file"),
            _ => Self::internal("Local I/O failed"),
        }
    }
}

fn required<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or_else(|| Error::bad(format!("Missing {field}")))
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
fn sha256(bytes: &[u8]) -> String {
    hex(digest(&SHA256, bytes).as_ref())
}
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut value = [0; N];
    SystemRandom::new()
        .fill(&mut value)
        .map_err(|_| Error::internal("OS random source unavailable"))?;
    Ok(value)
}

fn timestamp() -> String {
    let s = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    // Gregorian civil date from days since the Unix epoch.
    let days = s.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let month_index = (5 * doy + 2) / 153;
    let day = doy - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = era * 400 + yoe + i64::from(month <= 2);
    let hour = s.rem_euclid(86_400) / 3600;
    let minute = s.rem_euclid(3600) / 60;
    let second = s.rem_euclid(60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

struct Host {
    roots: Vec<PathBuf>,
    native: Native,
    version: String,
    doctor: OnceLock<Value>,
    token: String,
    jobs: Arc<Jobs>,
    writes: Mutex<()>,
    requests: AtomicUsize,
}

fn personal_root(raw: &str) -> std::result::Result<PathBuf, String> {
    let path = Path::new(raw);
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()
            .map_err(|err| err.to_string())?
            .join(path)
    };
    let mut ancestor = path.as_path();
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        let name = ancestor
            .file_name()
            .ok_or("Cannot resolve workspace path")?;
        suffix.push(name);
        ancestor = ancestor.parent().ok_or("Cannot resolve workspace path")?;
    }
    let mut root = ancestor.canonicalize().map_err(|err| err.to_string())?;
    root.extend(suffix.into_iter().rev());
    if root.parent().is_none()
        || ["/project", "/data/project"]
            .iter()
            .any(|p| root.starts_with(p))
    {
        return Err("Select a personal workspace outside protected roots".into());
    }
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    if !root.is_dir() {
        return Err("Personal root must be a directory".into());
    }
    Ok(root)
}

pub fn run(args: &Args, version: String) -> std::result::Result<(), String> {
    let roots = args
        .all("personal-root")
        .iter()
        .map(|raw| personal_root(raw))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let root = roots
        .first()
        .ok_or("At least one --personal-root is required")?;
    let port: u16 = args
        .flag("port")
        .unwrap_or("8765")
        .parse()
        .map_err(|_| "Invalid loopback port")?;
    let runs = workspace::checked(std::slice::from_ref(root), &root.join("runs"))
        .map_err(|e| e.message)?;
    fs::create_dir_all(&runs).map_err(|e| e.to_string())?;
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let native = Native::new(
        args.all("facts").iter().map(PathBuf::from).collect(),
        root.clone(),
    )
    .map_err(|e| e.message)?;
    let host = Arc::new(Host {
        roots,
        native,
        version,
        doctor: OnceLock::new(),
        token: hex(&random::<32>().map_err(|e| e.message)?),
        jobs: Arc::new(Jobs::new(runs)),
        writes: Mutex::new(()),
        requests: AtomicUsize::new(0),
    });
    let diagnostic_host = Arc::clone(&host);
    thread::spawn(move || {
        if let Ok((_, report)) = diagnostic_host.native.capture(&strings(&["doctor"]), None) {
            let _ = diagnostic_host.doctor.set(report);
        }
    });
    println!("FyLite Workbench listening on http://{address}/api/v1/info");
    let _ = std::io::stdout().flush();
    for accepted in listener.incoming() {
        let mut stream = accepted.map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
        if host.requests.fetch_add(1, Ordering::Relaxed) >= 32 {
            host.requests.fetch_sub(1, Ordering::Relaxed);
            http::error(
                &mut stream,
                Error::new(503, "Local connection capacity reached"),
            );
            continue;
        }
        let host = Arc::clone(&host);
        thread::spawn(move || {
            struct ActiveRequest<'a>(&'a AtomicUsize);
            impl Drop for ActiveRequest<'_> {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::Relaxed);
                }
            }
            let _permit = ActiveRequest(&host.requests);
            if let Err(error) = serve(&host, &mut stream) {
                http::error(&mut stream, error);
            }
        });
    }
    Ok(())
}

fn local_authority(value: &str) -> bool {
    if matches!(value, "localhost" | "127.0.0.1" | "[::1]") {
        return true;
    }
    if let Some(port) = value.strip_prefix("localhost:") {
        return port.parse::<u16>().is_ok();
    }
    value
        .parse::<SocketAddr>()
        .is_ok_and(|addr| addr.ip().is_loopback())
        || value.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn verify_request(request: &Request) -> Result<()> {
    if !request.header("host")?.is_some_and(local_authority) {
        return Err(Error::new(403, "Only loopback Host headers are allowed"));
    }
    if request.header("sec-fetch-site")? == Some("cross-site") {
        return Err(Error::new(403, "Cross-site requests are disabled"));
    }
    if let Some(origin) = request.header("origin")? {
        let local = origin.strip_prefix("http://").is_some_and(local_authority);
        if !local {
            return Err(Error::new(403, "Only loopback origins are allowed"));
        }
    }
    Ok(())
}

fn static_assets(request: &Request, stream: &mut TcpStream) -> Result<()> {
    if matches!(request.method.as_str(), "GET" | "HEAD")
        && request.path == "/fylite/workbench/plugins/scientific-views.json"
    {
        return Ok(http::bytes(
            stream,
            200,
            "application/json; charset=utf-8",
            views::scientific_views_json().as_bytes(),
            request.method == "HEAD",
            &[("Cache-Control", "no-cache")],
        )?);
    }
    Err(Error::new(404, "Resource not available"))
}

fn serve(host: &Host, stream: &mut TcpStream) -> Result<()> {
    let mut req = Request::read(stream.try_clone()?)?;
    verify_request(&req)?;
    let Some(route) = req.path.strip_prefix("/api/v1/") else {
        return static_assets(&req, stream);
    };
    let route = route.to_owned();
    if matches!(req.method.as_str(), "POST" | "PUT") {
        let token = req
            .header("x-workbench-token")?
            .or(req.header("x-fylite-token")?)
            .unwrap_or("");
        if digest(&SHA256, token.as_bytes()).as_ref()
            != digest(&SHA256, host.token.as_bytes()).as_ref()
        {
            return Err(Error::new(
                403,
                "Invalid or missing X-Workbench-Token / X-FyLite-Token",
            ));
        }
    }
    let mut status = 200;
    let value = match (req.method.as_str(), route.as_str()) {
        ("GET", "info") => {
            let devices: Vec<_> = crate::embedded_facts::builtin_devices()
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            json!({
                "engine_id": "fylite",
                "engine_label": "FyLite",
                "engine_version": host.version,
                "protocol_version": 1,
                "ready": true,
                "auth_header": "X-Workbench-Token",
                "dialects": ["fyo-jsonld/1"],
                "capabilities": {
                    "validate": true,
                    "compile": true,
                    "cancel": true,
                    "events": true,
                    "stages": true,
                    "artifacts": true,
                    "view_presets": true,
                    "workspace": true
                },
                "token": host.token, "fy_ready": true, "fy_bin": std::env::current_exe()?,
                "fy_version": host.version, "personal_roots": host.roots, "doctor": host.doctor.get(),
                "modes": ["workflow"], "devices": devices
            })
        }
        ("GET", "workflow/ops") => {
            let mut args = strings(&["list", "ops"]);
            if let Some(domain) = req.param("domain") {
                if !jobs::ident(domain) {
                    return Err(Error::bad("Invalid workflow domain"));
                }
                args.extend(strings(&["--domain", domain]));
            }
            if req.param("all") == Some("true") {
                args.push("--all".into());
            }
            host.native.query(&args)?
        }
        ("GET", "workflow/builtins") => {
            let mut args = strings(&["list", "builtins"]);
            if let Some(track) = req.param("track") {
                if !matches!(track, "design" | "eq" | "pulse" | "diag") {
                    return Err(Error::bad("Invalid workflow track"));
                }
                args.extend(strings(&["--track", track]));
            }
            host.native.query(&args)?
        }
        ("GET", "workspace/tree") => workspace::tree(&host.roots)?,
        ("GET", "workspace/file") => workspace::get(&host.roots, req.param("path").unwrap_or(""))?,
        ("PUT", "workspace/file") => {
            let body = req.json(WORKSPACE_BODY_LIMIT)?;
            let _write = host.writes.lock().unwrap();
            workspace::put(&host.roots, &body)?
        }
        ("POST", "config/validate" | "config/compile") => host
            .native
            .preflight(&req.json(WORKSPACE_BODY_LIMIT)?, route.ends_with("compile"))?,
        ("POST", "jobs") => {
            status = 202;
            host.jobs
                .start(&host.native, &host.roots, &req.json(1024 * 1024)?)?
        }
        ("GET", "runs") => host.jobs.all()?,
        _ => match (
            req.method.as_str(),
            route.split('/').collect::<Vec<_>>().as_slice(),
        ) {
            ("GET", ["workflow", "ops", name]) if jobs::ident(name) => {
                host.native.query(&strings(&["run", "op", name]))?
            }
            ("GET", ["jobs", id]) => host.jobs.get(id)?,
            ("POST", ["jobs", id, "cancel"]) => host.jobs.cancel(id)?,
            ("GET", ["jobs", id, "events"]) => return events(host, &req, stream, id),
            ("GET", ["runs", id, action]) => {
                let (run, data) = host.jobs.paths(id)?;
                match *action {
                    "stages" => {
                        let record = host.jobs.get(id)?;
                        if matches!(
                            record["status"].as_str(),
                            Some("succeeded" | "failed" | "cancelled")
                        ) {
                            json!({"stages": record["stages"], "trust_badge": record["trust_badge"], "verified": false})
                        } else {
                            jobs::stages(&data)?
                        }
                    }
                    "artifacts" => jobs::artifact_list(id, [&data, &run])?,
                    "artifact" => jobs::artifact(req.param("name").unwrap_or(""), [&data, &run])?,
                    "channel" => {
                        let channel = req
                            .param("channel")
                            .ok_or_else(|| Error::bad("Missing channel"))?;
                        if channel.is_empty() || channel.len() > 256 || channel.starts_with('-') {
                            return Err(Error::bad("Invalid channel"));
                        }
                        host.native.query(&strings(&[
                            "run",
                            "eq",
                            "inspect",
                            "--record",
                            data.to_str()
                                .ok_or_else(|| Error::bad("Invalid run path"))?,
                            "--channel",
                            channel,
                        ]))?
                    }
                    _ => return Err(Error::new(404, "Unknown run action")),
                }
            }
            _ => return Err(Error::new(404, "Unknown workbench route")),
        },
    };
    http::json_response(stream, status, &value)?;
    Ok(())
}

fn events(host: &Host, request: &Request, stream: &mut TcpStream, id: &str) -> Result<()> {
    host.jobs.get(id)?;
    let mut after = request
        .header("last-event-id")?
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    http::start(
        stream,
        200,
        &[
            ("Content-Type", "text/event-stream; charset=utf-8"),
            ("Cache-Control", "no-store"),
        ],
    )?;
    stream.flush()?;
    for tick in 0..600 {
        let mut done = false;
        for event in host.jobs.events(id)? {
            let Some(sequence) = event["seq"].as_u64() else {
                continue;
            };
            let kind = event["type"].as_str().unwrap_or("status");
            if !matches!(kind, "status" | "stage" | "done") {
                continue;
            }
            if sequence > after {
                write!(stream, "id: {sequence}\nevent: {kind}\ndata: {event}\n\n")?;
                after = sequence;
            }
            done |= kind == "done";
        }
        if done {
            stream.flush()?;
            return Ok(());
        }
        let record = host.jobs.get(id)?;
        if record["status"] == "paused" {
            return Ok(());
        }
        if tick % 40 == 0 {
            stream.write_all(b": keep-alive\n\n")?;
        }
        stream.flush()?;
        thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

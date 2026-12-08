use super::{hex, random, required, sha256, timestamp, workspace, Error, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const RECORD_LIMIT: usize = 16 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
const MAX_JOBS: usize = 4;

pub struct Native {
    binary: PathBuf,
    facts: Vec<PathBuf>,
    cwd: PathBuf,
}

impl Native {
    pub fn new(facts: Vec<PathBuf>, workspace: PathBuf) -> Result<Self> {
        let cwd = std::env::current_dir()?;
        Ok(Self {
            binary: std::env::current_exe()?,
            facts: facts.into_iter().map(|path| cwd.join(path)).collect(),
            cwd: workspace,
        })
    }

    fn command(&self, args: &[String]) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .current_dir(&self.cwd)
            .env_remove("FYLITE_EXTERNAL_OPS")
            .args(args);
        for path in &self.facts {
            command.arg("--facts").arg(path);
        }
        command
    }

    pub fn capture(&self, args: &[String], input: Option<String>) -> Result<(bool, Value)> {
        let mut command = self.command(args);
        let mut child = command
            .arg("--json")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .spawn()?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            thread::spawn(move || {
                let _ = stdin.write_all(input.as_bytes());
            });
        }
        let read = |stream: Box<dyn Read + Send>| {
            thread::spawn(move || {
                let mut data = Vec::new();
                stream
                    .take((OUTPUT_LIMIT + 1) as u64)
                    .read_to_end(&mut data)?;
                if data.len() > OUTPUT_LIMIT {
                    return Err(Error::new(413, "Native response exceeds the limit"));
                }
                Ok::<_, Error>(data)
            })
        };
        let stdout = read(Box::new(child.stdout.take().expect("piped stdout")));
        let stderr = read(Box::new(child.stderr.take().expect("piped stderr")));
        let deadline = Instant::now() + Duration::from_secs(45);
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(503, "Native request timed out"));
            }
            thread::sleep(Duration::from_millis(20));
        };
        let output = stdout
            .join()
            .map_err(|_| Error::internal("Native output reader failed"))??;
        let diagnostic = stderr
            .join()
            .map_err(|_| Error::internal("Native diagnostic reader failed"))??;
        let decoded = serde_json::from_slice(&output).unwrap_or_else(|_| {
            json!({"error": String::from_utf8_lossy(if diagnostic.is_empty() { &output } else { &diagnostic }).chars().take(4096).collect::<String>()})
        });
        let ok = status.success() && decoded.get("error").is_none();
        Ok((ok, decoded))
    }

    pub fn query(&self, args: &[String]) -> Result<Value> {
        let (ok, value) = self.capture(args, None)?;
        if ok {
            Ok(value)
        } else {
            Err(Error::new(
                422,
                value["error"].as_str().unwrap_or("Native command failed"),
            ))
        }
    }

    pub fn preflight(&self, body: &Value, compile: bool) -> Result<Value> {
        let mode = body["mode"].as_str().unwrap_or("workflow");
        let format = body["format"].as_str().unwrap_or("jsonld");
        if mode != "workflow" || !matches!(format, "jsonld" | "json") {
            return Err(Error::bad(
                "The native workbench preflights JSON-LD Workflow documents",
            ));
        }
        let content = required(body, "content")?;
        serde_json::from_str::<Value>(content).map_err(|_| Error::bad("Invalid JSON-LD"))?;
        let (exit_ok, value, cli) = if compile {
            let (ok, val) = self.capture(&strings(&["run", "plan", "-"]), Some(content.to_owned()))?;
            (ok, val, "fy run plan - --json".to_owned())
        } else {
            let (ok, val) = self.capture(
                &strings(&["validate", "workflow", "-"]),
                Some(content.to_owned()),
            )?;
            (ok, val, "fy validate workflow - --json".to_owned())
        };
        if compile {
            let mut result = json!({"ok": exit_ok, "format": format, "plan": if exit_ok { value.clone() } else { Value::Null }, "cli_equivalent": cli});
            if !exit_ok {
                result["error"] = json!(value["error"]
                    .as_str()
                    .unwrap_or("Native plan expansion failed"));
            }
            Ok(result)
        } else {
            let ok = exit_ok && value["ok"].as_bool() == Some(true);
            let errors = if ok {
                Vec::new()
            } else {
                vec![value["error"]
                    .as_str()
                    .unwrap_or("Native workflow validation failed")]
            };
            Ok(
                json!({"ok": ok, "errors": errors, "warnings": [], "details": value, "cli_equivalent": cli}),
            )
        }
    }
}

pub fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn workflow_source(text: &str) -> Result<()> {
    let document = crate::json::parse(text).map_err(|_| Error::bad("Invalid JSON-LD workflow"))?;
    let (canonical, _) =
        crate::cli::workflow::normalize_workflow_doc(&document).map_err(Error::bad)?;
    if let Ok(graph) = sp_data::workflow_graph::parse_workflow_graph(&canonical) {
        for step in graph.steps {
            let trimmed = step.operator.trim();
            if trimmed.starts_with("ext/") || !crate::cli::workflow::is_builtin_operator(trimmed) {
                return Err(Error::bad(
                    "External operators are disabled in fy serve",
                ));
            }
            let operator = trimmed.strip_prefix("code/").unwrap_or(trimmed);
            if operator == "spdata_write" {
                if let Some(name) = step
                    .settings
                    .get("output")
                    .and_then(crate::node::Node::as_str)
                {
                    if !name.is_empty() && (!ident(name) || name.starts_with('.')) {
                        return Err(Error::bad(
                            "spdata_write output must be a filename in the run record directory",
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

struct Active {
    child: Child,
    cancelled: bool,
}

pub struct Jobs {
    root: PathBuf,
    active: Mutex<HashMap<String, Arc<Mutex<Active>>>>,
}

impl Jobs {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            active: Mutex::new(HashMap::new()),
        }
    }

    fn directory(&self, id: &str) -> Result<PathBuf> {
        if !id.starts_with("workflow-")
            || id.len() > 80
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(Error::new(404, "Unknown run"));
        }
        workspace::checked(std::slice::from_ref(&self.root), &self.root.join(id))
    }

    pub fn start(
        self: &Arc<Self>,
        native: &Native,
        roots: &[PathBuf],
        body: &Value,
    ) -> Result<Value> {
        if body["mode"] != "workflow"
            || body["command_kind"] != "workflow"
            || body["subcommand"].as_str().unwrap_or("run") != "run"
        {
            return Err(Error::bad("Expected a workflow run request"));
        }
        let inline = body["inline_spec"]
            .as_str()
            .filter(|text| !text.trim().is_empty());
        let config = body["input_path"]
            .as_str()
            .or_else(|| body["config_path"].as_str());
        let mut allowed = self.active.lock().unwrap();
        if allowed.len() >= MAX_JOBS {
            return Err(Error::new(503, "Local workbench is at capacity"));
        }
        let (source, config_path, content, cwd) = match (inline, config) {
            (Some(text), None) => {
                workflow_source(text)?;
                (
                    "-".to_owned(),
                    None,
                    Some(text.to_owned()),
                    roots[0].clone(),
                )
            }
            (None, Some(path))
                if path.starts_with("builtin:")
                    && path[8..].split('/').count() == 2
                    && path[8..].bytes().all(|n| {
                        n.is_ascii_lowercase() || n.is_ascii_digit() || b"/_-".contains(&n)
                    }) =>
            {
                (
                    path.to_owned(),
                    Some(path.to_owned()),
                    None,
                    roots[0].clone(),
                )
            }
            (None, Some(path)) => {
                let path = workspace::checked(roots, Path::new(path))?;
                let content = String::from_utf8(workspace::read_file(&path, RECORD_LIMIT)?)
                    .map_err(|_| Error::bad("Workflow must be UTF-8"))?;
                workflow_source(&content)?;
                let cwd = path
                    .parent()
                    .ok_or_else(|| Error::bad("Invalid workflow path"))?
                    .to_owned();
                let name = path
                    .to_str()
                    .ok_or_else(|| Error::bad("Invalid workflow path"))?
                    .to_owned();
                ("-".to_owned(), Some(name), Some(content), cwd)
            }
            _ => return Err(Error::bad("Supply one inline_spec or input_path")),
        };
        let id = format!(
            "workflow-{}-{}",
            timestamp().replace(['-', ':'], ""),
            hex(&random::<6>()?)
        );
        let run = self.directory(&id)?;
        fs::create_dir(&run)?;
        let record_dir = run.join("record");
        fs::create_dir(&record_dir)?;
        let mut command = native.command(&strings(&["run", &source]));
        command
            .current_dir(cwd)
            .arg("--record")
            .arg(&record_dir)
            .arg("--json");
        if let Some(device) = body["device"].as_str() {
            if !ident(device) {
                return Err(Error::bad("Invalid device name"));
            }
            command.arg("--device").arg(device);
        }
        let stdout = fs::File::create(run.join("stdout.log"))?;
        let stderr = fs::File::create(run.join("stderr.log"))?;
        let contract = json!({"input": body, "cli_equivalent": format!("fy run {source} --record <run-directory> --json")});
        store(&run.join("command.json"), &contract)?;
        let mut child = command
            .stdin(if content.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(stdout)
            .stderr(stderr)
            .spawn()?;
        let pid = child.id();
        if let (Some(text), Some(mut writer)) = (content, child.stdin.take()) {
            thread::spawn(move || {
                let _ = writer.write_all(text.as_bytes());
            });
        }
        let mut record = json!({"run_id": id, "mode": "workflow", "command_kind": "workflow",
            "subcommand": if inline.is_some() { "run:inline" } else { "run" },
            "cli_equivalent": contract["cli_equivalent"], "config_path": config_path,
            "run_dir": run, "record_dir": record_dir, "status": "running", "pid": pid,
            "started_at": timestamp(), "ended_at": null, "exit_code": null, "error": null,
            "trust_badge": null, "stages": []});
        let initialize = store(&run.join("job.json"), &record).and_then(|()| {
            event(
                &run,
                1,
                "status",
                json!({"status": "running", "run_id": id}),
            )
        });
        if let Err(error) = initialize {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let active = Arc::new(Mutex::new(Active {
            child,
            cancelled: false,
        }));
        allowed.insert(id.clone(), Arc::clone(&active));
        let jobs = Arc::clone(self);
        let response = record.clone();
        thread::spawn(move || {
            let mut sequence = 1;
            let mut last_stage = Value::Null;
            let mut next_stage = Instant::now();
            loop {
                let (exit, cancelled) = {
                    let mut process = active.lock().unwrap();
                    (process.child.try_wait(), process.cancelled)
                };
                let finished = !matches!(exit, Ok(None));
                if finished || Instant::now() >= next_stage {
                    next_stage = Instant::now() + Duration::from_secs(1);
                    if let Ok(stages) = stages(&record_dir) {
                        if stages != last_stage {
                            last_stage = stages;
                            sequence += 1;
                            let _ = event(&run, sequence, "stage", last_stage.clone());
                        }
                    }
                }
                if finished {
                    let outcome = exit.ok().flatten();
                    let domain_record =
                        read_json(&record_dir.join("workflow_record.jsonld"), RECORD_LIMIT)
                            .or_else(|_| {
                                read_json(&record_dir.join("record.jsonld"), RECORD_LIMIT)
                            });
                    let domain_state = domain_record
                        .as_ref()
                        .ok()
                        .and_then(|value| value["run_state"].as_str());
                    let success = outcome.is_some_and(|s| s.success())
                        && !matches!(domain_state, Some("failed" | "rejected" | "refused"));
                    let status = if cancelled {
                        "cancelled"
                    } else if success {
                        "succeeded"
                    } else {
                        "failed"
                    };
                    if success && !cancelled {
                        if let Err(error) = super::mesh::write_from_record(&record_dir) {
                            if error.status != 404 {
                                eprintln!("fy serve {id}: {}", error.message);
                            }
                        }
                    }
                    if let Some(stages) = last_stage["stages"].as_array_mut() {
                        for stage in stages
                            .iter_mut()
                            .filter(|stage| stage["step_id"].is_string())
                        {
                            if stage["status"] == "running" && !success {
                                stage["status"] =
                                    json!(if cancelled { "cancelled" } else { "failed" });
                            }
                        }
                    }
                    record["status"] = json!(status);
                    record["ended_at"] = json!(timestamp());
                    record["exit_code"] = json!(outcome.and_then(|s| s.code()));
                    if !success && !cancelled {
                        record["error"] = json!(format!(
                            "Native workflow {}; see the computation record and stderr.log",
                            domain_state.unwrap_or("failed")
                        ));
                    }
                    record["stages"] = last_stage["stages"].clone();
                    record["trust_badge"] = last_stage["trust_badge"].clone();
                    let _ = store(&run.join("job.json"), &record);
                    let _ = event(
                        &run,
                        sequence + 1,
                        "done",
                        json!({"status": status, "run_id": id}),
                    );
                    jobs.active.lock().unwrap().remove(&id);
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
        });
        Ok(response)
    }

    pub fn get(&self, id: &str) -> Result<Value> {
        let run = self.directory(id)?;
        let mut record = read_json(&run.join("job.json"), OUTPUT_LIMIT)?;
        if record["run_id"] != id {
            return Err(Error::internal("Invalid persisted run identity"));
        }
        if record["status"] == "running" && !self.active.lock().unwrap().contains_key(id) {
            // Reread because a callback may have written the terminal status between reads.
            record = read_json(&run.join("job.json"), OUTPUT_LIMIT)?;
            if record["status"] == "running" {
                record["status"] = json!("paused");
                record["error"] = json!("The original server no longer tracks this run");
            }
        }
        Ok(record)
    }

    pub fn all(&self) -> Result<Value> {
        let mut dirs: Vec<_> = fs::read_dir(&self.root)?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                if !entry.file_type().ok()?.is_dir() {
                    return None;
                }
                entry.file_name().into_string().ok()
            })
            .collect();
        dirs.sort_unstable_by(|a, b| b.cmp(a));
        let runs: Vec<_> = dirs
            .iter()
            .take(200)
            .filter_map(|id| self.get(id).ok())
            .collect();
        Ok(json!({"runs": runs}))
    }

    pub fn cancel(&self, id: &str) -> Result<Value> {
        let active = self.active.lock().unwrap().get(id).cloned();
        if let Some(active) = active {
            let mut active = active.lock().unwrap();
            if active.child.try_wait()?.is_none() {
                active.child.kill()?;
                active.cancelled = true;
            }
        }
        self.get(id)
    }

    pub fn paths(&self, id: &str) -> Result<(PathBuf, PathBuf)> {
        self.get(id)?;
        let run = self.directory(id)?;
        let data = workspace::checked(std::slice::from_ref(&run), &run.join("record"))?;
        Ok((run, data))
    }

    pub fn events(&self, id: &str) -> Result<Vec<Value>> {
        let bytes = workspace::read_file(&self.directory(id)?.join("events.jsonl"), OUTPUT_LIMIT)?;
        Ok(bytes
            .split(|&b| b == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect())
    }
}

pub fn ident(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 128
        && !matches!(word, "." | "..")
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn store(path: &Path, value: &Value) -> Result<()> {
    workspace::write_atomic(
        path,
        &serde_json::to_vec(value).expect("JSON value encodes"),
    )
}

fn event(dir: &Path, seq: u64, kind: &str, data: Value) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("events.jsonl"))?;
    writeln!(
        file,
        "{}",
        json!({"seq": seq, "timestamp": timestamp(), "type": kind, "data": data})
    )?;
    Ok(())
}

pub fn read_json(path: &Path, limit: usize) -> Result<Value> {
    let bytes = workspace::read_file(path, limit)?;
    serde_json::from_slice(&bytes).map_err(|_| Error::new(422, "Could not decode JSON artifact"))
}

pub fn stages(data: &Path) -> Result<Value> {
    let manifest = data.join("stages.json");
    if let Ok(value) = read_json(&manifest, OUTPUT_LIMIT) {
        let mut items = value["stages"].as_array().cloned().unwrap_or_default();
        append_step_progress(data, &mut items);
        return Ok(
            json!({"stages": items, "trust_badge": value["trust_badge"], "verified": false}),
        );
    }
    let mut items = Vec::new();
    for (id, name) in [
        ("plan", "plan.jsonld"),
        ("equilibrium", "equilibrium.fyo.jsonld"),
        ("core_profiles", "core_profiles.fyo.jsonld"),
        ("record", "record.jsonld"),
        ("workflow_record", "workflow_record.jsonld"),
        ("summary", "summary.fyo.jsonld"),
        ("entry", "entry.fyo.jsonld"),
    ] {
        if let Ok(bytes) = workspace::read_file(&data.join(name), RECORD_LIMIT) {
            items.push(
                json!({"id": id, "label": name, "status": "completed", "artifact": name,
                "sha256": sha256(&bytes), "started_at": null, "ended_at": null, "summary": null}),
            );
        }
    }
    append_step_progress(data, &mut items);
    Ok(json!({"stages": items, "trust_badge": null, "verified": false}))
}

fn append_step_progress(data: &Path, items: &mut Vec<Value>) {
    let Ok(value) = read_json(&data.join(".workflow-steps.json"), OUTPUT_LIMIT) else {
        return;
    };
    let Some(states) = value.as_object() else {
        return;
    };
    for (id, status) in states {
        if matches!(
            status.as_str(),
            Some("queued" | "running" | "succeeded" | "failed" | "cancelled")
        ) {
            items.push(
                json!({"id": format!("step:{id}"), "step_id": id, "label": id, "status": status}),
            );
        }
    }
}

pub fn artifact_list(id: &str, dirs: [&Path; 2]) -> Result<Value> {
    let mut items = std::collections::BTreeMap::new();
    for dir in dirs {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !ident(&name)
                || name.starts_with('.')
                || !entry.file_type()?.is_file()
                || items.contains_key(&name)
            {
                continue;
            }
            let size = entry.metadata()?.len();
            let digest = workspace::read_file(&entry.path(), RECORD_LIMIT)
                .ok()
                .map(|bytes| sha256(&bytes));
            let kind = match entry.path().extension().and_then(|s| s.to_str()) {
                Some("jsonld") => "jsonld",
                Some("json") => "json",
                Some("log" | "jsonl") => "log",
                _ => "binary",
            };
            items.insert(
                name.clone(),
                json!({"name": name, "size": size, "sha256": digest, "kind": kind}),
            );
            if items.len() >= 2000 {
                break;
            }
        }
        if items.len() >= 2000 {
            break;
        }
    }
    Ok(json!({"run_id": id, "artifacts": items.into_values().collect::<Vec<_>>()}))
}

pub fn artifact(name: &str, dirs: [&Path; 2]) -> Result<Value> {
    if !ident(name) || name.starts_with('.') {
        return Err(Error::bad("Invalid artifact name"));
    }
    for dir in dirs {
        match workspace::read_file(&dir.join(name), RECORD_LIMIT) {
            Ok(bytes) => {
                let digest = sha256(&bytes);
                if name.ends_with(".jsonld") || name.ends_with(".json") {
                    let parsed: Value = serde_json::from_slice(&bytes)
                        .map_err(|_| Error::new(422, "Invalid JSON artifact"))?;
                    return Ok(json!({"name": name, "content": parsed, "sha256": digest}));
                }
                let text = std::str::from_utf8(&bytes)
                    .map_err(|_| Error::new(422, "Artifact is not UTF-8"))?;
                return Ok(
                    json!({"name": name, "content": null, "raw_text": text, "sha256": digest}),
                );
            }
            Err(error) if error.status == 404 => (),
            Err(error) => return Err(error),
        }
    }
    Err(Error::new(404, "Artifact not found"))
}

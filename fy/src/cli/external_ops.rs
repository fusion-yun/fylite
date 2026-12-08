//! External physics operator discovery (`spo:CapabilityDeclaration`),
//! `spo:ComputationPlan` / `spo:ComputationRecord` CLI execution, and port contract metadata.

use super::workflow::ops::{parse_scalar_node, write_text_file};
use super::workflow::engine::{
    file_digest, resolve_rel, resolve_seed_uri, safe_step_filename, OperatorExecutor, StepContext,
    StepResult,
};
use super::Args;
use crate::checksum::sha256_hex;
use crate::data_ops;
use crate::json;
use crate::node::{Map, Node};
use crate::tight_coupling::shm_worker::{ShmWorkerClient, ShmWorkerSpec};
use crate::tight_coupling::encode as encode_flat_tree;
use sp_data::io;
use sp_data::workflow_graph::default_workflow_context;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_STDIO_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_TIMEOUT_S: u64 = 120;
const FYO_NS: &str = "https://fusion-yun.github.io/fyo/latest/";
const SPO_NS: &str = "https://fusion-yun.github.io/spo/latest/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalPortSpec {
    pub port_name: String,
    pub direction: String,
    pub expects_kind: Option<String>,
    pub required: bool,
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalParamSpec {
    pub name: String,
    pub value_type: String,
    pub default_value: String,
    pub unit: String,
    pub required: bool,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalExecutionSpec {
    pub transport: String,
    pub command: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub timeout_s: u64,
    pub deterministic: bool,
    pub digest_files: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) struct ExternalOperatorSpec {
    pub capability_id: String,
    pub capability_version: String,
    pub code_name: String,
    pub code_version: String,
    pub code_commit: Option<String>,
    pub summary: String,
    pub domain: String,
    pub inputs: Vec<ExternalPortSpec>,
    pub outputs: Vec<ExternalPortSpec>,
    pub params: Vec<ExternalParamSpec>,
    pub execution: ExternalExecutionSpec,
    pub manifest_path: PathBuf,
    pub fingerprint_digest: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ExternalRegistry {
    ops: BTreeMap<String, ExternalOperatorSpec>,
}

impl ExternalRegistry {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&ExternalOperatorSpec> {
        let trimmed = id.trim();
        self.ops.get(trimmed)
    }

    pub fn iter(&self) -> impl Iterator<Item = &ExternalOperatorSpec> {
        self.ops.values()
    }

    pub fn load_from_args(args: &Args) -> Result<Self, String> {
        let mut paths = Vec::new();
        if let Ok(env_val) = std::env::var("FYLITE_EXTERNAL_OPS") {
            for item in env_val.split(':').map(str::trim).filter(|s| !s.is_empty()) {
                paths.push(PathBuf::from(item));
            }
        }
        for raw in args.all("plugin") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                paths.push(PathBuf::from(trimmed));
            }
        }
        Self::load_from_paths(&paths)
    }

    pub fn load_from_paths(paths: &[PathBuf]) -> Result<Self, String> {
        let mut reg = Self::default();
        let mut files = Vec::new();
        let mut seen_files = BTreeSet::new();

        for path in paths {
            if path.is_file() {
                let key = path.canonicalize().unwrap_or_else(|_| path.clone());
                if seen_files.insert(key) {
                    files.push(path.clone());
                }
            } else if path.is_dir() {
                let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
                    .map_err(|e| format!("reading plugin dir {}: {e}", path.display()))?
                    .filter_map(|entry| entry.ok().map(|e| e.path()))
                    .filter(|p| p.is_file() && is_manifest_filename(p))
                    .collect();
                entries.sort();
                for entry in entries {
                    let key = entry.canonicalize().unwrap_or_else(|_| entry.clone());
                    if seen_files.insert(key) {
                        files.push(entry);
                    }
                }
            } else {
                return Err(format!(
                    "plugin manifest path does not exist: {}",
                    path.display()
                ));
            }
        }

        for file in files {
            for spec in parse_manifest_file(&file)? {
                if reg.ops.contains_key(&spec.capability_id) {
                    return Err(format!(
                        "duplicate external operator `{}` in {}",
                        spec.capability_id,
                        file.display()
                    ));
                }
                reg.ops.insert(spec.capability_id.clone(), spec);
            }
        }
        Ok(reg)
    }
}

fn is_manifest_filename(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    name.ends_with(".op.jsonld")
        || name.ends_with(".op.json")
        || name.ends_with(".manifest.jsonld")
        || name.ends_with(".manifest.json")
}

fn node_str<'a>(node: &'a Node, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = node.get(key).and_then(Node::as_str).map(str::trim) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn scalar_as_string(node: &Node) -> Option<String> {
    match node {
        Node::Str(s) => Some(s.clone()),
        Node::Int(i) => Some(i.to_string()),
        Node::Float(f) => Some(f.to_string()),
        Node::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn validate_external_id(id: &str, ctx: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err(format!("{ctx}: capability_id must not be empty"));
    }
    if id.starts_with("code/") || id.starts_with("dida_") {
        return Err(format!(
            "{ctx}: external operator `{id}` cannot use reserved internal prefix (`code/`, `dida_`)"
        ));
    }
    if !id.starts_with("ext/") {
        return Err(format!(
            "{ctx}: external operator `{id}` must use the `ext/<pkg>/<op>` namespace"
        ));
    }
    if id.chars().any(char::is_whitespace) || id.contains("..") {
        return Err(format!(
            "{ctx}: external operator `{id}` contains invalid whitespace or `..`"
        ));
    }
    let parts: Vec<&str> = id.split('/').collect();
    if parts.len() < 3 || parts.iter().any(|p| p.is_empty()) {
        return Err(format!(
            "{ctx}: external operator `{id}` must match `ext/<pkg>/<op>`"
        ));
    }
    Ok(())
}

fn parse_port_spec(node: &Node, ctx: &str) -> Result<ExternalPortSpec, String> {
    let port_name = node_str(node, &["port_name", "name"])
        .ok_or_else(|| format!("{ctx}: exposed_port entry missing `port_name`"))?
        .to_string();
    let direction = node_str(node, &["port_direction", "direction"])
        .ok_or_else(|| format!("{ctx}: port `{port_name}` missing `port_direction`"))?
        .to_string();
    if !matches!(direction.as_str(), "input" | "output") {
        return Err(format!(
            "{ctx}: port `{port_name}` has invalid `port_direction` `{direction}` (expected input|output)"
        ));
    }
    let expects_kind = node_str(node, &["expects_kind"]).map(str::to_string);
    let required = matches!(node.get("required"), Some(Node::Bool(true)));
    let unit = node_str(node, &["has_unit", "unit"]).map(str::to_string);
    Ok(ExternalPortSpec {
        port_name,
        direction,
        expects_kind,
        required,
        unit,
    })
}

fn parse_param_spec(node: &Node, ctx: &str) -> Result<ExternalParamSpec, String> {
    let name = node_str(node, &["parameter_name", "name"])
        .ok_or_else(|| format!("{ctx}: exposed_parameter entry missing `parameter_name`"))?
        .to_string();
    let value_type = node_str(node, &["value_type", "kind"])
        .unwrap_or("string")
        .to_string();
    let default_value = node
        .get("default_value")
        .or_else(|| node.get("default"))
        .and_then(scalar_as_string)
        .unwrap_or_default();
    let unit = node_str(node, &["has_unit", "units", "unit"])
        .unwrap_or("1")
        .to_string();
    let required = matches!(node.get("required"), Some(Node::Bool(true)));
    let description = node_str(node, &["description"]).unwrap_or("").to_string();
    Ok(ExternalParamSpec {
        name,
        value_type,
        default_value,
        unit,
        required,
        description,
    })
}

fn string_array(node: &Node, ctx: &str) -> Result<Vec<String>, String> {
    match node {
        Node::List(items) => items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                item.as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| format!("{ctx}[{idx}] must be a non-empty string"))
            })
            .collect(),
        Node::Array(arr) => {
            let strs = arr
                .as_str()
                .ok_or_else(|| format!("{ctx} must be a string list"))?;
            if strs.iter().any(|s| s.is_empty()) {
                return Err(format!("{ctx} entries must be non-empty strings"));
            }
            Ok(strs.to_vec())
        }
        _ => Err(format!("{ctx} must be a list of strings")),
    }
}

fn resolve_manifest_rel(raw: &str, manifest_dir: &Path) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        manifest_dir.join(p)
    }
}

fn parse_capability_node(node: &Node, manifest_path: &Path) -> Result<ExternalOperatorSpec, String> {
    let ctx = manifest_path.display().to_string();
    let Some(map) = node.as_map() else {
        return Err(format!("{ctx}: capability manifest entry must be a map"));
    };
    let capability_id = node_str(node, &["capability_id", "@id", "id"])
        .ok_or_else(|| format!("{ctx}: missing `capability_id`"))?
        .to_string();
    validate_external_id(&capability_id, &ctx)?;

    let capability_version = node_str(node, &["capability_version"])
        .unwrap_or("0.1.0")
        .to_string();

    let code_node = map.get("declared_by_code");
    if let Some(code_id) = code_node.and_then(|c| node_str(c, &["id", "@id"])) {
        if code_id.starts_with("code/") || code_id.starts_with("dida_") {
            return Err(format!(
                "{ctx}: `declared_by_code.id` `{code_id}` cannot use reserved internal prefix"
            ));
        }
    }
    let code_name = code_node
        .and_then(|c| node_str(c, &["name"]))
        .unwrap_or(&capability_id)
        .to_string();
    let code_version = code_node
        .and_then(|c| node_str(c, &["version"]))
        .unwrap_or(&capability_version)
        .to_string();
    let code_commit = code_node
        .and_then(|c| node_str(c, &["commit"]))
        .map(str::to_string);

    let summary = node_str(node, &["summary", "description"])
        .unwrap_or("")
        .to_string();
    let domain = node_str(node, &["domain"]).unwrap_or("external").to_string();

    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    if let Some(port_list) = map
        .get("exposed_port")
        .or_else(|| map.get("exposed_ports"))
        .and_then(Node::as_list)
    {
        for pnode in port_list {
            let port = parse_port_spec(pnode, &ctx)?;
            if port.direction == "input" {
                inputs.push(port);
            } else {
                outputs.push(port);
            }
        }
    }

    let mut params = Vec::new();
    if let Some(param_list) = map
        .get("exposed_parameter")
        .or_else(|| map.get("exposed_parameters"))
        .and_then(Node::as_list)
    {
        for pnode in param_list {
            params.push(parse_param_spec(pnode, &ctx)?);
        }
    }

    let exec_node = map
        .get("execution")
        .ok_or_else(|| format!("{ctx}: `{capability_id}` missing `execution` block"))?;
    let transport = node_str(exec_node, &["transport"]).unwrap_or("cli").to_string();
    if transport != "cli" && transport != "shm-worker" {
        return Err(format!(
            "{ctx}: `{capability_id}` unsupported transport `{transport}` (expected `cli` or `shm-worker`)"
        ));
    }

    let cmd_node = exec_node
        .get("command")
        .ok_or_else(|| format!("{ctx}: `{capability_id}` execution.command is required"))?;
    let raw_cmd = string_array(cmd_node, &format!("{ctx}: `{capability_id}` execution.command"))?;
    if raw_cmd.is_empty() {
        return Err(format!(
            "{ctx}: `{capability_id}` execution.command must not be empty"
        ));
    }
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut command = Vec::with_capacity(raw_cmd.len());
    for (idx, s) in raw_cmd.into_iter().enumerate() {
        if idx == 0 && (s.contains('/') || s.contains('\\')) {
            command.push(
                resolve_manifest_rel(&s, manifest_dir)
                    .to_string_lossy()
                    .into_owned(),
            );
        } else {
            command.push(s);
        }
    }

    let cwd = node_str(exec_node, &["cwd"]).map(|s| resolve_manifest_rel(s, manifest_dir));
    let timeout_s = match exec_node.get("timeout_s") {
        None => DEFAULT_TIMEOUT_S,
        Some(v) => {
            let t = v
                .as_i64()
                .ok_or_else(|| format!("{ctx}: execution.timeout_s must be an integer"))?;
            if t <= 0 {
                return Err(format!("{ctx}: execution.timeout_s must be > 0"));
            }
            t as u64
        }
    };
    let deterministic = match exec_node.get("deterministic") {
        None => true,
        Some(Node::Bool(b)) => *b,
        Some(_) => {
            return Err(format!(
                "{ctx}: execution.deterministic must be a boolean"
            ))
        }
    };

    let mut digest_files = Vec::new();
    if let Some(files_node) = exec_node.get("digest_files") {
        let files = string_array(files_node, &format!("{ctx}: execution.digest_files"))?;
        for fstr in files {
            let resolved = resolve_manifest_rel(&fstr, manifest_dir);
            if !resolved.is_file() {
                return Err(format!(
                    "{ctx}: declared digest_files entry does not exist: {}",
                    resolved.display()
                ));
            }
            digest_files.push(resolved);
        }
    }

    let fingerprint_digest = if !deterministic {
        None
    } else {
        Some(compute_manifest_fingerprint(
            manifest_path,
            &capability_id,
            &capability_version,
            &code_version,
            code_commit.as_deref(),
            &command[0],
            &digest_files,
        )?)
    };

    Ok(ExternalOperatorSpec {
        capability_id,
        capability_version,
        code_name,
        code_version,
        code_commit,
        summary,
        domain,
        inputs,
        outputs,
        params,
        execution: ExternalExecutionSpec {
            transport,
            command,
            cwd,
            timeout_s,
            deterministic,
            digest_files,
        },
        manifest_path: manifest_path.to_path_buf(),
        fingerprint_digest,
    })
}

fn compute_manifest_fingerprint(
    manifest_path: &Path,
    capability_id: &str,
    capability_version: &str,
    code_version: &str,
    code_commit: Option<&str>,
    command_bin: &str,
    digest_files: &[PathBuf],
) -> Result<String, String> {
    let manifest_sha = file_digest(manifest_path).ok_or_else(|| {
        format!(
            "cannot digest plugin manifest {}",
            manifest_path.display()
        )
    })?;
    let mut file_digests = Vec::new();
    let cmd_path = Path::new(command_bin);
    if cmd_path.is_file() {
        let sha = file_digest(cmd_path).ok_or_else(|| {
            format!("cannot digest command executable {}", cmd_path.display())
        })?;
        file_digests.push(Node::List(vec![
            Node::Str("cmd".to_string()),
            Node::Str(sha),
        ]));
    }
    for f in digest_files {
        let sha = file_digest(f)
            .ok_or_else(|| format!("cannot digest external file {}", f.display()))?;
        file_digests.push(Node::List(vec![
            Node::Str(f.to_string_lossy().into_owned()),
            Node::Str(sha),
        ]));
    }
    let mut doc = Map::new();
    doc.insert("capability_id", Node::Str(capability_id.to_string()));
    doc.insert("capability_version", Node::Str(capability_version.to_string()));
    doc.insert("code_version", Node::Str(code_version.to_string()));
    doc.insert(
        "code_commit",
        Node::Str(code_commit.unwrap_or("").to_string()),
    );
    doc.insert("manifest_sha256", Node::Str(manifest_sha));
    doc.insert("files", Node::List(file_digests));
    let serialized = json::to_string(&Node::Map(doc), false);
    Ok(sha256_hex(serialized.as_bytes()))
}

pub(crate) fn parse_manifest_file(path: &Path) -> Result<Vec<ExternalOperatorSpec>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("reading plugin manifest {}: {e}", path.display()))?;
    let doc = json::parse(&text)
        .map_err(|e| format!("parsing plugin manifest {}: {e:?}", path.display()))?;
    if let Some(items) = doc.as_list() {
        return items
            .iter()
            .map(|item| parse_capability_node(item, path))
            .collect();
    }
    if let Some(caps) = doc.get("capabilities").and_then(Node::as_list) {
        return caps
            .iter()
            .map(|item| parse_capability_node(item, path))
            .collect();
    }
    Ok(vec![parse_capability_node(&doc, path)?])
}

pub(crate) fn normalize_kind(raw: &str) -> String {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix(FYO_NS) {
        format!("fyo:{rest}")
    } else if let Some(rest) = s.strip_prefix(SPO_NS) {
        format!("spo:{rest}")
    } else if !s.contains(':') {
        format!("fyo:{s}")
    } else {
        s.to_string()
    }
}

pub(crate) fn document_kinds(doc: &Node) -> Vec<String> {
    let Some(map) = doc.as_map() else {
        return Vec::new();
    };
    let Some(ty) = map.get("@type").or_else(|| map.get("type")) else {
        return Vec::new();
    };
    match ty {
        Node::Str(s) => vec![normalize_kind(s)],
        Node::List(items) => items
            .iter()
            .filter_map(Node::as_str)
            .map(normalize_kind)
            .collect(),
        Node::Array(arr) => arr
            .as_str()
            .map(|items| items.into_iter().map(|s| normalize_kind(&s)).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub(crate) fn external_op_to_node(spec: &ExternalOperatorSpec) -> Node {
    let mut m = Map::new();
    m.insert("name", Node::Str(spec.capability_id.clone()));
    m.insert("code", Node::Str(spec.capability_id.clone()));
    m.insert("domain", Node::Str(spec.domain.clone()));
    m.insert("tier", Node::Str("external".to_string()));
    m.insert("version", Node::Str(spec.capability_version.clone()));
    if let Some(ref commit) = spec.code_commit {
        m.insert("commit", Node::Str(commit.clone()));
    }
    m.insert("summary", Node::Str(spec.summary.clone()));
    m.insert(
        "required_inputs",
        Node::List(
            spec.inputs
                .iter()
                .filter(|p| p.required)
                .map(|p| Node::Str(p.port_name.clone()))
                .collect(),
        ),
    );
    m.insert(
        "optional_inputs",
        Node::List(
            spec.inputs
                .iter()
                .filter(|p| !p.required)
                .map(|p| Node::Str(p.port_name.clone()))
                .collect(),
        ),
    );
    m.insert(
        "outputs",
        Node::List(
            spec.outputs
                .iter()
                .map(|p| Node::Str(p.port_name.clone()))
                .collect(),
        ),
    );
    let port_node = |p: &ExternalPortSpec| {
        let mut pm = Map::new();
        pm.insert("port_name", Node::Str(p.port_name.clone()));
        pm.insert("port_direction", Node::Str(p.direction.clone()));
        if let Some(kind) = &p.expects_kind {
            pm.insert("expects_kind", Node::Str(kind.clone()));
        }
        pm.insert("required", Node::Bool(p.required));
        if let Some(unit) = &p.unit {
            pm.insert("has_unit", Node::Str(unit.clone()));
        }
        Node::Map(pm)
    };
    m.insert(
        "exposed_ports",
        Node::List(
            spec.inputs
                .iter()
                .chain(spec.outputs.iter())
                .map(port_node)
                .collect(),
        ),
    );
    m.insert(
        "params",
        Node::List(
            spec.params
                .iter()
                .map(|p| {
                    let mut pm = Map::new();
                    pm.insert("name", Node::Str(p.name.clone()));
                    pm.insert("kind", Node::Str(p.value_type.clone()));
                    pm.insert("units", Node::Str(p.unit.clone()));
                    pm.insert("default", Node::Str(p.default_value.clone()));
                    pm.insert("required", Node::Bool(p.required));
                    pm.insert("description", Node::Str(p.description.clone()));
                    Node::Map(pm)
                })
                .collect(),
        ),
    );
    m.insert(
        "manifest_path",
        Node::Str(spec.manifest_path.display().to_string()),
    );
    Node::Map(m)
}

pub(crate) fn inferred_fyo_kind(port_name: &str) -> Option<&'static str> {
    match port_name {
        "equilibrium" => Some("fyo:equilibrium"),
        "core_profiles" => Some("fyo:core_profiles"),
        "core_sources" => Some("fyo:core_sources"),
        "core_transport" => Some("fyo:core_transport"),
        "wall" => Some("fyo:wall"),
        "pf_active" => Some("fyo:pf_active"),
        "ec_launchers" => Some("fyo:ec_launchers"),
        "lh_antennas" => Some("fyo:lh_antennas"),
        "nbi" => Some("fyo:nbi"),
        "discharge" => Some("fyo:discharge"),
        "pulse_schedule" => Some("fyo:pulse_schedule"),
        "device" => Some("fyo:device"),
        _ => None,
    }
}

struct TempDirGuard {
    path: Option<PathBuf>,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

pub(crate) struct ExternalProcessExecutor {
    registry: Arc<ExternalRegistry>,
    shm_pool: Mutex<BTreeMap<String, Arc<ShmWorkerClient>>>,
}

impl ExternalProcessExecutor {
    pub fn new(registry: Arc<ExternalRegistry>) -> Self {
        Self {
            registry,
            shm_pool: Mutex::new(BTreeMap::new()),
        }
    }

    fn get_or_spawn_shm_worker(
        &self,
        spec: &ExternalOperatorSpec,
        ctx: &StepContext<'_>,
    ) -> Result<Arc<ShmWorkerClient>, String> {
        let mut guard = self
            .shm_pool
            .lock()
            .map_err(|_| "shm worker pool mutex poisoned".to_string())?;
        if let Some(existing) = guard.get(&spec.capability_id) {
            return Ok(Arc::clone(existing));
        }
        let spawn_cwd = spec
            .execution
            .cwd
            .as_deref()
            .or_else(|| spec.manifest_path.parent())
            .map(Path::to_path_buf);
        let client = ShmWorkerClient::spawn(&ShmWorkerSpec {
            command: spec.execution.command.clone(),
            workdir: spawn_cwd,
            env: vec![
                (
                    "FY_WORKFLOW_ID".to_string(),
                    ctx.workflow_id.unwrap_or("").to_string(),
                ),
                (
                    "FY_OFFLINE".to_string(),
                    if ctx.offline { "1" } else { "0" }.to_string(),
                ),
            ],
            in_f64_count: 0,
            out_f64_count: 0,
            eq_dim: 0,
            slot_payload_bytes: 512 * 1024,
            num_slots: 2,
        })?;
        let arc = Arc::new(client);
        guard.insert(spec.capability_id.clone(), Arc::clone(&arc));
        Ok(arc)
    }
}

fn resolve_input_value(
    port: &str,
    val: &Node,
    base_dir: Option<&Path>,
) -> Result<Node, String> {
    let Some(raw) = val.as_str() else {
        return Ok(val.clone());
    };
    if let Some(seed_doc) = resolve_seed_uri(raw) {
        return Ok(seed_doc);
    }
    let resolved = resolve_rel(raw, base_dir);
    if resolved.is_file() {
        if let Some(doc) = data_ops::read_raw_path(&resolved) {
            return Ok(doc);
        }
        if let Ok(bundle) = io::read(&resolved) {
            if let Some(first) = bundle.docs.into_iter().next() {
                return Ok(first);
            }
        }
    }
    if port == "device" {
        if let Ok((_src, dev_doc)) = super::validate::load_device_node(raw) {
            return Ok(dev_doc);
        }
    }
    Ok(val.clone())
}

fn resolve_safe_out_path(out_dir: &Path, storage_uri: &str) -> Result<PathBuf, String> {
    let rel = Path::new(storage_uri);
    if rel.is_absolute() {
        return Err(format!(
            "external output storage_uri `{storage_uri}` must be relative to out_dir"
        ));
    }
    for comp in rel.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return Err(format!(
                "external output storage_uri `{storage_uri}` attempts path traversal"
            ));
        }
    }
    let canon_root = out_dir
        .canonicalize()
        .map_err(|e| format!("canonicalize out_dir {}: {e}", out_dir.display()))?;
    let candidate = out_dir.join(rel);
    let canon_target = candidate.canonicalize().map_err(|e| {
        format!(
            "external output artifact `{}` unreadable: {e}",
            candidate.display()
        )
    })?;
    if !canon_target.starts_with(&canon_root) {
        return Err(format!(
            "external output storage_uri `{storage_uri}` escapes out_dir"
        ));
    }
    Ok(canon_target)
}

fn load_hydrated_output(path: &Path) -> Result<Node, String> {
    if let Some(doc) = data_ops::read_raw_path(path) {
        return Ok(doc);
    }
    let bundle = io::read(path)
        .map_err(|e| format!("reading external output `{}`: {e}", path.display()))?;
    bundle
        .docs
        .into_iter()
        .next()
        .ok_or_else(|| format!("external output `{}` contained no document", path.display()))
}

fn read_capped(mut stream: Box<dyn Read + Send>) -> thread::JoinHandle<Result<Vec<u8>, String>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        stream
            .by_ref()
            .take((MAX_STDIO_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("reading external process output: {e}"))?;
        if buf.len() > MAX_STDIO_BYTES {
            buf.truncate(MAX_STDIO_BYTES);
        }
        Ok(buf)
    })
}

fn merge_and_validate_params(
    ctx: &StepContext<'_>,
    spec: &ExternalOperatorSpec,
) -> Result<BTreeMap<String, Node>, String> {
    let mut merged: BTreeMap<String, Node> = BTreeMap::new();
    for p in &spec.params {
        if !p.default_value.is_empty() {
            merged.insert(p.name.clone(), parse_scalar_node(&p.default_value));
        }
    }
    for (k, v) in &ctx.step.settings {
        merged.insert(k.replace('-', "_"), v.clone());
    }
    for p in spec.params.iter().filter(|p| p.required) {
        if !merged.contains_key(&p.name) {
            return Err(format!(
                "step `{}` (`{}`): missing required parameter `{}`",
                ctx.step.id, spec.capability_id, p.name
            ));
        }
    }
    Ok(merged)
}

fn resolve_and_check_inputs(
    ctx: &StepContext<'_>,
    spec: &ExternalOperatorSpec,
) -> Result<Vec<(String, Node)>, String> {
    let mut out = Vec::with_capacity(ctx.inputs.len());
    for (port, val) in ctx.inputs {
        let resolved = resolve_input_value(port, val, ctx.base_dir)?;
        if let Some(in_spec) = spec.inputs.iter().find(|p| p.port_name == *port) {
            if let Some(ref expected) = in_spec.expects_kind {
                let actual_kinds = document_kinds(&resolved);
                if !actual_kinds.is_empty() {
                    let norm_exp = normalize_kind(expected);
                    if !actual_kinds.iter().any(|k| k == &norm_exp) {
                        return Err(format!(
                            "step `{}` (`{}`): input port `{}` expected `{expected}`, got {:?}",
                            ctx.step.id, spec.capability_id, port, actual_kinds
                        ));
                    }
                }
            }
        }
        out.push((port.clone(), resolved));
    }
    Ok(out)
}

fn validate_outputs(
    ctx: &StepContext<'_>,
    spec: &ExternalOperatorSpec,
    outputs: &Map,
    refused: bool,
) -> Result<(), String> {
    if refused {
        return Ok(());
    }
    for out_spec in &spec.outputs {
        let Some(produced) = outputs.get(&out_spec.port_name) else {
            if out_spec.required {
                return Err(format!(
                    "step `{}` (`{}`): missing required output port `{}`",
                    ctx.step.id, spec.capability_id, out_spec.port_name
                ));
            }
            continue;
        };
        if let Some(ref expected) = out_spec.expects_kind {
            let kinds = document_kinds(produced);
            if !kinds.is_empty() {
                let norm_exp = normalize_kind(expected);
                if !kinds.iter().any(|k| k == &norm_exp) {
                    return Err(format!(
                        "step `{}` (`{}`): output port `{}` expected `{expected}`, got {:?}",
                        ctx.step.id, spec.capability_id, out_spec.port_name, kinds
                    ));
                }
            }
        }
    }
    Ok(())
}

impl OperatorExecutor for ExternalProcessExecutor {
    fn supports(&self, operator: &str) -> bool {
        self.registry.get(operator).is_some()
    }

    fn operator_digest(&self, operator: &str) -> Option<Option<String>> {
        self.registry
            .get(operator)
            .map(|spec| spec.fingerprint_digest.clone())
    }

    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
        let spec = self.registry.get(&ctx.step.operator).ok_or_else(|| {
            format!(
                "step `{}`: external operator `{}` is not registered",
                ctx.step.id, ctx.step.operator
            )
        })?;

        for req in spec.inputs.iter().filter(|p| p.required) {
            if !ctx.inputs.contains_key(&req.port_name) {
                return Err(format!(
                    "step `{}` (`{}`): missing required input port `{}`",
                    ctx.step.id, spec.capability_id, req.port_name
                ));
            }
        }

        let merged_params = merge_and_validate_params(ctx, spec)?;
        let resolved_inputs = resolve_and_check_inputs(ctx, spec)?;

        if spec.execution.transport == "shm-worker" {
            let mut param_map = Map::new();
            for (k, v) in merged_params {
                param_map.insert(k, v);
            }
            let mut input_map = Map::new();
            for (port, doc) in resolved_inputs {
                input_map.insert(port, doc);
            }
            let mut req_map = Map::new();
            req_map.insert("step_id", Node::Str(ctx.step.id.clone()));
            req_map.insert("capability_id", Node::Str(spec.capability_id.clone()));
            req_map.insert("parameters", Node::Map(param_map));
            req_map.insert("inputs", Node::Map(input_map));
            let bufs = encode_flat_tree(&Node::Map(req_map));

            let client = self.get_or_spawn_shm_worker(spec, ctx)?;
            let reply_val = client.eval_flat_tree(&bufs).map_err(|e| {
                if let Ok(mut guard) = self.shm_pool.lock() {
                    guard.remove(&spec.capability_id);
                }
                format!("step `{}` (`{}`): shm-worker eval failed: {e}", ctx.step.id, spec.capability_id)
            })?;

            let Some(reply_map) = reply_val.as_map() else {
                return Err(format!(
                    "step `{}` (`{}`): shm-worker reply must be a Map node",
                    ctx.step.id, spec.capability_id
                ));
            };
            let refused = matches!(reply_map.get("refused"), Some(Node::Bool(true)))
                || reply_map
                    .get("record")
                    .and_then(|r| r.get("run_state"))
                    .and_then(Node::as_str)
                    == Some("rejected");
            let mut outputs = Map::new();
            if let Some(out_map) = reply_map.get("outputs").and_then(Node::as_map) {
                for (k, v) in out_map {
                    outputs.insert(k.clone(), v.clone());
                }
            }
            let record = reply_map.get("record").cloned().unwrap_or_else(|| {
                let mut rm = Map::new();
                rm.insert("type", Node::Str("spo:ComputationRecord".to_string()));
                rm.insert("step_id", Node::Str(ctx.step.id.clone()));
                rm.insert("transport", Node::Str("shm-worker".to_string()));
                rm.insert(
                    "run_state",
                    Node::Str(if refused { "rejected" } else { "succeeded" }.to_string()),
                );
                Node::Map(rm)
            });
            validate_outputs(ctx, spec, &outputs, refused)?;
            return Ok(StepResult {
                record,
                outputs,
                refused,
            });
        }

        let mut _temp_guard = TempDirGuard { path: None };
        let work_dir = if let Some(dir) = ctx.out_dir {
            dir.join("steps")
                .join(format!("{}_ext", safe_step_filename(&ctx.step.id)))
        } else {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let tmp = std::env::temp_dir().join(format!(
                "fy_ext_{}_{}_{}",
                safe_step_filename(&ctx.step.id),
                std::process::id(),
                nonce
            ));
            _temp_guard.path = Some(tmp.clone());
            tmp
        };
        let inputs_dir = work_dir.join("inputs");
        let out_dir = work_dir.join("out");
        std::fs::create_dir_all(&inputs_dir)
            .map_err(|e| format!("create {}: {e}", inputs_dir.display()))?;
        std::fs::create_dir_all(&out_dir)
            .map_err(|e| format!("create {}: {e}", out_dir.display()))?;

        let mut param_nodes = Vec::with_capacity(merged_params.len());
        for (k, v) in merged_params {
            let mut pm = Map::new();
            pm.insert("type", Node::Str("spo:ParameterSetting".to_string()));
            pm.insert(
                "sets_parameter",
                Node::Str(format!("{}#{k}", spec.capability_id)),
            );
            pm.insert("literal_value", v);
            param_nodes.push(Node::Map(pm));
        }

        // Materialize inputs as `<work_dir>/inputs/<port>.fyo.jsonld` for document inputs.
        let mut binding_nodes = Vec::new();
        for (port, resolved) in resolved_inputs {
            let mut binding = Map::new();
            binding.insert("type", Node::Str("spo:PortBinding".to_string()));
            let mut pmeta = Map::new();
            pmeta.insert("port_name", Node::Str(port.to_string()));
            pmeta.insert("port_direction", Node::Str("input".to_string()));
            binding.insert("binds_port", Node::Map(pmeta));

            if resolved.as_map().is_some() || resolved.as_list().is_some() {
                let rel_uri = format!("inputs/{}.fyo.jsonld", safe_step_filename(&port));
                let target = work_dir.join(&rel_uri);
                std::fs::write(&target, json::to_string(&resolved, true) + "\n")
                    .map_err(|e| format!("write {}: {e}", target.display()))?;
                let mut conc = Map::new();
                conc.insert("type", Node::Str("spo:Concretization".to_string()));
                conc.insert("storage_uri", Node::Str(rel_uri));
                binding.insert("bound_concretization", Node::Map(conc));
            } else {
                binding.insert("bound_to", resolved);
            }
            binding_nodes.push(Node::Map(binding));
        }

        let mut code_map = Map::new();
        code_map.insert("id", Node::Str(spec.capability_id.clone()));
        code_map.insert("type", Node::Str("spo:Code".to_string()));
        code_map.insert("name", Node::Str(spec.code_name.clone()));
        code_map.insert("version", Node::Str(spec.code_version.clone()));

        let mut plan_map = Map::new();
        plan_map.insert("@context", default_workflow_context());
        plan_map.insert("id", Node::Str(format!("workflow/{}", ctx.step.id)));
        plan_map.insert("type", Node::Str("spo:ComputationPlan".to_string()));
        plan_map.insert("prescribes_code", Node::Map(code_map));
        if !param_nodes.is_empty() {
            plan_map.insert("parameters", Node::List(param_nodes));
        }
        if !binding_nodes.is_empty() {
            plan_map.insert("inputs", Node::List(binding_nodes));
        }
        let plan_text = json::to_string(&Node::Map(plan_map), true) + "\n";
        let plan_path = work_dir.join("plan.jsonld");
        std::fs::write(&plan_path, &plan_text)
            .map_err(|e| format!("write {}: {e}", plan_path.display()))?;

        if let Some(dir) = ctx.out_dir {
            if ctx.is_single_step {
                write_text_file(&dir.join("plan.jsonld"), &plan_text);
            } else {
                let pfile = dir
                    .join("steps")
                    .join(format!("{}.plan.jsonld", safe_step_filename(&ctx.step.id)));
                write_text_file(&pfile, &plan_text);
            }
        }

        let spawn_cwd = spec
            .execution
            .cwd
            .as_deref()
            .or_else(|| spec.manifest_path.parent())
            .unwrap_or_else(|| Path::new("."));
        let mut cmd = Command::new(&spec.execution.command[0]);
        cmd.args(&spec.execution.command[1..])
            .arg("--plan")
            .arg(&plan_path)
            .arg("--out-dir")
            .arg(&out_dir)
            .current_dir(spawn_cwd)
            .env("FY_STEP_ID", &ctx.step.id)
            .env("FY_WORKFLOW_ID", ctx.workflow_id.unwrap_or(""))
            .env("FY_OFFLINE", if ctx.offline { "1" } else { "0" })
            .env("FY_PLAN_PATH", &plan_path)
            .env("FY_OUT_DIR", &out_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "step `{}` (`{}`): failed to launch `{}`: {e}",
                ctx.step.id, spec.capability_id, spec.execution.command[0]
            )
        })?;
        let stdout_handle = read_capped(Box::new(child.stdout.take().expect("piped stdout")));
        let stderr_handle = read_capped(Box::new(child.stderr.take().expect("piped stderr")));

        let deadline = Instant::now() + Duration::from_secs(spec.execution.timeout_s);
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_handle.join();
                        let _ = stderr_handle.join();
                        return Err(format!(
                            "step `{}` (`{}`): external operator timed out after {}s",
                            ctx.step.id, spec.capability_id, spec.execution.timeout_s
                        ));
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    return Err(format!(
                        "step `{}` (`{}`): waiting for process failed: {e}",
                        ctx.step.id, spec.capability_id
                    ));
                }
            }
        };

        let _stdout_bytes = stdout_handle
            .join()
            .map_err(|_| "external stdout reader panicked".to_string())??;
        let stderr_bytes = stderr_handle
            .join()
            .map_err(|_| "external stderr reader panicked".to_string())??;
        let stderr_text = String::from_utf8_lossy(&stderr_bytes).trim().to_string();

        let rec_path = out_dir.join("record.jsonld");
        if !rec_path.is_file() {
            return Err(format!(
                "step `{}` (`{}`): external operator exited ({}) without writing `{}`{}",
                ctx.step.id,
                spec.capability_id,
                status,
                rec_path.display(),
                if stderr_text.is_empty() {
                    String::new()
                } else {
                    format!("; stderr: {stderr_text}")
                }
            ));
        }

        let rec_text = std::fs::read_to_string(&rec_path)
            .map_err(|e| format!("reading {}: {e}", rec_path.display()))?;
        let record = json::parse(&rec_text)
            .map_err(|e| format!("parsing {}: {e:?}", rec_path.display()))?;

        let run_state = record
            .get("run_state")
            .and_then(Node::as_str)
            .unwrap_or(if status.success() { "succeeded" } else { "failed" });
        let refused = run_state == "rejected";
        if run_state == "failed" || (!status.success() && !refused) {
            let comment = record
                .get("comment")
                .and_then(|c| {
                    let list = c.as_str_list();
                    (!list.is_empty()).then(|| list.join("; "))
                })
                .unwrap_or_default();
            let detail = if !comment.is_empty() {
                comment
            } else if !stderr_text.is_empty() {
                stderr_text
            } else {
                format!("exit status {status}")
            };
            return Err(format!(
                "step `{}` (`{}`): external operator failed: {detail}",
                ctx.step.id, spec.capability_id
            ));
        }

        let mut outputs = Map::new();
        if let Some(bindings) = record
            .get("inputs")
            .or_else(|| record.get("has_port_binding"))
            .and_then(Node::as_list)
        {
            for b in bindings {
                let port_node = b.get("binds_port").or_else(|| b.get("spo:binds_port"));
                let dir = port_node
                    .and_then(|p| p.get("port_direction"))
                    .and_then(Node::as_str)
                    .unwrap_or("");
                if dir != "output" {
                    continue;
                }
                let Some(port_name) = port_node
                    .and_then(|p| p.get("port_name"))
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if let Some(uri) = b
                    .get("bound_concretization")
                    .and_then(|c| c.get("storage_uri"))
                    .and_then(Node::as_str)
                {
                    let safe_path = resolve_safe_out_path(&out_dir, uri)?;
                    let hydrated = load_hydrated_output(&safe_path)?;
                    outputs.insert(port_name.to_string(), hydrated);
                } else if let Some(bound_to) = b.get("bound_to") {
                    outputs.insert(port_name.to_string(), bound_to.clone());
                }
            }
        }

        validate_outputs(ctx, spec, &outputs, refused)?;

        Ok(StepResult {
            record,
            outputs,
            refused,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sp_data::workflow_graph::WorkflowStep;

    fn tmp_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "fy_ext_ops_test_{tag}_{}_{nonce}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn manifest_rejects_internal_code_prefix_and_missing_digest_files() {
        let dir = tmp_dir("manifest_reject");
        let bad_prefix = dir.join("bad.op.jsonld");
        std::fs::write(
            &bad_prefix,
            r#"{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "code/fixed_boundary",
              "execution": { "transport": "cli", "command": ["echo"] }
            }"#,
        )
        .unwrap();
        let err = ExternalRegistry::load_from_paths(&[bad_prefix]).unwrap_err();
        assert!(err.contains("reserved internal prefix"), "{err}");

        let missing_digest = dir.join("missing.op.jsonld");
        std::fs::write(
            &missing_digest,
            r#"{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "ext/test/missing",
              "execution": {
                "transport": "cli",
                "command": ["echo"],
                "digest_files": ["does_not_exist.py"]
              }
            }"#,
        )
        .unwrap();
        let err2 = ExternalRegistry::load_from_paths(&[missing_digest]).unwrap_err();
        assert!(err2.contains("digest_files"), "{err2}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_safe_out_path_rejects_traversal_and_absolute_paths() {
        let dir = tmp_dir("traversal");
        let out_dir = dir.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(dir.join("secret.json"), "{}").unwrap();
        std::fs::write(out_dir.join("ok.fyo.jsonld"), "{}").unwrap();

        assert!(resolve_safe_out_path(&out_dir, "../secret.json").is_err());
        assert!(resolve_safe_out_path(&out_dir, "/etc/passwd").is_err());
        assert!(resolve_safe_out_path(&out_dir, "ok.fyo.jsonld").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_executor_runs_script_enforces_timeout_and_refusal() {
        let dir = tmp_dir("exec");
        let script = dir.join("op.py");
        std::fs::write(
            &script,
            r##"import json, pathlib, sys, time
args = sys.argv[1:]
plan = json.loads(pathlib.Path(args[args.index("--plan") + 1]).read_text())
out_dir = pathlib.Path(args[args.index("--out-dir") + 1])
params = {p["sets_parameter"].split("#")[-1]: p["literal_value"] for p in plan.get("parameters", [])}
if params.get("mode") == "sleep":
    time.sleep(5)
if params.get("mode") == "reject":
    rec = {"type": "spo:ComputationRecord", "run_state": "rejected", "comment": ["refused: synthetic test"]}
    (out_dir / "record.jsonld").write_text(json.dumps(rec))
    sys.exit(1)
eq_out = {"@type": "fyo:equilibrium", "time": [0.0], "time_slice": [{"time": 0.0}]}
(out_dir / "eq.fyo.jsonld").write_text(json.dumps(eq_out))
rec = {
  "type": "spo:ComputationRecord",
  "run_state": "succeeded",
  "inputs": [{
    "type": "spo:PortBinding",
    "binds_port": {"port_name": "equilibrium", "port_direction": "output"},
    "bound_concretization": {"type": "spo:Concretization", "storage_uri": "eq.fyo.jsonld"}
  }]
}
(out_dir / "record.jsonld").write_text(json.dumps(rec))
"##,
        )
        .unwrap();

        let manifest = dir.join("mock.op.jsonld");
        std::fs::write(
            &manifest,
            r#"{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "ext/test/echo",
              "capability_version": "0.1.0",
              "exposed_port": [
                {"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "input", "expects_kind": "fyo:equilibrium", "required": true},
                {"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "output", "expects_kind": "fyo:equilibrium", "required": true}
              ],
              "execution": {
                "transport": "cli",
                "command": ["python3", "op.py"],
                "timeout_s": 1,
                "deterministic": true,
                "digest_files": ["op.py"]
              }
            }"#,
        )
        .unwrap();

        let reg = Arc::new(ExternalRegistry::load_from_paths(&[manifest]).unwrap());
        let exec = ExternalProcessExecutor::new(Arc::clone(&reg));
        assert!(exec.operator_digest("ext/test/echo").unwrap().is_some());

        let mut inputs = Map::new();
        inputs.insert("equilibrium", Node::Str("seed:solovev-eq".to_string()));
        let step_ok = WorkflowStep {
            id: "s1".to_string(),
            types: vec!["spo:Step".to_string()],
            operator: "ext/test/echo".to_string(),
            inputs: Map::new(),
            outputs: Vec::new(),
            settings: Map::new(),
        };
        let args = Args::default();
        let res = exec
            .execute(&StepContext {
                workflow_id: Some("wf/test"),
                step: &step_ok,
                inputs: &inputs,
                out_dir: None,
                base_dir: Some(&dir),
                offline: true,
                is_single_step: true,
                args: &args,
            })
            .unwrap();
        assert!(!res.refused);
        assert!(res.outputs.contains_key("equilibrium"));

        // Refusal
        let mut rej_settings = Map::new();
        rej_settings.insert("mode", Node::Str("reject".to_string()));
        let step_rej = WorkflowStep {
            settings: rej_settings,
            ..step_ok.clone()
        };
        let res_rej = exec
            .execute(&StepContext {
                workflow_id: Some("wf/test"),
                step: &step_rej,
                inputs: &inputs,
                out_dir: None,
                base_dir: Some(&dir),
                offline: true,
                is_single_step: true,
                args: &args,
            })
            .unwrap();
        assert!(res_rej.refused);

        // Timeout
        let mut sleep_settings = Map::new();
        sleep_settings.insert("mode", Node::Str("sleep".to_string()));
        let step_sleep = WorkflowStep {
            settings: sleep_settings,
            ..step_ok
        };
        let err_sleep = exec
            .execute(&StepContext {
                workflow_id: Some("wf/test"),
                step: &step_sleep,
                inputs: &inputs,
                out_dir: None,
                base_dir: Some(&dir),
                offline: true,
                is_single_step: true,
                args: &args,
            })
            .unwrap_err();
        assert!(err_sleep.contains("timed out"), "{err_sleep}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shm_worker_executes_spo_step_without_temp_files_and_reuses_resident_pid() {
        let py = ["python3.14", "python3"]
            .into_iter()
            .find(|c| {
                Command::new(c)
                    .arg("--version")
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
            });
        let Some(py) = py else {
            return;
        };

        let dir = tmp_dir("shm_worker_exec");
        let worker_py = dir.join("shm_op.py");
        std::fs::write(
            &worker_py,
            r#"
import mmap, os, socket, struct

NONE = 0xFFFFFFFF
K_NULL, K_BOOL, K_INT, K_F64, K_STR, K_F64S, K_I64S, K_STRS, K_LIST, K_MAP = range(10)

def decode_tree(nodes_bytes, names_bytes, f64s, ints):
    n = len(nodes_bytes) // 32
    recs = [struct.unpack_from("=8I", nodes_bytes, i * 32) for i in range(n)]
    def node_val(idx):
        kind, _no, _nl, child, _nxt, po, pl, shape = recs[idx]
        if kind == K_NULL: return None
        if kind == K_BOOL: return bool(ints[po])
        if kind == K_INT: return int(ints[po])
        if kind == K_F64: return float(f64s[po])
        if kind == K_STR: return names_bytes[po:po+pl].decode("utf-8")
        if kind == K_F64S: return list(f64s[po:po+pl])
        if kind == K_I64S: return list(ints[po:po+pl])
        if kind == K_STRS:
            return [names_bytes[ints[po+2*k]:ints[po+2*k]+ints[po+2*k+1]].decode("utf-8") for k in range(pl)]
        if kind == K_LIST:
            out, c = [], child
            while c != NONE:
                out.append(node_val(c))
                c = recs[c][4]
            return out
        if kind == K_MAP:
            out, c = {}, child
            while c != NONE:
                cname = names_bytes[recs[c][1]:recs[c][1]+recs[c][2]].decode("utf-8")
                out[cname] = node_val(c)
                c = recs[c][4]
            return out
        raise ValueError(f"unsupported kind {kind}")
    return node_val(0)

def encode_tree(root):
    nodes, names, f64s, ints = [], bytearray(), [], []
    def emit_name(s):
        b = s.encode("utf-8")
        off = len(names)
        names.extend(b)
        return off, len(b)
    def emit(val, key=None):
        idx = len(nodes)
        nodes.append([0] * 8)
        if key is not None:
            no, nl = emit_name(key)
        else:
            no, nl = 0, 0
        nodes[idx][1], nodes[idx][2], nodes[idx][3], nodes[idx][4], nodes[idx][7] = no, nl, NONE, NONE, NONE
        if val is None:
            nodes[idx][0] = K_NULL
        elif isinstance(val, bool):
            nodes[idx][0] = K_BOOL
            nodes[idx][5], nodes[idx][6] = len(ints), 1
            ints.append(1 if val else 0)
        elif isinstance(val, int):
            nodes[idx][0] = K_INT
            nodes[idx][5], nodes[idx][6] = len(ints), 1
            ints.append(val)
        elif isinstance(val, float):
            nodes[idx][0] = K_F64
            nodes[idx][5], nodes[idx][6] = len(f64s), 1
            f64s.append(val)
        elif isinstance(val, str):
            nodes[idx][0] = K_STR
            po, pl = emit_name(val)
            nodes[idx][5], nodes[idx][6] = po, pl
        elif isinstance(val, list):
            if val and all(isinstance(x, (int, float)) and not isinstance(x, bool) for x in val):
                nodes[idx][0] = K_F64S
                po = len(f64s)
                f64s.extend(float(x) for x in val)
                so = len(ints)
                ints.extend([1, len(val)])
                nodes[idx][5], nodes[idx][6], nodes[idx][7] = po, len(val), so
            else:
                nodes[idx][0] = K_LIST
                prev = None
                for i, item in enumerate(val):
                    ci = emit(item)
                    if i == 0: nodes[idx][3] = ci
                    if prev is not None: nodes[prev][4] = ci
                    prev = ci
        elif isinstance(val, dict):
            nodes[idx][0] = K_MAP
            prev = None
            for i, (k, v) in enumerate(sorted(val.items())):
                ci = emit(v, k)
                if i == 0: nodes[idx][3] = ci
                if prev is not None: nodes[prev][4] = ci
                prev = ci
        return idx
    emit(root)
    return (
        b"".join(struct.pack("=8I", *r) for r in nodes),
        bytes(names),
        f64s,
        ints,
    )

sock = socket.socket(fileno=int(os.environ["FY_TIGHT_SOCK_FD"]))
data, ancdata, _, _ = sock.recvmsg(32, socket.CMSG_SPACE(4))
eid, op, _st, sidx, _pb, rb = struct.unpack("=QIiIIQ", data)
shm_fd = [struct.unpack("i", cdata[:4])[0] for lvl, ct, cdata in ancdata if lvl == socket.SOL_SOCKET and ct == socket.SCM_RIGHTS][0]
mm = mmap.mmap(shm_fd, rb, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
os.close(shm_fd)

slot_stride = struct.unpack_from("=Q", mm, 24)[0]
sock.sendall(struct.pack("=QIiIIQ", eid, op, 0, sidx, 0, 1))

while True:
    frame = sock.recv(32)
    if not frame or len(frame) < 32: break
    eid, op, _st, sidx, _pb, _aux = struct.unpack("=QIiIIQ", frame)
    if op == 99:
        sock.sendall(struct.pack("=QIiIIQ", eid, op, 0, sidx, 0, 0))
        break
    if op != 3:
        sock.sendall(struct.pack("=QIiIIQ", eid, op, 0, sidx, 0, 0))
        continue
    sb = 128 + sidx * slot_stride
    n_off, nm_off, f_off, i_off, n_len, nm_len, f_len, i_len, roff, rmax = struct.unpack_from("=QQQQIIIIQQ", mm, sb)
    fvals = struct.unpack_from(f"={f_len}d", mm, sb + f_off) if f_len else ()
    ivals = struct.unpack_from(f"={i_len}q", mm, sb + i_off) if i_len else ()
    req = decode_tree(mm[sb+n_off:sb+n_off+n_len*4], mm[sb+nm_off:sb+nm_off+nm_len], fvals, ivals)

    scale = float(req.get("parameters", {}).get("scale", 1.0))
    eq_in = dict(req.get("inputs", {}).get("equilibrium", {}))
    eq_out = {
        "type": "fyo:equilibrium",
        "worker_pid": os.getpid(),
        "step_id": req.get("step_id", ""),
        "b0": float(eq_in.get("b0", 1.0)) * scale if isinstance(eq_in.get("b0"), (int, float)) else scale,
        "weights": [1.0 * scale, 2.0 * scale],
    }
    reply = {"outputs": {"equilibrium": eq_out}, "refused": False}
    rn, rnm, rf, ri = encode_tree(reply)
    a8 = lambda x: (x + 7) & ~7
    rn_o = a8(roff + 64)
    rnm_o = a8(rn_o + len(rn))
    rf_o = a8(rnm_o + len(rnm))
    ri_o = a8(rf_o + len(rf) * 8)
    rend = a8(ri_o + len(ri) * 8)
    assert rend <= roff + rmax
    mm[sb+rn_o:sb+rn_o+len(rn)] = rn
    mm[sb+rnm_o:sb+rnm_o+len(rnm)] = rnm
    if rf: struct.pack_into(f"={len(rf)}d", mm, sb + rf_o, *rf)
    if ri: struct.pack_into(f"={len(ri)}q", mm, sb + ri_o, *ri)
    struct.pack_into("=QQQQIIIIQQ", mm, sb + roff, rn_o, rnm_o, rf_o, ri_o, len(rn)//4, len(rnm), len(rf), len(ri), 0, 0)
    sock.sendall(struct.pack("=QIiIIQ", eid, op, 0, sidx, rend - roff, 0))
"#,
        )
        .unwrap();

        let manifest = dir.join("shm_eq.op.jsonld");
        std::fs::write(
            &manifest,
            format!(
                r#"{{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "ext/test/shm_eq",
              "capability_version": "0.1.0",
              "exposed_port": [
                {{"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "input", "expects_kind": "fyo:equilibrium", "required": true}},
                {{"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "output", "expects_kind": "fyo:equilibrium", "required": true}}
              ],
              "exposed_parameter": [
                {{"@type": "spo:ParameterDefinition", "parameter_name": "scale", "value_type": "float", "default_value": "1.0", "required": false}}
              ],
              "execution": {{
                "transport": "shm-worker",
                "command": ["{py}", "shm_op.py"],
                "timeout_s": 5,
                "deterministic": true,
                "digest_files": ["shm_op.py"]
              }}
            }}"#
            ),
        )
        .unwrap();

        let reg = Arc::new(ExternalRegistry::load_from_paths(&[manifest]).unwrap());
        let exec = ExternalProcessExecutor::new(Arc::clone(&reg));
        let out_root = dir.join("workflow_out");
        std::fs::create_dir_all(&out_root).unwrap();

        let mut in_eq = Map::new();
        in_eq.insert("type", Node::Str("fyo:equilibrium".to_string()));
        in_eq.insert("b0", Node::Float(2.5));
        let mut inputs = Map::new();
        inputs.insert("equilibrium", Node::Map(in_eq));

        let mut s1_set = Map::new();
        s1_set.insert("scale", Node::Float(2.0));
        let step1 = WorkflowStep {
            id: "sweep_1".to_string(),
            types: vec!["spo:Step".to_string()],
            operator: "ext/test/shm_eq".to_string(),
            inputs: Map::new(),
            outputs: Vec::new(),
            settings: s1_set,
        };
        let args = Args::default();
        let r1 = exec
            .execute(&StepContext {
                workflow_id: Some("wf/shm"),
                step: &step1,
                inputs: &inputs,
                out_dir: Some(&out_root),
                base_dir: Some(&dir),
                offline: true,
                is_single_step: false,
                args: &args,
            })
            .unwrap();
        assert!(!r1.refused);
        let eq1 = r1.outputs.get("equilibrium").unwrap();
        assert_eq!(eq1.get("b0").and_then(Node::as_f64), Some(5.0));
        let pid1 = eq1.get("worker_pid").and_then(Node::as_i64).unwrap();

        // Second sweep step must reuse the exact same resident worker PID & create no temp files.
        let mut s2_set = Map::new();
        s2_set.insert("scale", Node::Float(3.0));
        let step2 = WorkflowStep {
            id: "sweep_2".to_string(),
            settings: s2_set,
            ..step1
        };
        let r2 = exec
            .execute(&StepContext {
                workflow_id: Some("wf/shm"),
                step: &step2,
                inputs: &inputs,
                out_dir: Some(&out_root),
                base_dir: Some(&dir),
                offline: true,
                is_single_step: false,
                args: &args,
            })
            .unwrap();
        let eq2 = r2.outputs.get("equilibrium").unwrap();
        assert_eq!(eq2.get("b0").and_then(Node::as_f64), Some(7.5));
        assert_eq!(eq2.get("worker_pid").and_then(Node::as_i64), Some(pid1));
        assert!(
            !out_root.join("steps").exists(),
            "shm-worker must not materialize plan/record temp directories"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

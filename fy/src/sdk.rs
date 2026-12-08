//! In-process FYO / JSON-LD SDK layer shared by native bindings (`fy-py`) and tooling.
//!
//! All public functions accept and return JSON / JSON-LD (`serde_json::Value`) or raw L1 text,
//! keeping UI/CLI concerns out of library consumers while staying bit-aligned with `fy`.

#[cfg(feature = "builtin-kernel")]
use crate::case::{self, Produced, RecordInputs};
#[cfg(feature = "builtin-kernel")]
use crate::checksum::sha256_hex;
use crate::cli::validate as cli_validate;
use crate::data_ops;
#[cfg(feature = "builtin-kernel")]
use crate::eq_workflow;
use crate::json as sp_json;
#[cfg(feature = "builtin-kernel")]
use crate::kernel::{Kernel, KernelError};
use crate::node::Node;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct ScopedTempDir(PathBuf);

impl ScopedTempDir {
    fn new(prefix: &str) -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fylite-sdk-{prefix}-{}-{nonce}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn node_to_value(node: &Node) -> Result<Value, String> {
    let text = sp_json::to_string(node, false);
    serde_json::from_str(&text).map_err(|e| format!("Node -> JSON error: {e}"))
}

fn apply_facts_roots(roots: &[String]) {
    if !roots.is_empty() {
        let parsed = data_ops::parse_roots(roots.iter().map(String::as_str));
        data_ops::use_roots(Some(parsed.clone()));
        sp_data::facts::use_roots(Some(parsed));
    }
}

/// Return build capabilities, embedded devices, and bridge/kernel identity metadata.
pub fn capabilities() -> Result<Value, String> {
    let mut features = Vec::new();
    if cfg!(feature = "cli") {
        features.push("cli");
    }
    if cfg!(feature = "cli_core") {
        features.push("cli_core");
    }
    if cfg!(feature = "cli_static") {
        features.push("cli_static");
    }
    if cfg!(feature = "builtin-kernel") {
        features.push("builtin-kernel");
    }
    if cfg!(feature = "builtin-dida") {
        features.push("builtin-dida");
    }
    if cfg!(feature = "diag") {
        features.push("diag");
    }
    if cfg!(feature = "mdsip") {
        features.push("mdsip");
    }
    if cfg!(feature = "static") {
        features.push("static");
    }

    let builtins: Vec<&str> = crate::embedded_facts::builtin_devices()
        .into_iter()
        .map(|(slug, _)| slug)
        .collect();
    #[cfg(feature = "builtin-kernel")]
    let identity = dispatch(&json!({ "operation": "identity" })).ok();
    #[cfg(not(feature = "builtin-kernel"))]
    let identity: Option<Value> = None;

    Ok(json!({
        "ok": true,
        "backend": "fy_py",
        "version": env!("CARGO_PKG_VERSION"),
        "spdata_identity": sp_data::IDENTITY,
        "builtin_kernel": cfg!(feature = "builtin-kernel"),
        "builtin_dida": cfg!(feature = "builtin-dida"),
        "diag_enabled": cfg!(feature = "diag"),
        "builtin_devices": builtins,
        "features": features,
        "identity": identity,
    }))
}

/// Forward an operations bridge request JSON (`identity`, `canonical`, `prepare`, `case`, `tree`, etc.).
#[cfg(feature = "builtin-kernel")]
pub fn dispatch(request: &Value) -> Result<Value, String> {
    crate::bridge::dispatch(request)
}

#[cfg(not(feature = "builtin-kernel"))]
pub fn dispatch(_request: &Value) -> Result<Value, String> {
    Err(format!(
        "ERR_SCOPE ({}): sdk::dispatch requires feature `builtin-kernel`",
        sp_doc::dispatch::ERR_SCOPE
    ))
}

/// Validate a `device`, `plan`, `observations`, or `cert` payload (path, slug, or raw text).
pub fn validate(kind: &str, payload: &str, options: Option<&Value>) -> Result<Value, String> {
    let opts = options.and_then(Value::as_object);
    if let Some(facts) = opts.and_then(|m| m.get("facts")).and_then(Value::as_array) {
        let list: Vec<String> = facts
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        apply_facts_roots(&list);
    }

    let mut rep = cli_validate::Report::default();
    let _tmp_guard: Option<ScopedTempDir>;

    match kind {
        "device" => {
            _tmp_guard = None;
            let require_circuit = opts
                .and_then(|m| m.get("require_circuit"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let require_magnetics = opts
                .and_then(|m| m.get("require_magnetics"))
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let trimmed = payload.trim_start();
            if trimmed.starts_with('{') {
                let tmp = ScopedTempDir::new("val-dev")?;
                let p = tmp.path().join("device.jsonld");
                fs::write(&p, payload.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
                cli_validate::validate_device(
                    p.to_str().ok_or("non-UTF8 temp path")?,
                    require_circuit,
                    require_magnetics,
                    &mut rep,
                );
            } else {
                cli_validate::validate_device(payload, require_circuit, require_magnetics, &mut rep);
            }
        }
        "plan" => {
            let candidate = Path::new(payload);
            if candidate.is_file() {
                _tmp_guard = None;
                cli_validate::validate_plan(candidate, &mut rep);
            } else {
                let format = opts
                    .and_then(|m| m.get("format"))
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| {
                        let t = payload.trim_start();
                        if t.starts_with('{') || t.starts_with('[') {
                            "jsonld"
                        } else if t.contains("mode:") {
                            "yaml"
                        } else {
                            "toml"
                        }
                    });
                let ext = match format {
                    "toml" => "toml",
                    "yaml" | "yml" => "yaml",
                    _ => "jsonld",
                };
                let tmp = ScopedTempDir::new("val-plan")?;
                let p = tmp.path().join(format!("plan.{ext}"));
                fs::write(&p, payload.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
                _tmp_guard = Some(tmp);
                cli_validate::validate_plan(&p, &mut rep);
            }
        }
        "observations" => {
            let candidate = Path::new(payload);
            if candidate.is_file() {
                _tmp_guard = None;
                cli_validate::validate_observations(candidate, &mut rep);
            } else {
                let tmp = ScopedTempDir::new("val-obs")?;
                let p = tmp.path().join("observations.json");
                fs::write(&p, payload.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
                _tmp_guard = Some(tmp);
                cli_validate::validate_observations(&p, &mut rep);
            }
        }
        "cert" => {
            let candidate = Path::new(payload);
            if candidate.is_file() {
                _tmp_guard = None;
                cli_validate::validate_cert(candidate, &mut rep);
            } else {
                let tmp = ScopedTempDir::new("val-cert")?;
                let p = tmp.path().join("cert.json");
                fs::write(&p, payload.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
                _tmp_guard = Some(tmp);
                cli_validate::validate_cert(&p, &mut rep);
            }
        }
        other => {
            return Err(format!(
                "sdk::validate: unknown kind {other:?} (expected device, plan, observations, or cert)"
            ));
        }
    }

    let ok = rep.errors.is_empty();
    let mut details = serde_json::Map::new();
    for (k, v) in rep.details {
        details.insert(k, node_to_value(&v)?);
    }

    Ok(json!({
        "ok": ok,
        "errors": rep.errors,
        "warnings": rep.warnings,
        "details": Value::Object(details),
    }))
}

fn override_value_string(val: &Value) -> Result<String, String> {
    match val {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.to_string()),
        Value::Number(n) => Ok(n.to_string()),
        other => serde_json::to_string(other).map_err(|e| e.to_string()),
    }
}

/// Compile an L1 configuration (`toml`, `yaml`, or default `mode` name) + overrides into L2 `spo:ComputationPlan` JSON-LD.
pub fn compile_l1(
    text: &str,
    format: &str,
    device_override: Option<&str>,
    overrides: Option<&Value>,
) -> Result<Value, String> {
    let mut cfg = match format.to_ascii_lowercase().as_str() {
        "mode" => {
            let mode = crate::l1_config::parse_mode(text.trim())
                .ok_or_else(|| format!("unknown L1 mode {:?}", text.trim()))?;
            crate::l1_config::default_for_mode(mode, device_override)
        }
        "toml" => crate::l1_config::parse_text(text, false, "<sdk:toml>")?,
        "yaml" | "yml" => crate::l1_config::parse_text(text, true, "<sdk:yaml>")?,
        other => {
            return Err(format!(
                "sdk::compile_l1: unsupported format {other:?} (expected toml, yaml, or mode)"
            ));
        }
    };

    if let Some(dev) = device_override.map(str::trim).filter(|s| !s.is_empty()) {
        cfg.device = dev.to_string();
    }

    if let Some(map) = overrides.and_then(Value::as_object) {
        if let Some(facts) = map.get("facts").and_then(Value::as_array) {
            let list: Vec<String> = facts
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            apply_facts_roots(&list);
        }
        let mut open_args = Vec::new();
        for (k, v) in map {
            if k == "facts" || k == "device" || v.is_null() {
                continue;
            }
            if k == "device" {
                continue;
            }
            open_args.push(crate::cli::OpenArg {
                key: k.clone(),
                value: Some(override_value_string(v)?),
                spelling: crate::cli::Spelling::Bare,
            });
        }
        if !open_args.is_empty() {
            crate::l1_config::apply_cli_overrides(&mut cfg, &open_args)?;
        }
    }

    let (_, dev_node) = cli_validate::load_device_node(&cfg.device)?;
    let compiled = crate::l1_config::compile_to_plan_node(&cfg, &dev_node)?;
    node_to_value(&compiled)
}

#[cfg(feature = "builtin-kernel")]
fn write_text_file(path: &Path, text: &str) -> Result<(String, usize), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((sha256_hex(text.as_bytes()), text.len()))
}

/// Execute an L2 `spo:ComputationPlan` JSON-LD document in-process and return structured FYO outputs & `record.jsonld`.
#[cfg(feature = "builtin-kernel")]
pub fn run_plan(
    plan_jsonld: &str,
    record_dir: Option<&Path>,
    base_dir: Option<&Path>,
) -> Result<Value, String> {
    let persist = record_dir.is_some();
    let _tmp_guard = if record_dir.is_none() {
        Some(ScopedTempDir::new("run-plan")?)
    } else {
        None
    };
    let effective_dir = record_dir.unwrap_or_else(|| _tmp_guard.as_ref().unwrap().path());
    fs::create_dir_all(effective_dir).map_err(|e| format!("{}: {e}", effective_dir.display()))?;

    let base = base_dir.unwrap_or(effective_dir);
    let (_start_secs, started_at) = case::now_iso();
    let plan_node =
        sp_json::parse(plan_jsonld).map_err(|e| format!("invalid L2 plan JSON-LD: {e:?}"))?;
    let plan_pretty = sp_json::to_string(&plan_node, true) + "\n";

    let plan_src = case::Source {
        path: effective_dir.join("plan.jsonld"),
        id: plan_node.get("@id").and_then(Node::as_str).map(str::to_string),
        sha256: sha256_hex(plan_pretty.as_bytes()),
        bytes: plan_pretty.len(),
    };
    #[cfg(all(feature = "diag", feature = "builtin-kernel"))]
    for code in ["dida_assimilate", "dida_reconstruct", "dida_uq"] {
        fy_kernel::document::case::register_external_operator(code);
    }
    let plan = case::compose(vec![(plan_src, plan_node.clone())])
        .map_err(|e| format!("plan compose error: {e}"))?;

    let tag = plan.code.rsplit('/').next().unwrap_or("run");
    let record_id = format!("run/{}-{}", started_at.replace([':', '-'], ""), tag);

    if persist {
        let _ = write_text_file(&effective_dir.join("plan.jsonld"), &plan_pretty)?;
    }

    let (slots, resolved) = case::resolve_inputs_any(&plan, &[base, effective_dir])
        .map_err(|e| format!("resolve inputs error: {}", e.0))?;
    let (numbers, texts) = plan
        .kernel_settings()
        .map_err(|e| format!("kernel settings error: {}", e.0))?;

    let native_fast = plan.bar() == "fast_pulse";
    let native_universal = plan.bar() == "universal_pulse";
    let native_lifecycle = plan.bar() == crate::graph_lifecycle::PORT;
    let native_graph = plan.bar() == "graph_transport"
        && texts
            .iter()
            .any(|(key, value)| key == "physics_mode" && value.trim() == "full");
    let native_dida = matches!(
        plan.code.as_str(),
        "code/dida_assimilate" | "code/dida_reconstruct" | "code/dida_uq"
    );

    if native_dida {
        crate::kernel::check_dida_scope_refusal(&plan.code)
            .map_err(|e| format!("refusal [{}]: {}", e.message, e.code))?;
    }

    let native_pulse = native_fast || native_universal || native_graph || native_lifecycle;
    let kernel = if native_pulse || (native_dida && cfg!(feature = "diag")) {
        None
    } else {
        Some(Kernel::load(None).map_err(|e| format!("kernel load error: {}", e.message))?)
    };
    let mut kernel_sha = kernel.as_ref().and_then(|k| k.sha256());

    let mut fyo_docs: Option<Vec<(String, Node)>> = None;
    let result = if native_pulse {
        let mut tree = case::plan_tree(&numbers, &texts, &resolved, &slots);
        let fail = |message| KernelError { code: -3, message };
        (|| {
            let fingerprint = std::env::current_exe()
                .ok()
                .and_then(|p| crate::pulse_snapshot::executable_fingerprint(&p).ok())
                .unwrap_or_else(|| sha256_hex(b"fylite-fy-py"));
            kernel_sha = Some(fingerprint.clone());
            let interval = crate::pulse_snapshot::DEFAULT_INTERVAL;
            if native_fast {
                if let Some(discharge) = &plan.discharge {
                    tree.set("about_discharge", discharge.clone())
                        .map_err(|err| fail(format!("about_discharge: {err:?}")))?;
                }
                crate::pulse_snapshot::run_bound_miller(
                    &tree,
                    effective_dir,
                    &record_id,
                    &fingerprint,
                    interval,
                    None,
                )
            } else if native_universal {
                if let Some(discharge) = &plan.discharge {
                    tree.set("about_discharge", discharge.clone())
                        .map_err(|err| fail(format!("about_discharge: {err:?}")))?;
                }
                crate::pulse_snapshot::run_bound_universal(
                    &tree,
                    effective_dir,
                    &record_id,
                    &fingerprint,
                    interval,
                    None,
                )
            } else if native_lifecycle {
                crate::graph_lifecycle::run_bound(&resolved, effective_dir, &fingerprint, interval, None)
            } else {
                crate::pulse_snapshot::run_bound_graph(
                    &tree,
                    effective_dir,
                    &fingerprint,
                    interval,
                    None,
                )
            }
        })()
    } else if native_dida {
        #[cfg(feature = "diag")]
        {
            let fingerprint = std::env::current_exe()
                .ok()
                .and_then(|p| crate::pulse_snapshot::executable_fingerprint(&p).ok())
                .unwrap_or_else(|| sha256_hex(b"fylite-fy-py"));
            kernel_sha = Some(fingerprint);
            let tree = case::plan_tree(&numbers, &texts, &resolved, &slots);
            if plan.code == "code/dida_reconstruct" && tree.get("inputs/device").is_some() {
                fy_dida::reconstruct::diagnostic_reconstruct::reconstruct_magnetic_tree(&tree)
                    .map_err(|message| KernelError { code: -3, message })
                    .and_then(|rec| {
                        case::outcome_from_record(&rec)
                            .map_err(|e| KernelError { code: -6, message: e.0 })
                    })
            } else {
                let normalized = sp_data::dida_fyo::normalize_request(&tree, &plan.code)
                    .map_err(|message| KernelError { code: -2, message });
                normalized
                    .and_then(|req| {
                        fy_dida::fyo::run_fyo_node(&plan.code, &req)
                            .map_err(crate::host::services::fyo_error_to_kernel)
                    })
                    .and_then(|raw_fyo| {
                        sp_data::dida_fyo::package_invocation(&plan.code, &raw_fyo, Some(&record_id))
                            .map_err(|message| KernelError { code: -6, message })
                    })
                    .map(|packaged| {
                        fyo_docs = Some(sp_data::dida_fyo::extract_documents(&packaged));
                        (
                            crate::cli::run::outcome_metadata_from_fyo(&packaged),
                            crate::kernel::RawOutcome::default(),
                        )
                    })
            }
        }
        #[cfg(not(feature = "diag"))]
        {
            Err(KernelError {
                code: -33,
                message: "diag feature disabled".into(),
            })
        }
    } else if let Some(k) = &kernel {
        if k.has_tree_door() {
            let tree = case::plan_tree(&numbers, &texts, &resolved, &slots);
            k.run_tree(&plan.code, &tree).and_then(|rec| {
                case::outcome_from_record(&rec)
                    .map_err(|e| KernelError { code: -6, message: e.0 })
            })
        } else {
            k.run_case(&plan.code, &numbers, &texts, &slots)
                .and_then(|raw| {
                    case::parse_outcome(&raw)
                        .map(|o| (o, raw))
                        .map_err(|e| KernelError { code: -5, message: e.0 })
                })
        }
    } else {
        Err(KernelError {
            code: -4,
            message: "missing execution kernel".into(),
        })
    };

    let (_end_secs, ended_at) = case::now_iso();
    let mut produced: Vec<Produced> = Vec::new();
    let mut outputs_json = serde_json::Map::new();

    let outcome = match &result {
        Ok((o, raw)) => {
            let prebuilt_docs = fyo_docs.take();
            let direct_fyo = prebuilt_docs.is_some();
            let mut docs = prebuilt_docs.unwrap_or_else(|| case::documents(o, raw, &record_id));
            if !docs.iter().any(|(ids, _)| ids == "equilibrium") {
                if let Some(eq_doc) = eq_workflow::build_equilibrium_fyo_doc(o, raw, &record_id)? {
                    docs.insert(0, ("equilibrium".into(), eq_doc));
                }
            }

            for (ids, doc) in docs {
                let file = format!("{ids}.fyo.jsonld");
                let text = sp_json::to_string(&doc, true) + "\n";
                let (sha, bytes) = if persist {
                    write_text_file(&effective_dir.join(&file), &text)?
                } else {
                    (sha256_hex(text.as_bytes()), text.len())
                };
                let doc_val: Value =
                    serde_json::from_str(&text).map_err(|e| format!("output {ids} JSON error: {e}"))?;
                outputs_json.insert(ids.clone(), doc_val);

                #[cfg(feature = "diag")]
                let fields = if direct_fyo {
                    sp_data::dida_fyo::doc_field_labels(&doc, &ids)
                } else {
                    case::field_labels(o, &ids)
                };
                #[cfg(not(feature = "diag"))]
                let fields = {
                    let _ = direct_fyo;
                    case::field_labels(o, &ids)
                };

                produced.push(Produced {
                    port: ids.clone(),
                    doc_id: format!("{record_id}/{ids}"),
                    doc_type: format!("fyo:{ids}"),
                    storage_uri: file,
                    format_iri: case::LD_JSON.to_string(),
                    sha256: sha,
                    bytes,
                    fields,
                    inline: (ids == "entry" && o.record.is_some()).then(|| doc.clone()),
                });
            }
            Some(o.clone())
        }
        Err(_) => None,
    };

    let rec = case::record(&RecordInputs {
        plan: &plan,
        plan_file: persist.then_some("plan.jsonld"),
        resolved: &resolved,
        kernel: kernel.as_deref(),
        kernel_sha256: kernel_sha,
        run_state: outcome.as_ref().map(case::outcome_run_state),
        outcome: outcome.as_ref(),
        refusal: result.as_ref().err(),
        produced: &produced,
        started_at,
        ended_at,
        record_id,
    });
    let rec_text = sp_json::to_string(&rec, true) + "\n";
    if persist {
        let _ = write_text_file(&effective_dir.join("record.jsonld"), &rec_text)?;
    }

    let plan_val: Value =
        serde_json::from_str(&plan_pretty).map_err(|e| format!("plan JSON error: {e}"))?;
    let rec_val: Value =
        serde_json::from_str(&rec_text).map_err(|e| format!("record JSON error: {e}"))?;
    let run_state = rec_val["run_state"]
        .as_str()
        .unwrap_or("failed")
        .to_string();

    let (refused, error_msg, error_code) = match &result {
        Ok(_) => (false, Value::Null, Value::Null),
        Err(err) => (true, json!(err.message), json!(err.code)),
    };

    Ok(json!({
        "run_state": run_state,
        "refused": refused,
        "error": error_msg,
        "error_code": error_code,
        "record_dir": record_dir.map(|p| p.display().to_string()),
        "plan": plan_val,
        "record": rec_val,
        "outputs": Value::Object(outputs_json),
    }))
}

/// Execute an L2 `spo:ComputationPlan` JSON-LD document in-process and return structured FYO outputs & `record.jsonld`.
#[cfg(not(feature = "builtin-kernel"))]
pub fn run_plan(
    _plan_jsonld: &str,
    _record_dir: Option<&Path>,
    _base_dir: Option<&Path>,
) -> Result<Value, String> {
    Err(format!(
        "ERR_SCOPE ({}): sdk::run_plan requires feature `builtin-kernel`",
        sp_doc::dispatch::ERR_SCOPE
    ))
}

/// Dispatch native FYO equilibrium workflows (`solovev`, `reconstruct`, `inspect`).
#[cfg(feature = "builtin-kernel")]
pub fn run_eq(action: &str, req: &Value, record_dir: &Path) -> Result<Value, String> {
    if let Some(facts) = req.get("facts").and_then(Value::as_array) {
        let list: Vec<String> = facts
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        apply_facts_roots(&list);
    }

    match action {
        "solovev" => {
            let nr = req.get("nr").and_then(Value::as_u64).unwrap_or(65) as usize;
            let method = req
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("uniform_fdm")
                .to_string();
            let stop_after = req
                .get("stop_after")
                .and_then(Value::as_str)
                .map(str::to_string);
            let resume_from = req
                .get("resume_from")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let manifest = eq_workflow::solovev::run(&eq_workflow::solovev::SolovevRequest {
                nr,
                method,
                record_dir: record_dir.to_path_buf(),
                stop_after,
                resume_from,
            })?;
            serde_json::to_value(manifest).map_err(|e| e.to_string())
        }
        "reconstruct" => {
            let _tmp_guard: Option<ScopedTempDir>;
            let config_path = if let Some(cfg_str) = req.get("config_path").and_then(Value::as_str) {
                _tmp_guard = None;
                PathBuf::from(cfg_str)
            } else if let Some(bundle) = req.get("bundle") {
                let tmp = ScopedTempDir::new("eq-recon-bundle")?;
                let p = tmp.path().join("bundle.json");
                let text = serde_json::to_string_pretty(bundle).map_err(|e| e.to_string())?;
                fs::write(&p, text.as_bytes()).map_err(|e| format!("{}: {e}", p.display()))?;
                _tmp_guard = Some(tmp);
                p
            } else {
                return Err("run_eq('reconstruct') requires `config_path` or `bundle`".into());
            };
            let device_override = req
                .get("device")
                .and_then(Value::as_str)
                .map(str::to_string);
            let stop_after = req
                .get("stop_after")
                .and_then(Value::as_str)
                .map(str::to_string);
            let resume_from = req
                .get("resume_from")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let manifest =
                eq_workflow::reconstruct::run(&eq_workflow::reconstruct::ReconstructRequest {
                    config_path,
                    device_override,
                    record_dir: record_dir.to_path_buf(),
                    stop_after,
                    resume_from,
                })?;
            serde_json::to_value(manifest).map_err(|e| e.to_string())
        }
        "inspect" => eq_workflow::inspect::run(&eq_workflow::inspect::InspectRequest {
            record_dir: record_dir.to_path_buf(),
            stage: req.get("stage").and_then(Value::as_str).map(str::to_string),
            channel: req
                .get("channel")
                .and_then(Value::as_str)
                .map(str::to_string),
            compare_dir: req
                .get("compare")
                .and_then(Value::as_str)
                .map(PathBuf::from),
        }),
        other => Err(format!(
            "sdk::run_eq: unknown action {other:?} (expected solovev, reconstruct, or inspect)"
        )),
    }
}

#[cfg(not(feature = "builtin-kernel"))]
pub fn run_eq(_action: &str, _req: &Value, _record_dir: &Path) -> Result<Value, String> {
    Err(format!(
        "ERR_SCOPE ({}): sdk::run_eq requires feature `builtin-kernel`",
        sp_doc::dispatch::ERR_SCOPE
    ))
}

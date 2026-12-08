//! Native FYO-aligned equilibrium workflows (`fy run eq`).
//!
//! Converges Solov'ev fixed-boundary benchmarks, equilibrium reconstructions, and
//! read-only stage/channel/diff inspection into the single `fy` binary using in-process
//! `fy_kernel` operators and canonical FYO / JSON-LD / COCOS 17 semantics.

pub mod inspect;
pub mod reconstruct;
pub mod solovev;

use crate::case::{self, Produced, RecordInputs, Resolved, Source};
use crate::checksum::sha256_hex;
use crate::document::Node;
use crate::json as sp_json;
use crate::kernel::Kernel;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const STAGES_SCHEMA: &str = "fylite.eq_stages/1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StageEntry {
    pub id: String,
    pub label: String,
    pub status: String,
    pub artifact: Option<String>,
    pub sha256: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    #[serde(default)]
    pub summary: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StagesManifest {
    pub schema: String,
    pub workflow: String,
    pub record_id: String,
    pub run_state: String,
    pub stages: Vec<StageEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_badge: Option<Value>,
}

pub fn now_iso() -> String {
    case::now_iso().1
}

/// Write UTF-8 text atomically via a sibling temporary file and return `(sha256, byte_len)`.
pub fn write_text_atomic(path: &Path, text: &str) -> Result<(String, usize), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("artifact");
    let tmp = path.with_file_name(format!(".{file_name}.{}.{nonce}.tmp", std::process::id()));
    fs::write(&tmp, text.as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })?;
    let bytes = text.as_bytes();
    Ok((sha256_hex(bytes), bytes.len()))
}

pub fn write_json_atomic(path: &Path, value: &Value) -> Result<(String, usize), String> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| format!("{}: JSON serialize error: {e}", path.display()))?
        + "\n";
    write_text_atomic(path, &text)
}

pub fn read_json_value(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: invalid JSON: {e}", path.display()))
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("{}: artifact must be a regular non-symlink file", path.display()));
    }
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(sha256_hex(&bytes))
}

pub fn node_to_json(node: &Node) -> Result<Value, String> {
    let text = sp_json::to_string(node, false);
    serde_json::from_str(&text).map_err(|e| format!("Node->Value JSON error: {e}"))
}

pub fn json_to_node(val: &Value) -> Result<Node, String> {
    let text = serde_json::to_string(val).map_err(|e| format!("Value->Node JSON error: {e}"))?;
    sp_json::parse(&text).map_err(|e| format!("Node parse error: {e:?}"))
}

pub fn load_device(spec: &str) -> Result<(String, Node), String> {
    crate::cli::validate::load_device_node(spec)
}

pub fn record_id_for_dir(dir: &Path) -> String {
    dir.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("eq-run")
        .to_string()
}

pub fn fact_map(outcome: &case::Outcome) -> BTreeMap<String, f64> {
    outcome
        .facts
        .iter()
        .map(|(k, _, v)| (k.clone(), *v))
        .collect()
}

/// Build canonical `fylite.trust-badge/1` payload aligned with `pulse_snapshot.rs`.
pub fn build_eq_trust_badge(
    tier: &str,
    converged: bool,
    gate_passed: Option<bool>,
    in_domain: bool,
    residual: f64,
    iterations: usize,
    terminal_reason: Option<String>,
) -> Value {
    let status = if !converged || gate_passed == Some(false) {
        "degraded"
    } else if !in_domain || terminal_reason.is_some() {
        "caution"
    } else {
        "verified"
    };
    json!({
        "schema": "fylite.trust-badge/1",
        "tier": tier,
        "status": status,
        "conservation": {
            "conserved": converged && gate_passed.unwrap_or(true),
            "max_inventory_rel": 0.0,
            "max_flux_rel": if residual.is_finite() { Some(residual) } else { None::<f64> },
            "max_em_rel": if residual.is_finite() { residual } else { 0.0 },
        },
        "domain": {
            "in_validity_domain": in_domain,
            "extrapolation_flag": !in_domain,
            "surrogate_domain_policy": Value::Null,
            "eped_in_domain": Value::Null,
        },
        "solver": {
            "accepted_steps": iterations,
            "rejected_trials": 0,
            "max_equation_budget_ratio": if residual.is_finite() { residual } else { 0.0 },
            "max_interface_defect": 0.0,
            "terminal_reason": terminal_reason,
        },
        "benchmark": crate::pulse_snapshot::benchmark_trust_metadata().clone(),
    })
}

/// Verify and copy a completed/reused stage artifact from `--resume-from <dir>`.
pub fn try_reuse_stage(
    resume_dir: &Path,
    record_dir: &Path,
    stage_id: &str,
    extra_files: &[&str],
) -> Result<Option<StageEntry>, String> {
    let manifest_path = resume_dir.join("stages.json");
    if !manifest_path.is_file() {
        return Err(format!(
            "--resume-from {}: missing stages.json",
            resume_dir.display()
        ));
    }
    let manifest: StagesManifest = serde_json::from_value(read_json_value(&manifest_path)?)
        .map_err(|e| format!("invalid stages.json in {}: {e}", resume_dir.display()))?;
    let Some(entry) = manifest.stages.iter().find(|s| s.id == stage_id) else {
        return Ok(None);
    };
    if !matches!(entry.status.as_str(), "completed" | "reused") {
        return Ok(None);
    }
    let Some(artifact_rel) = entry.artifact.as_deref() else {
        return Ok(None);
    };
    let Some(expected_sha) = entry.sha256.as_deref() else {
        return Ok(None);
    };
    let src = resume_dir.join(artifact_rel);
    let actual_sha = sha256_file(&src).map_err(|e| {
        format!("--resume-from stage `{stage_id}` integrity check failed: {e}")
    })?;
    if actual_sha != expected_sha {
        return Err(format!(
            "--resume-from stage `{stage_id}` SHA-256 mismatch for {artifact_rel}: expected {expected_sha}, got {actual_sha}"
        ));
    }
    let dst = record_dir.join(artifact_rel);
    if dst != src {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::copy(&src, &dst).map_err(|e| format!("copy {artifact_rel}: {e}"))?;
    }
    for extra in extra_files {
        let extra_src = resume_dir.join(extra);
        let extra_dst = record_dir.join(extra);
        if extra_src.is_file() && extra_dst != extra_src {
            if let Some(parent) = extra_dst.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            fs::copy(&extra_src, &extra_dst).map_err(|e| format!("copy {extra}: {e}"))?;
        }
    }
    let mut reused = entry.clone();
    reused.status = "reused".into();
    Ok(Some(reused))
}

/// Materialize a canonical `fyo:equilibrium` document from flat `Outcome` fields
/// when a kernel door (such as `code/fixed_boundary`) emits `ids == ""`.
pub fn build_equilibrium_fyo_doc(
    outcome: &case::Outcome,
    raw: &crate::kernel::RawOutcome,
    record_id: &str,
) -> Result<Option<Node>, String> {
    let field_slice = |name: &str| -> Option<&[f64]> {
        let f = outcome
            .fields
            .iter()
            .find(|f| f.path == name || f.path.ends_with(&format!("/{name}")))?;
        let end = f.offset.checked_add(f.len)?;
        raw.data.get(f.offset..end)
    };

    let (Some(psi), Some(grid_r), Some(grid_z)) =
        (field_slice("psi"), field_slice("grid_r"), field_slice("grid_z"))
    else {
        return Ok(None);
    };
    let (nr, nz) = (grid_r.len(), grid_z.len());
    if nr == 0 || nz == 0 || psi.len() != nr * nz {
        return Ok(None);
    }

    let psi_2d: Vec<Vec<f64>> = (0..nr)
        .map(|ir| psi[ir * nz..(ir + 1) * nz].to_vec())
        .collect();

    let mut p1d = serde_json::Map::new();
    for (field_name, fyo_key) in [
        ("psin_1d", "psi_norm"),
        ("pres", "pressure"),
        ("fpol", "f"),
        ("pprime", "dpressure_dpsi"),
        ("ffprim", "f_df_dpsi"),
        ("q", "q"),
        ("q_x", "fylite:q_psi_norm"),
    ] {
        if let Some(arr) = field_slice(field_name) {
            p1d.insert(fyo_key.into(), json!(arr));
        }
    }

    let mut boundary = serde_json::Map::new();
    if let (Some(br), Some(bz)) = (field_slice("boundary_r"), field_slice("boundary_z")) {
        boundary.insert("outline".into(), json!({ "r": br, "z": bz }));
    }

    let facts = fact_map(outcome);
    let mut gq = serde_json::Map::new();
    for (fact_key, fyo_key) in [
        ("ip", "ip"),
        ("psi_axis", "psi_axis"),
        ("psi_bnd", "psi_boundary"),
        ("q0", "q_axis"),
        ("q95", "q_95"),
        ("beta_p", "beta_pol"),
        ("beta_t", "beta_tor"),
        ("li", "li_3"),
        ("volume", "volume"),
    ] {
        if let Some(v) = facts.get(fact_key).copied().filter(|v| v.is_finite()) {
            gq.insert(fyo_key.into(), json!(v));
        }
    }
    if let (Some(ar), Some(az)) = (
        facts.get("axis_r").copied().filter(|v| v.is_finite()),
        facts.get("axis_z").copied().filter(|v| v.is_finite()),
    ) {
        gq.insert("magnetic_axis".into(), json!({ "r": ar, "z": az }));
    }

    let cocos = facts
        .get("cocos")
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| v.round() as i64)
        .unwrap_or(17);

    let eq_val = json!({
        "@context": {
            "fyo": fy_kernel::document::case::FYO,
            "fylite": "https://fusion-yun.github.io/fylite/"
        },
        "@id": format!("{record_id}/equilibrium"),
        "@type": "fyo:equilibrium",
        "fylite:psi_convention": cocos,
        "time_slice": [
            {
                "time": 0.0,
                "boundary": Value::Object(boundary),
                "profiles_1d": Value::Object(p1d),
                "profiles_2d": [
                    {
                        "grid": {
                            "dim1": grid_r,
                            "dim2": grid_z
                        },
                        "psi": psi_2d
                    }
                ],
                "global_quantities": Value::Object(gq)
            }
        ]
    });

    Ok(Some(json_to_node(&eq_val)?))
}

/// Write canonical FYO documents from an in-process kernel outcome, ensuring
/// `entry.fyo.jsonld` carries `record.fylite:trust_badge`, and emit `record.jsonld`.
pub fn write_fyo_record_bundle(
    record_dir: &Path,
    record_id: &str,
    plan_file: &str,
    plan_text: &str,
    kernel: &Kernel,
    outcome: &case::Outcome,
    raw: &crate::kernel::RawOutcome,
    trust_badge: &Value,
    started_at: &str,
    ended_at: &str,
) -> Result<(Vec<Produced>, Value), String> {
    let mut docs = case::documents(outcome, raw, record_id);
    if !docs.iter().any(|(ids, _)| ids == "equilibrium") {
        if let Some(eq_doc) = build_equilibrium_fyo_doc(outcome, raw, record_id)? {
            docs.insert(0, ("equilibrium".into(), eq_doc));
        }
    }
    if !docs.iter().any(|(ids, _)| ids == "entry") {
        let mut ctx = crate::document::Map::new();
        ctx.insert("fyo", fy_kernel::document::case::FYO.into());
        let mut entry = crate::document::Map::new();
        entry.insert("@context", Node::Map(ctx));
        entry.insert("@id", format!("{record_id}/entry").into());
        entry.insert("@type", "fyo:entry".into());
        docs.push(("entry".into(), Node::Map(entry)));
    }

    let badge_node = json_to_node(trust_badge)?;
    let mut produced = Vec::new();
    for (ids, mut doc) in docs {
        if ids == "entry" {
            let mut rec_map = doc
                .get("record")
                .and_then(Node::as_map)
                .cloned()
                .unwrap_or_default();
            rec_map.insert("fylite:trust_badge", badge_node.clone());
            doc.set("record", Node::Map(rec_map))
                .map_err(|e| format!("set entry trust_badge: {e:?}"))?;
        }
        let file = format!("{ids}.fyo.jsonld");
        let text = sp_json::to_string(&doc, true) + "\n";
        let (sha, bytes) = write_text_atomic(&record_dir.join(&file), &text)?;
        let fields = case::field_labels(outcome, &ids);
        produced.push(Produced {
            port: ids.clone(),
            doc_id: format!("{record_id}/{ids}"),
            doc_type: format!("fyo:{ids}"),
            storage_uri: file,
            format_iri: case::LD_JSON.to_string(),
            sha256: sha,
            bytes,
            fields,
            inline: (ids == "entry").then_some(doc),
        });
    }

    let plan_path = record_dir.join(plan_file);
    let plan_bytes = plan_text.as_bytes();
    let plan_src = Source {
        path: plan_path,
        id: Some(format!("plan/{record_id}")),
        sha256: sha256_hex(plan_bytes),
        bytes: plan_bytes.len(),
    };
    let plan_node = sp_json::parse(plan_text).map_err(|e| format!("plan parse: {e:?}"))?;
    let plan = case::compose(vec![(plan_src, plan_node)])
        .map_err(|e| format!("plan compose: {e}"))?;
    let resolved: Vec<Resolved> = Vec::new();

    let rec_node = case::record(&RecordInputs {
        plan: &plan,
        plan_file: Some(plan_file),
        resolved: &resolved,
        kernel: Some(kernel),
        kernel_sha256: kernel.sha256(),
        run_state: Some(case::outcome_run_state(outcome)),
        outcome: Some(outcome),
        refusal: None,
        produced: &produced,
        started_at: started_at.to_string(),
        ended_at: ended_at.to_string(),
        record_id: record_id.to_string(),
    });
    let rec_text = sp_json::to_string(&rec_node, true) + "\n";
    write_text_atomic(&record_dir.join("record.jsonld"), &rec_text)?;
    let rec_val: Value =
        serde_json::from_str(&rec_text).map_err(|e| format!("record.jsonld parse: {e}"))?;
    Ok((produced, rec_val))
}

/// Extract a compact 2D or 1D summary of key EQ quantities from an outcome.
pub fn summarize_eq_facts(facts: &BTreeMap<String, f64>) -> Value {
    let pick = |k: &str| facts.get(k).copied().filter(|v| v.is_finite());
    json!({
        "converged": pick("converged").map(|v| v == 1.0),
        "iterations": pick("iterations"),
        "residual": pick("residual"),
        "ip_A": pick("ip"),
        "axis_r_m": pick("axis_r"),
        "axis_z_m": pick("axis_z"),
        "psi_axis_Wb": pick("psi_axis"),
        "psi_bnd_Wb": pick("psi_bnd"),
        "q0": pick("q0"),
        "q95": pick("q95"),
        "p_axis_Pa": pick("p_axis"),
        "beta_p": pick("beta_p"),
        "beta_t": pick("beta_t"),
        "li": pick("li"),
        "chi2": pick("chi2"),
        "chi2_mag": pick("chi2_mag"),
        "chi2_kin": pick("chi2_kin"),
        "volume_m3": pick("volume"),
    })
}

pub fn build_stage(
    id: &str,
    label: &str,
    status: &str,
    artifact: Option<&str>,
    sha256: Option<String>,
    started_at: Option<String>,
    ended_at: Option<String>,
    summary: Value,
) -> StageEntry {
    StageEntry {
        id: id.into(),
        label: label.into(),
        status: status.into(),
        artifact: artifact.map(str::to_string),
        sha256,
        started_at,
        ended_at,
        summary,
    }
}

pub fn save_stages_manifest(
    record_dir: &Path,
    workflow: &str,
    record_id: &str,
    run_state: &str,
    stages: Vec<StageEntry>,
    trust_badge: Option<Value>,
) -> Result<StagesManifest, String> {
    let manifest = StagesManifest {
        schema: STAGES_SCHEMA.into(),
        workflow: workflow.into(),
        record_id: record_id.into(),
        run_state: run_state.into(),
        stages,
        trust_badge,
    };
    let val = serde_json::to_value(&manifest).map_err(|e| e.to_string())?;
    write_json_atomic(&record_dir.join("stages.json"), &val)?;
    Ok(manifest)
}

/// Helper to generate a clean default record directory if caller omits `--record`.
pub fn default_record_dir(tag: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    PathBuf::from("runs").join(format!("eq-{tag}-{nonce}-{}", std::process::id()))
}

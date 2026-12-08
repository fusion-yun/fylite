//! Read-only FYO equilibrium inspection, channel audit, and run comparison (`fy run eq inspect`).

use super::{read_json_value, sha256_file, StagesManifest};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub struct InspectRequest {
    pub record_dir: PathBuf,
    pub stage: Option<String>,
    pub channel: Option<String>,
    pub compare_dir: Option<PathBuf>,
}

fn load_verified_manifest(record_dir: &Path) -> Result<StagesManifest, String> {
    let manifest_path = record_dir.join("stages.json");
    if !manifest_path.is_file() {
        return Err(format!(
            "{}: missing stages.json (not an eq workflow record)",
            record_dir.display()
        ));
    }
    let manifest: StagesManifest = serde_json::from_value(read_json_value(&manifest_path)?)
        .map_err(|e| format!("{}: invalid stages.json: {e}", record_dir.display()))?;
    for st in &manifest.stages {
        if !matches!(st.status.as_str(), "completed" | "reused") {
            continue;
        }
        let Some(rel) = st.artifact.as_deref() else {
            continue;
        };
        let path = record_dir.join(rel);
        let actual = sha256_file(&path).map_err(|e| {
            format!("stage `{}` artifact verification failed: {e}", st.id)
        })?;
        if let Some(expected) = st.sha256.as_deref() {
            if actual != expected {
                return Err(format!(
                    "stage `{}` artifact `{rel}` SHA-256 mismatch (expected {expected}, got {actual})",
                    st.id
                ));
            }
        }
    }
    Ok(manifest)
}

fn recursive_diff(left: &Value, right: &Value, path: &str, out: &mut Vec<Value>) {
    match (left, right) {
        (Value::Object(lm), Value::Object(rm)) => {
            let keys: BTreeSet<&str> = lm.keys().chain(rm.keys()).map(String::as_str).collect();
            for k in keys {
                let p = if path.is_empty() {
                    k.to_string()
                } else {
                    format!("{path}.{k}")
                };
                match (lm.get(k), rm.get(k)) {
                    (Some(lv), Some(rv)) => recursive_diff(lv, rv, &p, out),
                    (lv, rv) => out.push(json!({
                        "field": p,
                        "change": "missing",
                        "left": lv.cloned().unwrap_or(Value::Null),
                        "right": rv.cloned().unwrap_or(Value::Null),
                    })),
                }
            }
        }
        (Value::Array(la), Value::Array(ra)) => {
            if la != ra {
                let n = la.len().max(ra.len());
                let mut examples = Vec::new();
                let mut changed_count = 0usize;
                for i in 0..n {
                    let lv = la.get(i);
                    let rv = ra.get(i);
                    if lv != rv {
                        changed_count += 1;
                        if examples.len() < 8 {
                            examples.push(json!({
                                "index": i,
                                "left": lv.cloned().unwrap_or(Value::Null),
                                "right": rv.cloned().unwrap_or(Value::Null),
                            }));
                        }
                    }
                }
                out.push(json!({
                    "field": path,
                    "change": "array",
                    "left_count": la.len(),
                    "right_count": ra.len(),
                    "changed_count": changed_count,
                    "examples": examples,
                }));
            }
        }
        _ => {
            if left != right {
                out.push(json!({
                    "field": path,
                    "change": "value",
                    "left": left,
                    "right": right,
                }));
            }
        }
    }
}

fn inspect_channel(record_dir: &Path, spec: &str) -> Result<Value, String> {
    let (kind, idx_raw) = spec
        .split_once(':')
        .ok_or_else(|| format!("--channel must be `<kind>:<index>` (e.g. loops:0 or probes:2), got {spec:?}"))?;
    if !matches!(kind, "loops" | "probes" | "pf_coils") {
        return Err(format!(
            "--channel kind must be loops, probes, or pf_coils, got {kind:?}"
        ));
    }
    let idx: usize = idx_raw
        .parse()
        .map_err(|_| format!("--channel index must be a non-negative integer, got {idx_raw:?}"))?;
    let pre_path = record_dir.join("preprocess.fyo.jsonld");
    if !pre_path.is_file() {
        return Err(format!(
            "{}: missing preprocess.fyo.jsonld (run `fy run eq reconstruct` through preprocess stage first)",
            record_dir.display()
        ));
    }
    let pre = read_json_value(&pre_path)?;
    let audits = pre
        .get("audit")
        .and_then(Value::as_array)
        .ok_or_else(|| "preprocess.fyo.jsonld missing `audit` array".to_string())?;
    let hit = audits
        .iter()
        .find(|item| {
            item.get("kind").and_then(Value::as_str) == Some(kind)
                && item.get("index").and_then(Value::as_u64) == Some(idx as u64)
        })
        .cloned()
        .ok_or_else(|| format!("no channel audit for {kind}:{idx}"))?;
    Ok(hit)
}

fn compare_runs(
    left_dir: &Path,
    left: &StagesManifest,
    right_dir: &Path,
) -> Result<Value, String> {
    let right = load_verified_manifest(right_dir)?;
    let mut warnings: Vec<String> = Vec::new();
    if left.workflow != right.workflow {
        warnings.push(format!(
            "workflow mismatch: {} vs {}",
            left.workflow, right.workflow
        ));
    }
    let left_plan = read_json_value(&left_dir.join("plan.jsonld")).unwrap_or(Value::Null);
    let right_plan = read_json_value(&right_dir.join("plan.jsonld")).unwrap_or(Value::Null);

    let mut diff = Vec::new();
    recursive_diff(&left_plan, &right_plan, "", &mut diff);

    let summary_of = |dir: &Path, m: &StagesManifest| -> Value {
        let rep_file = if m.workflow == "eq-solovev" {
            "report.json"
        } else {
            "gate.json"
        };
        let report = if dir.join(rep_file).is_file() {
            read_json_value(&dir.join(rep_file)).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        json!({
            "record_id": m.record_id,
            "workflow": m.workflow,
            "run_state": m.run_state,
            "trust_badge": m.trust_badge,
            "report": report,
        })
    };

    Ok(json!({
        "schema": "fylite.eq-compare/1",
        "read_only": true,
        "aligned": warnings.is_empty(),
        "warnings": warnings,
        "left": summary_of(left_dir, left),
        "right": summary_of(right_dir, &right),
        "input_diff": diff,
    }))
}

pub fn run(req: &InspectRequest) -> Result<Value, String> {
    let manifest = load_verified_manifest(&req.record_dir)?;

    let stage_payload = if let Some(stage_id) = req.stage.as_deref() {
        let entry = manifest
            .stages
            .iter()
            .find(|s| s.id == stage_id)
            .ok_or_else(|| format!("unknown stage `{stage_id}` in {}", req.record_dir.display()))?;
        let data = match entry.artifact.as_deref() {
            Some(rel) if req.record_dir.join(rel).is_file() => {
                read_json_value(&req.record_dir.join(rel))?
            }
            _ => Value::Null,
        };
        Some(json!({
            "stage": entry,
            "data": data,
        }))
    } else {
        None
    };

    let channel_payload = match req.channel.as_deref() {
        Some(ch) => Some(inspect_channel(&req.record_dir, ch)?),
        None => None,
    };

    let compare_payload = match req.compare_dir.as_deref() {
        Some(other) => Some(compare_runs(&req.record_dir, &manifest, other)?),
        None => None,
    };

    let entry_path = req.record_dir.join("entry.fyo.jsonld");
    let trust_badge = if let Some(b) = &manifest.trust_badge {
        Some(b.clone())
    } else if entry_path.is_file() {
        read_json_value(&entry_path)
            .ok()
            .and_then(|v| v.pointer("/record/fylite:trust_badge").cloned())
    } else {
        None
    };

    Ok(json!({
        "schema": "fylite.eq-inspect/1",
        "read_only": true,
        "verified": true,
        "manifest": manifest,
        "trust_badge": trust_badge,
        "stage": stage_payload,
        "channel": channel_payload,
        "compare": compare_payload,
    }))
}

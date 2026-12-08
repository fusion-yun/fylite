//! Unified FYO equilibrium reconstruction workflow (`fy run eq reconstruct`).
//!
//! Replaces bespoke legacy namelist/JSON workflows with a canonical FYO / JSON-LD /
//! COCOS 17 staged pipeline: `validate -> preprocess -> assemble -> solve -> gate`.

use super::{
    build_eq_trust_badge, build_stage, fact_map, json_to_node, load_device, node_to_json,
    now_iso, read_json_value, record_id_for_dir, save_stages_manifest, summarize_eq_facts,
    try_reuse_stage, write_fyo_record_bundle, write_json_atomic, write_text_atomic, StageEntry,
    StagesManifest,
};
use crate::case;
use crate::document::Node;
use crate::kernel::Kernel;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};

pub struct ReconstructRequest {
    pub config_path: PathBuf,
    pub device_override: Option<String>,
    pub record_dir: PathBuf,
    pub stop_after: Option<String>,
    pub resume_from: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelAudit {
    pub kind: String,
    pub index: usize,
    pub name: String,
    pub unit: String,
    pub observed: f64,
    pub reduced_efit: f64,
    pub weight: f64,
    pub used: bool,
    pub slope: f64,
    pub intercept: f64,
    pub samples: usize,
    #[serde(default)]
    pub t: Vec<f64>,
    #[serde(default)]
    pub raw: Vec<f64>,
    #[serde(default)]
    pub processed: Vec<f64>,
}

fn require_finite_vec(arr: Option<&Value>, label: &str) -> Result<Vec<f64>, String> {
    let list = arr
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{label}: expected numeric array"))?;
    let mut out = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let v = item
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("{label}[{i}]: expected finite number"))?;
        out.push(v);
    }
    Ok(out)
}

fn optional_finite_vec(arr: Option<&Value>, label: &str) -> Result<Option<Vec<f64>>, String> {
    match arr {
        None | Some(Value::Null) => Ok(None),
        Some(v) => require_finite_vec(Some(v), label).map(Some),
    }
}

fn resolve_input_bundle(cfg_path: &Path, device_override: Option<&str>) -> Result<Value, String> {
    let ext = cfg_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "toml"
        || (matches!(ext.as_str(), "yaml" | "yml") && crate::l1_config::looks_like_l1_yaml(cfg_path))
    {
        let l1 = crate::l1_config::parse_file(cfg_path)?;
        if l1.mode != crate::l1_config::Mode::Reconstruct {
            return Err(format!(
                "{}: `fy run eq reconstruct` expects mode = \"reconstruct\" (got {:?})",
                cfg_path.display(),
                l1.mode.as_str()
            ));
        }
        let obs_rel = l1.reconstruct.observations.as_deref().ok_or_else(|| {
            format!(
                "{}: L1 reconstruct config requires `[reconstruct].observations` pointing to a canonical FYO observation bundle",
                cfg_path.display()
            )
        })?;
        let obs_path = {
            let p = Path::new(obs_rel);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                cfg_path.parent().unwrap_or_else(|| Path::new(".")).join(p)
            }
        };
        let mut bundle = read_json_value(&obs_path)?;
        let obj = bundle
            .as_object_mut()
            .ok_or_else(|| format!("{}: observation bundle root must be a JSON object", obs_path.display()))?;
        let dev = device_override.unwrap_or(&l1.device);
        obj.entry("device".to_string()).or_insert_with(|| json!(dev));
        if device_override.is_some() {
            obj.insert("device".to_string(), json!(dev));
        }
        let settings = obj
            .entry("settings".to_string())
            .or_insert_with(|| json!({}));
        if let Some(sm) = settings.as_object_mut() {
            if let Some(p) = l1.reconstruct.probes {
                sm.entry("probes".to_string()).or_insert_with(|| json!(p));
            }
            if let Some(curv) = l1.reconstruct.curvature_prior {
                sm.entry("curv_p".to_string()).or_insert_with(|| json!(curv));
            }
            if let Some(t) = l1.reconstruct.time_s {
                sm.entry("time_s".to_string()).or_insert_with(|| json!(t));
            }
        }
        return Ok(bundle);
    }

    let raw_node = crate::data_ops::read_raw_path(cfg_path)
        .ok_or_else(|| format!("{}: failed to parse JSON/JSON-LD/YAML bundle", cfg_path.display()))?;
    let mut bundle = node_to_json(&raw_node)?;
    if let Some(dev) = device_override {
        if let Some(obj) = bundle.as_object_mut() {
            obj.insert("device".into(), json!(dev));
        }
    }
    Ok(bundle)
}

fn derive_solve_box_from_device(dev: &Value, settings: &Value) -> Result<[f64; 6], String> {
    let lim = dev
        .pointer("/wall/description_2d/0/limiter/unit/0/outline")
        .ok_or_else(|| "device missing wall/description_2d/0/limiter/unit/0/outline".to_string())?;
    let lr = require_finite_vec(lim.get("r"), "limiter.r")?;
    let lz = require_finite_vec(lim.get("z"), "limiter.z")?;
    if lr.len() < 3 || lr.len() != lz.len() {
        return Err("device limiter outline must contain >= 3 (r, z) points".into());
    }
    let (mut rmin, mut rmax) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut zmin, mut zmax) = (f64::INFINITY, f64::NEG_INFINITY);
    for (&r, &z) in lr.iter().zip(&lz) {
        rmin = rmin.min(r);
        rmax = rmax.max(r);
        zmin = zmin.min(z);
        zmax = zmax.max(z);
    }
    let r_pad = 0.08 * (rmax - rmin).max(0.2);
    let z_pad = 0.08 * (zmax - zmin).max(0.2);

    let r_min = settings.get("r_min").and_then(Value::as_f64).unwrap_or((rmin - r_pad).max(0.05));
    let r_max = settings.get("r_max").and_then(Value::as_f64).unwrap_or(rmax + r_pad);
    let z_min = settings.get("z_min").and_then(Value::as_f64).unwrap_or(zmin - z_pad);
    let z_max = settings.get("z_max").and_then(Value::as_f64).unwrap_or(zmax + z_pad);
    let nw = settings.get("nw").and_then(Value::as_f64).unwrap_or(65.0);
    let nh = settings.get("nh").and_then(Value::as_f64).unwrap_or(nw);

    if ![r_min, r_max, z_min, z_max, nw, nh].iter().all(|v| v.is_finite())
        || !(r_min > 0.0 && r_max > r_min && z_max > z_min)
        || nw < 17.0
        || nh < 17.0
    {
        return Err(format!(
            "invalid solve box: R=[{r_min}, {r_max}], Z=[{z_min}, {z_max}], nw={nw}, nh={nh}"
        ));
    }
    Ok([r_min, r_max, z_min, z_max, nw, nh])
}

struct ReducedChannel {
    value: f64,
    weight: f64,
    audit: ChannelAudit,
}

fn reduce_channel(
    kind: &str,
    index: usize,
    name: String,
    unit: String,
    raw_vals: &[f64],
    times: Option<&[f64]>,
    target_time_s: Option<f64>,
    half_window_s: f64,
    drift: bool,
    baseline_window: Option<(f64, f64)>,
    scale: f64,
    weight: f64,
) -> Result<ReducedChannel, String> {
    if raw_vals.is_empty() {
        return Err(format!("{kind}[{index}] ({name}): empty data series"));
    }
    if !weight.is_finite() || weight < 0.0 {
        return Err(format!("{kind}[{index}] ({name}): invalid negative/non-finite weight {weight}"));
    }

    let (t_vec, selected_vals): (Vec<f64>, Vec<f64>) = match (times, target_time_s) {
        (Some(ts), Some(t0)) if ts.len() == raw_vals.len() && ts.len() > 1 => {
            let mut tv = Vec::new();
            let mut yv = Vec::new();
            for (&t, &y) in ts.iter().zip(raw_vals) {
                if (t - t0).abs() <= half_window_s {
                    tv.push(t);
                    yv.push(y);
                }
            }
            if tv.is_empty() {
                return Err(format!(
                    "{kind}[{index}] ({name}): no samples within target_time_s={t0} +/- {half_window_s} s"
                ));
            }
            (tv, yv)
        }
        (Some(ts), _) if ts.len() == raw_vals.len() => (ts.to_vec(), raw_vals.to_vec()),
        (None, _) => (
            (0..raw_vals.len()).map(|i| i as f64).collect(),
            raw_vals.to_vec(),
        ),
        (Some(ts), _) => {
            return Err(format!(
                "{kind}[{index}] ({name}): time length {} != data length {}",
                ts.len(),
                raw_vals.len()
            ));
        }
    };

    let (mut slope, mut intercept) = (0.0_f64, 0.0_f64);
    if drift {
        let (ts, (b_lo, b_hi)) = (
            times.ok_or_else(|| format!("{kind}[{index}] ({name}): drift=true requires time axis"))?,
            baseline_window.ok_or_else(|| {
                format!("{kind}[{index}] ({name}): drift=true requires settings.baseline_window_s = [t_lo, t_hi]")
            })?,
        );
        let base: Vec<(f64, f64)> = ts
            .iter()
            .zip(raw_vals)
            .filter(|&(&t, _)| t >= b_lo && t <= b_hi)
            .map(|(&t, &y)| (t, y))
            .collect();
        if base.len() < 3 {
            return Err(format!(
                "{kind}[{index}] ({name}): baseline window [{b_lo}, {b_hi}] has {} samples (< 3)",
                base.len()
            ));
        }
        let bt = base.iter().map(|p| p.0).sum::<f64>() / (base.len() as f64);
        let by = base.iter().map(|p| p.1).sum::<f64>() / (base.len() as f64);
        let denom: f64 = base.iter().map(|p| (p.0 - bt).powi(2)).sum();
        if denom > 0.0 {
            slope = base.iter().map(|p| (p.0 - bt) * (p.1 - by)).sum::<f64>() / denom;
        }
        intercept = by - slope * bt;
    }

    let raw_scaled: Vec<f64> = selected_vals.iter().map(|&y| y * scale).collect();
    let proc_scaled: Vec<f64> = t_vec
        .iter()
        .zip(&selected_vals)
        .map(|(&t, &y)| (y - slope * t - intercept) * scale)
        .collect();
    let reduced = proc_scaled.iter().sum::<f64>() / (proc_scaled.len() as f64);
    let observed = raw_scaled.iter().sum::<f64>() / (raw_scaled.len() as f64);

    Ok(ReducedChannel {
        value: reduced,
        weight,
        audit: ChannelAudit {
            kind: kind.into(),
            index,
            name,
            unit,
            observed,
            reduced_efit: reduced,
            weight,
            used: weight > 0.0,
            slope,
            intercept,
            samples: proc_scaled.len(),
            t: t_vec,
            raw: raw_scaled,
            processed: proc_scaled,
        },
    })
}

pub fn run(req: &ReconstructRequest) -> Result<StagesManifest, String> {
    if let Some(stop) = req.stop_after.as_deref() {
        if !matches!(stop, "validate" | "preprocess" | "assemble" | "solve" | "gate") {
            return Err(format!(
                "fy run eq reconstruct: --stop-after must be validate, preprocess, assemble, solve, or gate (got {stop:?})"
            ));
        }
    }

    fs::create_dir_all(&req.record_dir)
        .map_err(|e| format!("{}: {e}", req.record_dir.display()))?;
    let record_id = record_id_for_dir(&req.record_dir);

    let mut stages: Vec<StageEntry> = Vec::new();
    let pending_pre = build_stage("preprocess", "FYO Signal Conditioning & Unit Conversion", "pending", None, None, None, None, Value::Null);
    let pending_asm = build_stage("assemble", "Compile code/dida_reconstruct SPO Plan", "pending", None, None, None, None, Value::Null);
    let pending_sol = build_stage("solve", "Solve Free-Boundary GS Equilibrium", "pending", None, None, None, None, Value::Null);
    let pending_gate = build_stage("gate", "Numerical & Physics Gate Audit", "pending", None, None, None, None, Value::Null);

    // ── Stage 1: validate ────────────────────────────────────────────────────
    let t_val_start = now_iso();
    let reused_val = match req.resume_from.as_deref() {
        Some(prev) => try_reuse_stage(prev, &req.record_dir, "validate", &[])?,
        None => None,
    };

    let (bundle, dev_source, dev_json, box_dims, validate_stage) = if let Some(entry) = reused_val {
        let vval = read_json_value(&req.record_dir.join("validation.json"))?;
        let bundle = vval["bundle"].clone();
        let dev_source = vval["device_source"].as_str().unwrap_or("reused").to_string();
        let dev_json = vval["device_doc"].clone();
        let b = require_finite_vec(vval.get("solve_box"), "validation.solve_box")?;
        if b.len() != 6 {
            return Err("reused validation.json has invalid solve_box".into());
        }
        (bundle, dev_source, dev_json, [b[0], b[1], b[2], b[3], b[4], b[5]], entry)
    } else {
        let bundle = resolve_input_bundle(&req.config_path, req.device_override.as_deref())?;
        if let Some(cocos) = bundle.get("cocos") {
            let ok = cocos.as_i64() == Some(17) || cocos.as_f64() == Some(17.0);
            if !ok {
                return Err(format!("FYO reconstruction requires cocos = 17, got {cocos}"));
            }
        }
        let dev_spec = bundle
            .get("device")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "FYO reconstruction bundle requires non-empty `device`".to_string())?;
        let (dev_source, dev_node) = load_device(dev_spec)?;

        // Run in-process kernel `code/device_check` (fail-closed)
        let mut check_req = Node::map();
        let mut check_inputs = Node::map();
        check_inputs.set("device", dev_node.clone()).ok();
        check_req.set("settings", Node::map()).ok();
        check_req.set("inputs", check_inputs).ok();
        let check_doc = fy_kernel::tree::Doc::from_val(&check_req);
        fy_kernel::case::run_doc("code/device_check", &check_doc)
            .map_err(|r| format!("device `{dev_spec}` failed code/device_check [{}]: {}", r.code, r.message))?;

        let dev_json = node_to_json(&dev_node)?;
        let n_dev_loops = dev_json
            .pointer("/magnetics/flux_loop")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let n_dev_probes = dev_json
            .pointer("/magnetics/b_field_pol_probe")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let n_dev_coils = dev_json
            .pointer("/pf_active/coil")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        if n_dev_loops == 0 || n_dev_coils == 0 {
            return Err(format!("device `{dev_spec}` lacks flux_loop or pf_active/coil"));
        }

        let settings = bundle.get("settings").cloned().unwrap_or_else(|| json!({}));
        let box_dims = derive_solve_box_from_device(&dev_json, &settings)?;

        let loops = bundle
            .pointer("/magnetics/flux_loop")
            .and_then(Value::as_array)
            .ok_or_else(|| "FYO bundle missing `magnetics.flux_loop` array".to_string())?;
        if loops.len() != n_dev_loops {
            return Err(format!(
                "magnetics.flux_loop has {} entries, device `{dev_spec}` declares {n_dev_loops}",
                loops.len()
            ));
        }
        if let Some(probes) = bundle.pointer("/magnetics/b_field_pol_probe").and_then(Value::as_array) {
            if probes.len() != n_dev_probes {
                return Err(format!(
                    "magnetics.b_field_pol_probe has {} entries, device `{dev_spec}` declares {n_dev_probes}",
                    probes.len()
                ));
            }
        }
        let coils = bundle
            .pointer("/pf_active/coil")
            .and_then(Value::as_array)
            .ok_or_else(|| "FYO bundle missing `pf_active.coil` array".to_string())?;
        if coils.len() != n_dev_coils {
            return Err(format!(
                "pf_active.coil has {} entries, device `{dev_spec}` declares {n_dev_coils}",
                coils.len()
            ));
        }
        let ip = bundle
            .get("ip_a")
            .or_else(|| bundle.pointer("/equilibrium/time_slice/0/global_quantities/ip"))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v != 0.0)
            .ok_or_else(|| "FYO bundle missing finite non-zero `ip_a`".to_string())?;
        let b_tor = bundle
            .get("b_tor_t")
            .and_then(Value::as_f64)
            .or_else(|| {
                let r0 = dev_json.pointer("/tf/r0").and_then(Value::as_f64)?;
                let rb = dev_json.pointer("/tf/b_field_phi_vacuum_r/data/0").and_then(Value::as_f64)?;
                Some(rb / r0)
            })
            .filter(|v| v.is_finite() && *v != 0.0)
            .ok_or_else(|| "FYO bundle missing finite non-zero `b_tor_t` (and device tf/b_field_phi_vacuum_r)".to_string())?;

        let val_doc = json!({
            "schema": "fylite.eq-reconstruct-validation/1",
            "device": dev_spec,
            "device_source": dev_source,
            "cocos": 17,
            "n_flux_loops": n_dev_loops,
            "n_pol_probes": n_dev_probes,
            "n_pf_coils": n_dev_coils,
            "ip_a": ip,
            "b_tor_t": b_tor,
            "solve_box": box_dims,
            "bundle": bundle,
            "device_doc": dev_json,
        });
        let (sha, _) = write_json_atomic(&req.record_dir.join("validation.json"), &val_doc)?;
        let st = build_stage(
            "validate",
            "Validate Device & FYO Observations",
            "completed",
            Some("validation.json"),
            Some(sha),
            Some(t_val_start.clone()),
            Some(now_iso()),
            json!({
                "device": dev_spec,
                "n_flux_loops": n_dev_loops,
                "n_pol_probes": n_dev_probes,
                "n_pf_coils": n_dev_coils,
                "grid": format!("{}x{}", box_dims[4] as usize, box_dims[5] as usize),
            }),
        );
        (bundle, dev_source, dev_json, box_dims, st)
    };
    stages.push(validate_stage);

    if req.stop_after.as_deref() == Some("validate") {
        stages.push(pending_pre);
        stages.push(pending_asm);
        stages.push(pending_sol);
        stages.push(pending_gate);
        return save_stages_manifest(&req.record_dir, "eq-reconstruct", &record_id, "paused", stages, None);
    }

    // ── Stage 2: preprocess ──────────────────────────────────────────────────
    let t_pre_start = now_iso();
    let reused_pre = match req.resume_from.as_deref() {
        Some(prev) => try_reuse_stage(prev, &req.record_dir, "preprocess", &[])?,
        None => None,
    };

    let (preprocess_val, pre_stage) = if let Some(entry) = reused_pre {
        (read_json_value(&req.record_dir.join("preprocess.fyo.jsonld"))?, entry)
    } else {
        let settings = bundle.get("settings").cloned().unwrap_or_else(|| json!({}));
        let target_time_s = settings.get("time_s").and_then(Value::as_f64);
        let half_window_s = settings.get("half_window_s").and_then(Value::as_f64).unwrap_or(0.005);
        if !(half_window_s.is_finite() && half_window_s > 0.0) {
            return Err("settings.half_window_s must be positive".into());
        }
        let drift = settings.get("drift").and_then(Value::as_bool).unwrap_or(false);
        let baseline_window = match settings.get("baseline_window_s").and_then(Value::as_array) {
            Some(arr) if arr.len() == 2 => {
                let lo = arr[0].as_f64().ok_or("baseline_window_s[0] must be finite")?;
                let hi = arr[1].as_f64().ok_or("baseline_window_s[1] must be finite")?;
                Some((lo, hi))
            }
            Some(_) => return Err("settings.baseline_window_s must be [t_lo, t_hi]".into()),
            None => None,
        };
        let pressure_scale = settings.get("pressure_scale").and_then(Value::as_f64).unwrap_or(1.0);
        if !(pressure_scale.is_finite() && pressure_scale > 0.0) {
            return Err("settings.pressure_scale must be positive".into());
        }

        let flux_unit = bundle
            .pointer("/magnetics/flux_unit")
            .and_then(Value::as_str)
            .unwrap_or("Wb/full_turn");
        let flux_to_efit = match flux_unit {
            "Wb/full_turn" | "Wb" => 1.0 / TAU,
            "Wb/rad" => 1.0,
            other => {
                return Err(format!(
                    "magnetics.flux_unit must be \"Wb/full_turn\" or \"Wb/rad\", got {other:?}"
                ));
            }
        };

        let dev_loops = dev_json["magnetics"]["flux_loop"].as_array().unwrap();
        let in_loops = bundle["magnetics"]["flux_loop"].as_array().unwrap();
        let mut loop_vals = Vec::with_capacity(in_loops.len());
        let mut loop_weights = Vec::with_capacity(in_loops.len());
        let mut audits: Vec<ChannelAudit> = Vec::new();
        for (i, item) in in_loops.iter().enumerate() {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| dev_loops[i].get("name").and_then(Value::as_str))
                .unwrap_or("FL")
                .to_string();
            let raw = require_finite_vec(item.pointer("/flux/data"), &format!("magnetics.flux_loop[{i}].flux.data"))?;
            let times = optional_finite_vec(item.pointer("/flux/time"), &format!("magnetics.flux_loop[{i}].flux.time"))?;
            let weight = item
                .get("weight")
                .and_then(Value::as_f64)
                .or_else(|| {
                    item.get("sigma")
                        .and_then(Value::as_f64)
                        .filter(|s| *s > 0.0)
                        .map(|s| 1.0 / (s * flux_to_efit))
                })
                .or_else(|| dev_loops[i].get("weight").and_then(Value::as_f64))
                .unwrap_or(1.0);
            let red = reduce_channel(
                "loops",
                i,
                name,
                "Wb/rad".into(),
                &raw,
                times.as_deref(),
                target_time_s,
                half_window_s,
                drift,
                baseline_window,
                flux_to_efit,
                weight,
            )?;
            loop_vals.push(red.value);
            loop_weights.push(red.weight);
            audits.push(red.audit);
        }

        let dev_probes = dev_json
            .pointer("/magnetics/b_field_pol_probe")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut probe_vals = Vec::new();
        let mut probe_weights = Vec::new();
        if let Some(in_probes) = bundle.pointer("/magnetics/b_field_pol_probe").and_then(Value::as_array) {
            for (i, item) in in_probes.iter().enumerate() {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .or_else(|| dev_probes[i].get("name").and_then(Value::as_str))
                    .unwrap_or("BP")
                    .to_string();
                let raw = require_finite_vec(item.pointer("/field/data"), &format!("magnetics.b_field_pol_probe[{i}].field.data"))?;
                let times = optional_finite_vec(item.pointer("/field/time"), &format!("magnetics.b_field_pol_probe[{i}].field.time"))?;
                let weight = item
                    .get("weight")
                    .and_then(Value::as_f64)
                    .or_else(|| {
                        item.get("sigma")
                            .and_then(Value::as_f64)
                            .filter(|s| *s > 0.0)
                            .map(|s| 1.0 / s)
                    })
                    .or_else(|| dev_probes[i].get("weight").and_then(Value::as_f64))
                    .unwrap_or(1.0);
                let red = reduce_channel(
                    "probes",
                    i,
                    name,
                    "T".into(),
                    &raw,
                    times.as_deref(),
                    target_time_s,
                    half_window_s,
                    drift,
                    baseline_window,
                    1.0,
                    weight,
                )?;
                probe_vals.push(red.value);
                probe_weights.push(red.weight);
                audits.push(red.audit);
            }
        }

        let dev_coils = dev_json["pf_active"]["coil"].as_array().unwrap();
        let in_coils = bundle["pf_active"]["coil"].as_array().unwrap();
        let mut channel_aturns = Vec::with_capacity(in_coils.len());
        for (i, coil) in in_coils.iter().enumerate() {
            let name = coil
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| dev_coils[i].get("name").and_then(Value::as_str))
                .unwrap_or("PF")
                .to_string();
            let raw = require_finite_vec(coil.pointer("/current/data"), &format!("pf_active.coil[{i}].current.data"))?;
            let times = optional_finite_vec(coil.pointer("/current/time"), &format!("pf_active.coil[{i}].current.time"))?;
            let turns = dev_coils[i]
                .pointer("/element/0/turns_with_sign")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let input_is_aturns = coil
                .get("current_unit")
                .and_then(Value::as_str)
                .is_some_and(|u| u == "A.turn" || u == "A_turn");
            let scale = if input_is_aturns { 1.0 } else { turns };
            let red = reduce_channel(
                "pf_coils",
                i,
                name,
                "A.turn".into(),
                &raw,
                times.as_deref(),
                target_time_s,
                half_window_s,
                false,
                None,
                scale,
                1.0,
            )?;
            channel_aturns.push(red.value);
            audits.push(red.audit);
        }

        let ip_a = bundle["ip_a"].as_f64().unwrap();
        let b_tor_t = bundle
            .get("b_tor_t")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| {
                let r0 = dev_json["tf"]["r0"].as_f64().unwrap();
                let rb = dev_json["tf"]["b_field_phi_vacuum_r"]["data"][0].as_f64().unwrap();
                rb / r0
            });

        let (pressure_x, pressure_pa, pressure_weight) = if let Some(cp) = bundle.get("core_profiles") {
            let p1d = cp.pointer("/profiles_1d/0").or_else(|| cp.get("profiles_1d"));
            if let Some(p1d) = p1d {
                let x = require_finite_vec(p1d.pointer("/grid/psi_norm").or_else(|| p1d.get("psi_norm")), "core_profiles.psi_norm")?;
                let p = require_finite_vec(p1d.get("pressure"), "core_profiles.pressure")?;
                if x.len() != p.len() || x.is_empty() {
                    return Err("core_profiles psi_norm and pressure must have matching non-empty lengths".into());
                }
                let scaled_p: Vec<f64> = p.iter().map(|v| v * pressure_scale).collect();
                let pmax = scaled_p.iter().fold(1.0_f64, |m, v| m.max(v.abs()));
                let w = match optional_finite_vec(p1d.get("pressure_weight"), "core_profiles.pressure_weight")? {
                    Some(wv) => wv,
                    None => scaled_p
                        .iter()
                        .map(|v| 1.0 / (0.05 * v.abs() + 0.01 * pmax))
                        .collect(),
                };
                (Some(x), Some(scaled_p), Some(w))
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let pre_doc = json!({
            "@context": { "fyo": "https://fusion-yun.github.io/fyo/latest/", "fylite": "https://fusion-yun.github.io/fylite/" },
            "@id": format!("{record_id}/preprocess"),
            "@type": "fyo:magnetics",
            "fylite:psi_convention": 17,
            "input_flux_unit": flux_unit,
            "kernel_flux_unit": "Wb/rad",
            "target_time_s": target_time_s,
            "half_window_s": half_window_s,
            "drift": drift,
            "pressure_scale": pressure_scale,
            "ip_a": ip_a,
            "b_tor_t": b_tor_t,
            "channel_aturns": channel_aturns,
            "flux_loop": loop_vals,
            "loop_weight": loop_weights,
            "probe_field": probe_vals,
            "probe_weight": probe_weights,
            "pressure_x": pressure_x,
            "pressure": pressure_pa,
            "pressure_weight": pressure_weight,
            "audit": audits,
        });
        let (sha, _) = write_json_atomic(&req.record_dir.join("preprocess.fyo.jsonld"), &pre_doc)?;
        let st = build_stage(
            "preprocess",
            "FYO Signal Conditioning & Unit Conversion",
            "completed",
            Some("preprocess.fyo.jsonld"),
            Some(sha),
            Some(t_pre_start),
            Some(now_iso()),
            json!({
                "input_flux_unit": flux_unit,
                "loops_used": loop_weights.iter().filter(|w| **w > 0.0).count(),
                "probes_used": probe_weights.iter().filter(|w| **w > 0.0).count(),
                "has_pressure": pressure_pa.is_some(),
                "drift_corrected": drift,
            }),
        );
        (pre_doc, st)
    };
    stages.push(pre_stage);

    if req.stop_after.as_deref() == Some("preprocess") {
        stages.push(pending_asm);
        stages.push(pending_sol);
        stages.push(pending_gate);
        return save_stages_manifest(&req.record_dir, "eq-reconstruct", &record_id, "paused", stages, None);
    }

    // ── Stage 3: assemble ────────────────────────────────────────────────────
    let t_asm_start = now_iso();
    let reused_asm = match req.resume_from.as_deref() {
        Some(prev) => try_reuse_stage(prev, &req.record_dir, "assemble", &["kernel_tree.json"])?,
        None => None,
    };

    let (plan_text, tree_val, asm_stage) = if let Some(entry) = reused_asm {
        let pt = fs::read_to_string(req.record_dir.join("plan.jsonld"))
            .map_err(|e| format!("read reused plan.jsonld: {e}"))?;
        let tv = read_json_value(&req.record_dir.join("kernel_tree.json"))?;
        (pt, tv, entry)
    } else {
        let settings_in = bundle.get("settings").cloned().unwrap_or_else(|| json!({}));
        let use_probes = settings_in.get("probes").and_then(Value::as_bool).unwrap_or(true)
            && !preprocess_val["probe_field"].as_array().map_or(true, Vec::is_empty);
        let max_iter = settings_in.get("max_iter").and_then(Value::as_u64).unwrap_or(800);
        let relax = settings_in.get("relax").and_then(Value::as_f64).unwrap_or(0.3);
        let tol = settings_in.get("tol").and_then(Value::as_f64).unwrap_or(1e-9);
        let npp = settings_in.get("npp").and_then(Value::as_u64).unwrap_or(1);
        let nff = settings_in.get("nff").and_then(Value::as_u64).unwrap_or(2);
        let curv_p = settings_in.get("curv_p").and_then(Value::as_f64).unwrap_or(0.0);
        let curv_f = settings_in.get("curv_f").and_then(Value::as_f64).unwrap_or(0.0);

        let mut ksettings = serde_json::Map::new();
        ksettings.insert("r_min".into(), json!(box_dims[0]));
        ksettings.insert("r_max".into(), json!(box_dims[1]));
        ksettings.insert("z_min".into(), json!(box_dims[2]));
        ksettings.insert("z_max".into(), json!(box_dims[3]));
        ksettings.insert("nw".into(), json!(box_dims[4]));
        ksettings.insert("nh".into(), json!(box_dims[5]));
        ksettings.insert("probes".into(), json!(if use_probes { 1.0 } else { 0.0 }));
        ksettings.insert("max_iter".into(), json!(max_iter as f64));
        ksettings.insert("relax".into(), json!(relax));
        ksettings.insert("tol".into(), json!(tol));
        ksettings.insert("npp".into(), json!(npp as f64));
        ksettings.insert("nff".into(), json!(nff as f64));
        if curv_p > 0.0 {
            ksettings.insert("curv_p".into(), json!(curv_p));
        }
        if curv_f > 0.0 {
            ksettings.insert("curv_f".into(), json!(curv_f));
        }
        if let Some(qt) = settings_in.get("q0_target").and_then(Value::as_f64) {
            let qw = settings_in.get("q0_weight").and_then(Value::as_f64).unwrap_or(10.0);
            ksettings.insert("q0_target".into(), json!(qt));
            ksettings.insert("q0_weight".into(), json!(qw));
        }

        let mut discharge = serde_json::Map::new();
        discharge.insert("@type".into(), json!("fyo:discharge"));
        discharge.insert("fylite:channel_aturns".into(), preprocess_val["channel_aturns"].clone());
        discharge.insert("fylite:ip".into(), json!([preprocess_val["ip_a"]]));
        discharge.insert("fylite:b_tor".into(), json!([preprocess_val["b_tor_t"]]));
        discharge.insert("fylite:flux_loop".into(), preprocess_val["flux_loop"].clone());
        discharge.insert("fylite:loop_weight".into(), preprocess_val["loop_weight"].clone());
        if use_probes {
            discharge.insert("fylite:probe_field".into(), preprocess_val["probe_field"].clone());
            discharge.insert("fylite:probe_weight".into(), preprocess_val["probe_weight"].clone());
        }
        if !preprocess_val["pressure"].is_null() {
            discharge.insert("fylite:pressure".into(), preprocess_val["pressure"].clone());
            discharge.insert("fylite:pressure_x".into(), preprocess_val["pressure_x"].clone());
            discharge.insert("fylite:pressure_weight".into(), preprocess_val["pressure_weight"].clone());
        }

        let tree_val = json!({
            "settings": ksettings,
            "inputs": {
                "device": dev_json,
                "discharge": discharge,
            }
        });

        let params: Vec<Value> = ksettings
            .iter()
            .map(|(k, v)| {
                json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": format!("code/dida_reconstruct#{k}"),
                    "literal_value": v,
                })
            })
            .collect();

        let plan_doc = json!({
            "@context": {
                "fyo": "https://fusion-yun.github.io/fyo/latest/",
                "spo": "https://fusion-yun.github.io/spo/",
                "fylite": "https://fusion-yun.github.io/fylite/"
            },
            "@id": format!("plan/eq-reconstruct-{record_id}"),
            "@type": "spo:ComputationPlan",
            "title": { "en": format!("FYO equilibrium reconstruction ({dev_source})") },
            "prescribes_code": {
                "id": "code/dida_reconstruct",
                "type": "spo:Code",
                "name": "fylite"
            },
            "parameters": params,
            "inputs": [
                {
                    "binds_port": { "port_name": "device", "port_direction": "input" },
                    "bound_to": dev_json
                },
                {
                    "binds_port": { "port_name": "discharge", "port_direction": "input" },
                    "bound_to": tree_val["inputs"]["discharge"]
                }
            ]
        });

        let ptext = serde_json::to_string_pretty(&plan_doc).map_err(|e| e.to_string())? + "\n";
        let (plan_sha, _) = write_text_atomic(&req.record_dir.join("plan.jsonld"), &ptext)?;
        write_json_atomic(&req.record_dir.join("kernel_tree.json"), &tree_val)?;
        let st = build_stage(
            "assemble",
            "Compile code/dida_reconstruct SPO Plan",
            "completed",
            Some("plan.jsonld"),
            Some(plan_sha),
            Some(t_asm_start),
            Some(now_iso()),
            json!({
                "code": "code/dida_reconstruct",
                "probes_enabled": use_probes,
                "max_iter": max_iter,
                "npp": npp,
                "nff": nff,
            }),
        );
        (ptext, tree_val, st)
    };
    stages.push(asm_stage);

    if req.stop_after.as_deref() == Some("assemble") {
        stages.push(pending_sol);
        stages.push(pending_gate);
        return save_stages_manifest(&req.record_dir, "eq-reconstruct", &record_id, "paused", stages, None);
    }

    // ── Stage 4: solve ───────────────────────────────────────────────────────
    let t_sol_start = now_iso();
    let kernel = Kernel::load(None).map_err(|e| format!("kernel load: {e}"))?;
    let tree_node = json_to_node(&tree_val)?;
    #[cfg(feature = "diag")]
    let rec_node = {
        fy_kernel::document::case::register_external_operator("dida_reconstruct");
        fy_dida::reconstruct::diagnostic_reconstruct::reconstruct_magnetic_tree(&tree_node)
            .map_err(|e| format!("code/dida_reconstruct refused: {e}"))?
    };
    #[cfg(not(feature = "diag"))]
    let rec_node: sp_doc::Node = {
        let _ = &tree_node;
        return Err("eq reconstruct requires feature `diag` (`fy-dida`)".into());
    };
    let (outcome, raw) = case::outcome_from_record(&rec_node)
        .map_err(|e| format!("decode reconstruction outcome: {e}"))?;
    let t_sol_end = now_iso();

    let facts = fact_map(&outcome);
    let converged = facts.get("converged").copied().unwrap_or(0.0) == 1.0;
    let residual = facts.get("residual").copied().unwrap_or(f64::NAN);
    let iterations = facts.get("iterations").copied().unwrap_or(0.0).max(0.0) as usize;
    let eq_summary = summarize_eq_facts(&facts);
    let solve_val = json!({
        "code": outcome.code,
        "entry": outcome.entry,
        "facts": facts,
        "notes": outcome.notes,
        "summary": eq_summary,
    });
    let (sol_sha, _) = write_json_atomic(&req.record_dir.join("solve_outcome.json"), &solve_val)?;
    stages.push(build_stage(
        "solve",
        "Solve Free-Boundary GS Equilibrium",
        if converged { "completed" } else { "failed" },
        Some("solve_outcome.json"),
        Some(sol_sha),
        Some(t_sol_start.clone()),
        Some(t_sol_end.clone()),
        eq_summary.clone(),
    ));

    if req.stop_after.as_deref() == Some("solve") {
        let provisional_badge = build_eq_trust_badge(
            "eq-reconstruct",
            converged,
            None,
            true,
            residual,
            iterations,
            if converged { None } else { Some("reconstruction did not converge".into()) },
        );
        let _ = write_fyo_record_bundle(
            &req.record_dir,
            &record_id,
            "plan.jsonld",
            &plan_text,
            &kernel,
            &outcome,
            &raw,
            &provisional_badge,
            &t_val_start,
            &t_sol_end,
        )?;
        stages.push(pending_gate);
        return save_stages_manifest(&req.record_dir, "eq-reconstruct", &record_id, "paused", stages, Some(provisional_badge));
    }

    // ── Stage 5: gate ────────────────────────────────────────────────────────
    let t_gate_start = now_iso();
    let mut failed_checks: Vec<String> = Vec::new();
    if !converged {
        failed_checks.push("solver_not_converged".into());
    }
    let q0 = facts.get("q0").copied().unwrap_or(f64::NAN);
    let q95 = facts.get("q95").copied().unwrap_or(f64::NAN);
    let chi2_mag = facts.get("chi2_mag").copied().unwrap_or(f64::NAN);
    let ip_fit = facts.get("ip").copied().unwrap_or(f64::NAN);
    if !q0.is_finite() || q0 <= 0.0 {
        failed_checks.push("invalid_q0".into());
    }
    if !q95.is_finite() || q95 <= 0.0 {
        failed_checks.push("invalid_q95".into());
    }
    if !chi2_mag.is_finite() {
        failed_checks.push("nonfinite_chi2_mag".into());
    }
    if !ip_fit.is_finite() || ip_fit.abs() < 1.0 {
        failed_checks.push("degenerate_plasma_current".into());
    }

    let gate_passed = failed_checks.is_empty();
    let gate_state = if !converged {
        "solver_not_converged"
    } else if gate_passed {
        "passed"
    } else {
        "physics_gate_failed"
    };

    let badge = build_eq_trust_badge(
        "eq-reconstruct",
        converged,
        Some(gate_passed),
        true,
        residual,
        iterations,
        if gate_passed { None } else { Some(format!("gate={gate_state}: {}", failed_checks.join(", "))) },
    );

    let (produced, _) = write_fyo_record_bundle(
        &req.record_dir,
        &record_id,
        "plan.jsonld",
        &plan_text,
        &kernel,
        &outcome,
        &raw,
        &badge,
        &t_val_start,
        &now_iso(),
    )?;

    let gate_val = json!({
        "schema": "fylite.eq-reconstruct-gate/1",
        "numerical": if converged { "converged" } else { "not_converged" },
        "gate": {
            "state": gate_state,
            "passed": gate_passed,
            "failed": failed_checks,
        },
        "summary": eq_summary,
        "produced": produced.iter().map(|p| json!({
            "port": p.port,
            "uri": p.storage_uri,
            "sha256": p.sha256,
            "bytes": p.bytes,
        })).collect::<Vec<_>>(),
        "trust_badge": badge,
    });
    let (gate_sha, _) = write_json_atomic(&req.record_dir.join("gate.json"), &gate_val)?;
    stages.push(build_stage(
        "gate",
        "Numerical & Physics Gate Audit",
        if gate_passed { "completed" } else { "failed" },
        Some("gate.json"),
        Some(gate_sha),
        Some(t_gate_start),
        Some(now_iso()),
        gate_val["gate"].clone(),
    ));

    let run_state = if gate_passed { "succeeded" } else { "failed" };
    save_stages_manifest(&req.record_dir, "eq-reconstruct", &record_id, run_state, stages, Some(badge))
}

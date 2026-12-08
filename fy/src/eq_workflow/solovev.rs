//! Analytic Solov'ev fixed-boundary equilibrium workflow (`fy run eq solovev`).

use super::{
    build_eq_trust_badge, build_stage, fact_map, json_to_node, now_iso, read_json_value,
    record_id_for_dir, save_stages_manifest, summarize_eq_facts, try_reuse_stage,
    write_json_atomic, write_text_atomic, write_fyo_record_bundle, StageEntry, StagesManifest,
};
use crate::case;
use crate::kernel::Kernel;
use serde_json::{json, Value};
use std::f64::consts::PI;
use std::fs;
use std::path::PathBuf;

pub struct SolovevRequest {
    pub nr: usize,
    pub method: String,
    pub record_dir: PathBuf,
    pub stop_after: Option<String>,
    pub resume_from: Option<PathBuf>,
}

struct SolovevAnalytic {
    r0: f64,
    b0: f64,
    e1: f64,
    e2: f64,
    e3: f64,
    pc: f64,
    pp: f64,
    ff: f64,
    q0: f64,
    p_axis_pa: f64,
    r_outline: Vec<f64>,
    z_outline: Vec<f64>,
}

fn compute_solovev_analytic() -> SolovevAnalytic {
    let (r0, e1, e3, b0) = (1.8_f64, 1.0_f64, 1.0_f64, 2.0_f64);
    let e2 = (4.0 * e1 * r0 * r0 / (1.7 * 1.7) - e3) / (r0 * r0);
    let pc = e1 * (2.25 * 2.25 - r0 * r0).powi(2);
    let psi = |r: f64, z: f64| pc - e1 * (r * r - r0 * r0).powi(2) - e2 * r * r * z * z - e3 * z * z;

    let n_pts = 720usize;
    let mut r_outline = Vec::with_capacity(n_pts);
    let mut z_outline = Vec::with_capacity(n_pts);
    for i in 0..n_pts {
        let th = 2.0 * PI * (i as f64) / (n_pts as f64);
        let (c, s) = (th.cos(), th.sin());
        let (mut lo, mut hi) = (0.0_f64, 1.5_f64);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if psi(r0 + mid * c, mid * s) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let rad = 0.5 * (lo + hi);
        r_outline.push(r0 + rad * c);
        z_outline.push(rad * s);
    }

    let mu0 = 4.0e-7 * PI;
    let pp = (8.0 * e1 + 2.0 * e2) / (4.0 * PI * PI * mu0);
    let ff = 2.0 * e3 / (4.0 * PI * PI);
    let q0 = ((r0 * b0).powi(2) + 2.0 * ff * pc).sqrt() * PI
        / (r0 * (4.0 * e1 * r0 * r0 * (e2 * r0 * r0 + e3)).sqrt());
    let p_axis_pa = pp * pc;
    SolovevAnalytic {
        r0,
        b0,
        e1,
        e2,
        e3,
        pc,
        pp,
        ff,
        q0,
        p_axis_pa,
        r_outline,
        z_outline,
    }
}

fn build_kernel_tree(nr: usize, method: &str, analytic: &SolovevAnalytic) -> Value {
    json!({
        "settings": {
            "nr": nr as f64,
            "nz": nr as f64,
            "method": method,
        },
        "inputs": {
            "equilibrium": {
                "@type": "fyo:equilibrium",
                "fylite:psi_convention": 17,
                "vacuum_toroidal_field": {
                    "r0": [analytic.r0],
                    "b0": [analytic.b0],
                },
                "time_slice": {
                    "boundary": {
                        "outline": {
                            "r": analytic.r_outline,
                            "z": analytic.z_outline,
                        }
                    },
                    "profiles_1d": {
                        "psi_norm": [0.0, 1.0],
                        "dpressure_dpsi": [analytic.pp, analytic.pp],
                        "f_df_dpsi": [analytic.ff, analytic.ff],
                    }
                }
            }
        }
    })
}

fn build_spo_plan(nr: usize, method: &str, tree: &Value) -> Value {
    json!({
        "@context": {
            "fyo": "https://fusion-yun.github.io/fyo/latest/",
            "spo": "https://fusion-yun.github.io/spo/",
            "fylite": "https://fusion-yun.github.io/fylite/"
        },
        "@id": format!("plan/eq-solovev-{nr}"),
        "@type": "spo:ComputationPlan",
        "title": { "en": format!("Solov'ev fixed-boundary equilibrium ({nr}x{nr}, {method})") },
        "prescribes_code": {
            "id": "code/fixed_boundary",
            "type": "spo:Code",
            "name": "fylite"
        },
        "parameters": [
            { "type": "spo:ParameterSetting", "sets_parameter": "code/fixed_boundary#nr", "literal_value": nr },
            { "type": "spo:ParameterSetting", "sets_parameter": "code/fixed_boundary#nz", "literal_value": nr },
            { "type": "spo:ParameterSetting", "sets_parameter": "code/fixed_boundary#method", "literal_value": method }
        ],
        "inputs": [
            {
                "binds_port": { "port_name": "equilibrium", "port_direction": "input" },
                "bound_to": tree["inputs"]["equilibrium"]
            }
        ]
    })
}

pub fn run(req: &SolovevRequest) -> Result<StagesManifest, String> {
    if !matches!(req.nr, 33 | 65 | 129) {
        return Err(format!(
            "fy run eq solovev: nr must be one of 33, 65, 129 (got {})",
            req.nr
        ));
    }
    if !matches!(req.method.as_str(), "uniform_fdm" | "spectral" | "mapped") {
        return Err(format!(
            "fy run eq solovev: method must be uniform_fdm, spectral, or mapped (got {:?})",
            req.method
        ));
    }
    if let Some(stop) = req.stop_after.as_deref() {
        if !matches!(stop, "plan" | "solve" | "report") {
            return Err(format!(
                "fy run eq solovev: --stop-after must be plan, solve, or report (got {stop:?})"
            ));
        }
    }

    fs::create_dir_all(&req.record_dir)
        .map_err(|e| format!("{}: {e}", req.record_dir.display()))?;
    let record_id = record_id_for_dir(&req.record_dir);

    let mut stages: Vec<StageEntry> = Vec::new();
    let pending_solve = build_stage("solve", "Solve Fixed-Boundary GS", "pending", None, None, None, None, Value::Null);
    let pending_report = build_stage("report", "Analytic Verification & Trust Badge", "pending", None, None, None, None, Value::Null);

    // ── Stage 1: plan ────────────────────────────────────────────────────────
    let t_plan_start = now_iso();
    let reused_plan = match req.resume_from.as_deref() {
        Some(prev) => try_reuse_stage(prev, &req.record_dir, "plan", &["analytic.json", "kernel_tree.json"])?,
        None => None,
    };

    let (plan_text, analytic_val, tree_val, plan_stage) = if let Some(entry) = reused_plan {
        let ptext = fs::read_to_string(req.record_dir.join("plan.jsonld"))
            .map_err(|e| format!("read reused plan.jsonld: {e}"))?;
        let aval = read_json_value(&req.record_dir.join("analytic.json"))?;
        let nr_prev = aval.get("nr").and_then(Value::as_u64).unwrap_or(0) as usize;
        let method_prev = aval.get("method").and_then(Value::as_str).unwrap_or("");
        if nr_prev != req.nr || method_prev != req.method {
            return Err(format!(
                "--resume-from mismatch: saved plan has nr={nr_prev}, method={method_prev:?}, requested nr={}, method={:?}",
                req.nr, req.method
            ));
        }
        let tval = read_json_value(&req.record_dir.join("kernel_tree.json"))?;
        (ptext, aval, tval, entry)
    } else {
        let analytic = compute_solovev_analytic();
        let tree = build_kernel_tree(req.nr, &req.method, &analytic);
        let plan = build_spo_plan(req.nr, &req.method, &tree);
        let aval = json!({
            "schema": "fylite.solovev-analytic/1",
            "nr": req.nr,
            "nz": req.nr,
            "method": req.method,
            "cocos": 17,
            "flux_unit": "Wb/full_turn",
            "r0_m": analytic.r0,
            "b0_T": analytic.b0,
            "e1": analytic.e1,
            "e2": analytic.e2,
            "e3": analytic.e3,
            "psi_axis_Wb": analytic.pc,
            "q0": analytic.q0,
            "p_axis_Pa": analytic.p_axis_pa,
            "formula": "psi = pc - e1*(R^2 - R0^2)^2 - e2*R^2*Z^2 - e3*Z^2"
        });
        let ptext = serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())? + "\n";
        let (plan_sha, _) = write_text_atomic(&req.record_dir.join("plan.jsonld"), &ptext)?;
        write_json_atomic(&req.record_dir.join("analytic.json"), &aval)?;
        write_json_atomic(&req.record_dir.join("kernel_tree.json"), &tree)?;
        let st = build_stage(
            "plan",
            "Generate Analytic Solov'ev FYO Plan",
            "completed",
            Some("plan.jsonld"),
            Some(plan_sha),
            Some(t_plan_start.clone()),
            Some(now_iso()),
            json!({
                "nr": req.nr,
                "method": req.method,
                "n_boundary_pts": analytic.r_outline.len(),
                "analytic_q0": analytic.q0,
                "analytic_psi_axis_Wb": analytic.pc,
            }),
        );
        (ptext, aval, tree, st)
    };
    stages.push(plan_stage);

    if req.stop_after.as_deref() == Some("plan") {
        stages.push(pending_solve);
        stages.push(pending_report);
        return save_stages_manifest(&req.record_dir, "eq-solovev", &record_id, "paused", stages, None);
    }

    // ── Stage 2: solve ───────────────────────────────────────────────────────
    let t_solve_start = now_iso();
    let kernel = Kernel::load(None).map_err(|e| format!("kernel load: {e}"))?;
    let tree_node = json_to_node(&tree_val)?;
    let rec_node = kernel
        .run_tree("code/fixed_boundary", &tree_node)
        .map_err(|e| format!("code/fixed_boundary refused [{}]: {}", e.code, e.message))?;
    let (outcome, raw) = case::outcome_from_record(&rec_node)
        .map_err(|e| format!("decode fixed_boundary outcome: {e}"))?;
    let t_solve_end = now_iso();

    let facts = fact_map(&outcome);
    let converged = facts.get("converged").copied().unwrap_or(0.0) == 1.0;
    let residual = facts.get("residual").copied().unwrap_or(f64::NAN);
    let iterations = facts.get("iterations").copied().unwrap_or(0.0).max(0.0) as usize;
    let eq_summary = summarize_eq_facts(&facts);
    let solve_val = json!({
        "code": outcome.code,
        "entry": outcome.entry,
        "dims": outcome.dims.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<String, Value>>(),
        "facts": facts,
        "notes": outcome.notes,
        "summary": eq_summary,
    });
    let (solve_sha, _) = write_json_atomic(&req.record_dir.join("solve_outcome.json"), &solve_val)?;
    stages.push(build_stage(
        "solve",
        "Solve Fixed-Boundary GS",
        if converged { "completed" } else { "failed" },
        Some("solve_outcome.json"),
        Some(solve_sha),
        Some(t_solve_start.clone()),
        Some(t_solve_end.clone()),
        eq_summary.clone(),
    ));

    let badge = build_eq_trust_badge(
        "fixed-boundary",
        converged,
        Some(converged),
        true,
        residual,
        iterations,
        if converged { None } else { Some("fixed-boundary Picard iteration did not converge".into()) },
    );

    if req.stop_after.as_deref() == Some("solve") {
        let _ = write_fyo_record_bundle(
            &req.record_dir,
            &record_id,
            "plan.jsonld",
            &plan_text,
            &kernel,
            &outcome,
            &raw,
            &badge,
            &t_solve_start,
            &t_solve_end,
        )?;
        stages.push(pending_report);
        return save_stages_manifest(&req.record_dir, "eq-solovev", &record_id, "paused", stages, Some(badge));
    }

    // ── Stage 3: report ──────────────────────────────────────────────────────
    let t_rep_start = now_iso();
    let (produced, _rec) = write_fyo_record_bundle(
        &req.record_dir,
        &record_id,
        "plan.jsonld",
        &plan_text,
        &kernel,
        &outcome,
        &raw,
        &badge,
        &t_plan_start,
        &now_iso(),
    )?;

    let q0_num = facts.get("q0").copied().unwrap_or(f64::NAN);
    let psi_num = facts.get("psi_axis").copied().unwrap_or(f64::NAN);
    let p_num = facts.get("p_axis").copied().unwrap_or(f64::NAN);
    let q0_ana = analytic_val["q0"].as_f64().unwrap_or(f64::NAN);
    let psi_ana = analytic_val["psi_axis_Wb"].as_f64().unwrap_or(f64::NAN);
    let p_ana = analytic_val["p_axis_Pa"].as_f64().unwrap_or(f64::NAN);
    let rel_err = |got: f64, exp: f64| -> Value {
        if got.is_finite() && exp.is_finite() && exp != 0.0 {
            json!(((got - exp) / exp).abs())
        } else {
            Value::Null
        }
    };

    let report_val = json!({
        "schema": "fylite.eq-solovev-report/1",
        "nr": req.nr,
        "method": req.method,
        "numerical": if converged { "converged" } else { "not_converged" },
        "physical": "synthetic_analytic_comparison_only",
        "analytic_comparison": {
            "q0_numeric": q0_num,
            "q0_analytic": q0_ana,
            "q0_rel_error": rel_err(q0_num, q0_ana),
            "psi_axis_numeric_Wb": psi_num,
            "psi_axis_analytic_Wb": psi_ana,
            "psi_axis_rel_error": rel_err(psi_num, psi_ana),
            "p_axis_numeric_Pa": p_num,
            "p_axis_analytic_Pa": p_ana,
            "p_axis_rel_error": rel_err(p_num, p_ana),
        },
        "produced": produced.iter().map(|p| json!({
            "port": p.port,
            "uri": p.storage_uri,
            "sha256": p.sha256,
            "bytes": p.bytes,
        })).collect::<Vec<_>>(),
        "trust_badge": badge,
    });
    let (rep_sha, _) = write_json_atomic(&req.record_dir.join("report.json"), &report_val)?;
    stages.push(build_stage(
        "report",
        "Analytic Verification & Trust Badge",
        if converged { "completed" } else { "failed" },
        Some("report.json"),
        Some(rep_sha),
        Some(t_rep_start),
        Some(now_iso()),
        report_val["analytic_comparison"].clone(),
    ));

    let run_state = if converged { "succeeded" } else { "failed" };
    save_stages_manifest(&req.record_dir, "eq-solovev", &record_id, run_state, stages, Some(badge))
}

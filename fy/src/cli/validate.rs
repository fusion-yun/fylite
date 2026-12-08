//! `fy validate` — pre-flight validation of device cards, observation requests, and plans.

use super::Args;
use crate::data_ops;
use crate::node::Node;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Default)]
pub(crate) struct Report {
    pub(crate) ok: bool,
    pub(crate) errors: Vec<String>,
    pub(crate) warnings: Vec<String>,
    pub(crate) details: BTreeMap<String, Node>,
}

pub(crate) fn load_device_node(spec: &str) -> Result<(String, Node), String> {
    let p = Path::new(spec);
    if p.is_file() {
        let node = data_ops::read_raw_path(p)
            .ok_or_else(|| format!("--device {spec}: failed to parse device document"))?;
        return Ok((p.display().to_string(), node));
    }
    if let Some(loc) = data_ops::facts_locate("device", spec) {
        if let Some(text) = &loc.text {
            let node = data_ops::read_raw_text(text)
                .ok_or_else(|| format!("--device {spec}: embedded card does not parse"))?;
            return Ok((format!("facts:device/{spec}"), node));
        }
        if let Some(doc) = &loc.document {
            let mut node = data_ops::read_raw_path(doc)
                .ok_or_else(|| format!("--device {spec}: failed to parse {}", doc.display()))?;
            if let Some(res) = data_ops::facts_resolution("device", spec) {
                let mut req = Node::map();
                let card_text = std::fs::read_to_string(doc).map_err(|e| e.to_string())?;
                req.set("card", data_ops::input_text(&card_text)).ok();
                req.set("resolution", data_ops::input_text(&crate::json::to_string(&res, false))).ok();
                req.set("form", "document".into()).ok();
                if let Ok(ans) = data_ops::resolve_device(&req) {
                    if let Some(resolved_doc) = ans.get("document").cloned() {
                        node = resolved_doc;
                    }
                }
            }
            return Ok((doc.display().to_string(), node));
        }
        #[cfg(feature = "mdsip")]
        if let Some(manifest) = &loc.manifest {
            let mut req = Node::map();
            req.set("manifest", manifest.display().to_string().into()).ok();
            let ans = data_ops::call("assemble_manifest", &req)
                .map_err(|e| format!("--device {spec}: {e}"))?;
            let doc = ans
                .get("document")
                .cloned()
                .ok_or_else(|| format!("--device {spec}: assemble_manifest returned no document"))?;
            return Ok((manifest.display().to_string(), doc));
        }
        #[cfg(not(feature = "mdsip"))]
        if loc.manifest.is_some() {
            return Err(format!(
                "--device {spec}: feature `mdsip` is required to validate device manifest at {}",
                loc.dir.display()
            ));
        }
        return Err(format!("--device {spec}: found entry at {} but no card document", loc.dir.display()));
    }
    if let Some(local) = super::run::find_local_device_card(spec) {
        let node = data_ops::read_raw_path(&local)
            .ok_or_else(|| format!("--device {spec}: failed to parse {}", local.display()))?;
        return Ok((local.display().to_string(), node));
    }
    let builtins: Vec<&str> = crate::embedded_facts::builtin_devices().into_iter().map(|(s, _)| s).collect();
    Err(format!(
        "--device {spec}: device not found (available built-ins: {})",
        builtins.join(", ")
    ))
}

fn check_unique_names(items: &Node, path: &str, errors: &mut Vec<String>) -> usize {
    let Some(list) = items.as_list() else {
        errors.push(format!("{path} must be a list"));
        return 0;
    };
    let mut seen = HashSet::new();
    for (idx, item) in list.iter().enumerate() {
        let Some(name) = item.get("name").and_then(Node::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            errors.push(format!("{path}[{idx}] is missing a non-empty `name`"));
            continue;
        };
        if !seen.insert(name.to_string()) {
            errors.push(format!("{path}: duplicate channel/sensor name {name:?}"));
        }
    }
    list.len()
}

#[cfg_attr(not(feature = "builtin-kernel"), allow(unused_variables))]
pub(crate) fn validate_device(spec: &str, require_circuit: bool, require_magnetics: bool, rep: &mut Report) {
    let (source, dev) = match load_device_node(spec) {
        Ok(v) => v,
        Err(e) => {
            rep.errors.push(e);
            return;
        }
    };
    rep.details.insert("device_source".into(), Node::Str(source));

    // Check explicit COCOS / units on device card before invoking kernel door.
    if let Some(cocos_val) = dev.get("cocos") {
        let ok = cocos_val.as_i64() == Some(17) || cocos_val.as_f64() == Some(17.0);
        if !ok {
            rep.errors.push(format!("device `cocos` must be 17, got {}", crate::json::to_string(cocos_val, false)));
        }
    }
    if let Some(tf) = dev.get("tf") {
        match tf.get("b_field_phi_vacuum_r").and_then(|n| n.get("unit")).and_then(Node::as_str) {
            Some("T.m") => {}
            Some(other) => rep.errors.push(format!("tf/b_field_phi_vacuum_r/unit must be \"T.m\", got {other:?}")),
            None => rep.errors.push("tf/b_field_phi_vacuum_r/unit is missing (expected \"T.m\")".into()),
        }
    }

    // Validate magnetics uniqueness and angle unit bounds (rad vs deg confusion check).
    if let Some(mag) = dev.get("magnetics") {
        if let Some(loops) = mag.get("flux_loop") {
            let _ = check_unique_names(loops, "magnetics/flux_loop", &mut rep.errors);
        }
        if let Some(probes) = mag.get("b_field_pol_probe") {
            let n = check_unique_names(probes, "magnetics/b_field_pol_probe", &mut rep.errors);
            if n > 0 {
                if let Some(list) = probes.as_list() {
                    let two_pi = std::f64::consts::TAU + 1e-6;
                    for (idx, p) in list.iter().enumerate() {
                        match p.get("poloidal_angle").and_then(Node::as_f64) {
                            Some(ang) if ang.is_finite() && ang.abs() <= two_pi => {}
                            Some(ang) => rep.errors.push(format!(
                                "magnetics/b_field_pol_probe[{idx}]/poloidal_angle={ang} looks out of radian range [-2pi, 2pi] (did you pass degrees?)"
                            )),
                            None => rep.errors.push(format!(
                                "magnetics/b_field_pol_probe[{idx}] is missing `poloidal_angle` [rad]"
                            )),
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "builtin-kernel")]
    {
        // Invoke in-process fy_kernel `code/device_check` directly (works without external .so).
        let mut settings = Node::map();
        if require_circuit {
            settings.set("require_circuit", Node::Int(1)).ok();
        }
        let mut inputs = Node::map();
        inputs.set("device", dev).ok();
        let mut plan = Node::map();
        plan.set("settings", settings).ok();
        plan.set("inputs", inputs).ok();

        let doc = fy_kernel::tree::Doc::from_val(&plan);
        match fy_kernel::case::run_doc("code/device_check", &doc) {
            Ok(outcome) => {
                let mut facts_map = Node::map();
                let mut n_loops = 0i64;
                let mut n_probes = 0i64;
                for f in &outcome.facts {
                    facts_map.set(f.key, Node::Float(f.value)).ok();
                    if f.key == "n_flux_loops" {
                        n_loops = f.value as i64;
                    } else if f.key == "n_pol_probes" {
                        n_probes = f.value as i64;
                    }
                }
                if require_magnetics && (n_loops == 0 || n_probes == 0) {
                    rep.errors.push(format!(
                        "--require-magnetics failed: n_flux_loops={n_loops}, n_pol_probes={n_probes}"
                    ));
                }
                rep.details.insert("device_check".into(), facts_map);
                rep.details.insert(
                    "device_notes".into(),
                    Node::List(outcome.notes.into_iter().map(Node::Str).collect()),
                );
            }
            Err(refusal) => {
                rep.errors.push(format!(
                    "code/device_check refused (code={}): {}",
                    refusal.code, refusal.message
                ));
            }
        }
    }
    #[cfg(not(feature = "builtin-kernel"))]
    {
        let _ = dev;
        rep.warnings.push("skipped `code/device_check` kernel gate (built without `builtin-kernel`)".into());
    }
}

pub(crate) fn validate_observations(path: &Path, rep: &mut Report) {
    if !path.is_file() {
        rep.errors.push(format!("--observations {}: file does not exist", path.display()));
        return;
    }
    let Some(node) = data_ops::read_raw_path(path) else {
        rep.errors.push(format!("--observations {}: failed to parse JSON/JSON-LD/YAML", path.display()));
        return;
    };

    fn walk_conventions(n: &Node, loc: &str, errors: &mut Vec<String>) {
        if let Some(m) = n.as_map() {
            for (k, v) in m.iter() {
                if k == "cocos" {
                    let ok = v.as_i64() == Some(17) || v.as_f64() == Some(17.0);
                    if !ok {
                        errors.push(format!("{loc}/cocos: expected 17, got {}", crate::json::to_string(v, false)));
                    }
                } else if k == "flux_unit" && v.as_str() != Some("Wb/full_turn") {
                    errors.push(format!("{loc}/flux_unit: expected \"Wb/full_turn\", got {}", crate::json::to_string(v, false)));
                } else if k == "radial_coordinate" && v.as_str() != Some("sqrt(Phi_t/Phi_t_edge)") {
                    errors.push(format!(
                        "{loc}/radial_coordinate: expected \"sqrt(Phi_t/Phi_t_edge)\", got {}",
                        crate::json::to_string(v, false)
                    ));
                } else {
                    walk_conventions(v, &format!("{loc}/{k}"), errors);
                }
            }
        } else if let Some(l) = n.as_list() {
            for (idx, item) in l.iter().enumerate() {
                walk_conventions(item, &format!("{loc}[{idx}]"), errors);
            }
        }
    }
    walk_conventions(&node, "observations", &mut rep.errors);

    let mut checked_any = false;
    let obs_list = node
        .get("observations")
        .or_else(|| node.get("inputs").and_then(|i| i.get("observations")));
    if let Some(obs_node) = obs_list {
        checked_any = true;
        let Some(items) = obs_node.as_list() else {
            rep.errors.push("`observations` must be a non-empty list".into());
            return;
        };
        if items.is_empty() {
            rep.errors.push("`observations` list cannot be empty".into());
        }
        let mut seen_ids = HashSet::new();
        for (idx, item) in items.iter().enumerate() {
            let where_ = format!("observations[{idx}]");
            if let Some(id) = item.get("id").and_then(Node::as_str) {
                if !seen_ids.insert(id.to_string()) {
                    rep.errors.push(format!("{where_}: duplicate observation id {id:?}"));
                }
            }
            match item.get("measured").or_else(|| item.get("value")).and_then(Node::as_f64) {
                Some(v) if v.is_finite() => {}
                Some(v) => rep.errors.push(format!("{where_}: non-finite measured value {v}")),
                None => rep.errors.push(format!("{where_}: missing numeric `measured` value")),
            }
            match item.get("sigma").and_then(Node::as_f64) {
                Some(s) if s.is_finite() && s > 0.0 => {}
                Some(s) => rep.errors.push(format!("{where_}: `sigma` must be finite and > 0, got {s}")),
                None => rep.errors.push(format!("{where_}: missing explicit `sigma` (1-sigma uncertainty)")),
            }
            match item.get("unit").or_else(|| item.get("units")).and_then(Node::as_str).map(str::trim) {
                Some(u) if !u.is_empty() => {}
                _ => rep.errors.push(format!("{where_}: missing explicit physical `unit`")),
            }
            let kind = item.get("kind").and_then(Node::as_str).unwrap_or("");
            if kind.contains("poloidal_probe") || kind.contains("b_probe") || kind.contains("flux_loop") {
                match item.get("r_m").or_else(|| item.get("r")).and_then(Node::as_f64) {
                    Some(r) if r.is_finite() && r > 0.0 => {}
                    _ => rep.errors.push(format!("{where_}: magnetic probe/loop requires explicit positive `r_m` (`r`)")),
                }
                if !item.get("z_m").or_else(|| item.get("z")).and_then(Node::as_f64).is_some_and(f64::is_finite) {
                    rep.errors.push(format!("{where_}: magnetic probe/loop requires finite `z_m` (`z`)"));
                }
                if kind.contains("probe") {
                    match item.get("angle_rad").or_else(|| item.get("poloidal_angle")).and_then(Node::as_f64) {
                        Some(a) if a.is_finite() && a.abs() <= std::f64::consts::TAU + 1e-6 => {}
                        Some(a) => rep.errors.push(format!("{where_}: poloidal `angle_rad`={a} must be in radians [-2pi, 2pi]")),
                        None => rep.errors.push(format!("{where_}: poloidal probe requires explicit `angle_rad` (`poloidal_angle`)")),
                    }
                }
            }
        }
        rep.details.insert("n_observations".into(), Node::Int(items.len() as i64));
    }

    if node.get("flux_loop").is_some() || node.get("b_field_pol_probe").is_some() {
        checked_any = true;
        if let Some(loops) = node.get("flux_loop") {
            let _ = check_unique_names(loops, "flux_loop", &mut rep.errors);
        }
        if let Some(probes) = node.get("b_field_pol_probe") {
            let _ = check_unique_names(probes, "b_field_pol_probe", &mut rep.errors);
        }
    }

    if node.get("response_t_per_a").is_some() {
        checked_any = true;
        let rows = node.get("response_t_per_a").and_then(Node::as_list).map(|l| l.len()).unwrap_or(0);
        if rows == 0 {
            rep.errors.push("`response_t_per_a` must be a non-empty 2D matrix".into());
        }
    }

    if !checked_any {
        rep.errors.push(
            "no recognized observation structure (`observations`, `flux_loop`, `b_field_pol_probe`, or `response_t_per_a`) found".into(),
        );
    }
}

pub(crate) fn validate_plan(path: &Path, rep: &mut Report) {
    if !path.is_file() {
        rep.errors.push(format!("--plan {}: file does not exist", path.display()));
        return;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "toml"
        || (matches!(ext.as_str(), "yaml" | "yml") && crate::l1_config::looks_like_l1_yaml(path))
    {
        match crate::l1_config::parse_file(path) {
            Ok(cfg) => {
                rep.details.insert(
                    "plan_format".into(),
                    Node::Str(if ext == "toml" { "L1 TOML" } else { "L1 YAML" }.into()),
                );
                rep.details.insert("l1_mode".into(), Node::Str(cfg.mode.as_str().into()));
                rep.details.insert("l1_device".into(), Node::Str(cfg.device.clone()));
                if let Ok((_, dev_node)) = load_device_node(&cfg.device) {
                    if let Err(e) = crate::l1_config::compile_to_plan_node(&cfg, &dev_node) {
                        rep.errors.push(format!("--plan {}: {e}", path.display()));
                    }
                }
            }
            Err(e) => rep.errors.push(e),
        }
        return;
    }
    match crate::case::read_source(path) {
        Ok((_src, _doc)) => {
            #[cfg(feature = "builtin-kernel")]
            if let Err(e) = crate::case::compose(vec![(_src, _doc)]) {
                rep.errors.push(format!("plan composition error: {e}"));
                return;
            }
            #[cfg(not(feature = "builtin-kernel"))]
            {
                if let Err(e) = crate::case::reject_static_vpl(&_doc) {
                    rep.errors.push(format!("plan composition error: {e}"));
                    return;
                }
                if _doc.get("@graph").is_some() {
                    if let Err(e) = sp_data::workflow_graph::parse_workflow_graph(&_doc) {
                        rep.errors.push(format!("workflow graph error: {e}"));
                        return;
                    }
                }
            }
            rep.details.insert("plan_format".into(), Node::Str("L2 JSON-LD/YAML".into()));
        }
        Err(e) => rep.errors.push(format!("--plan {}: {e}", path.display())),
    }
}

fn check_spd_cholesky(matrix: &serde_json::Value, expected_dim: usize, errors: &mut Vec<String>) {
    let Some(row_nodes) = matrix.as_array() else {
        errors.push(format!("covariance must be a {expected_dim}x{expected_dim} matrix"));
        return;
    };
    if row_nodes.len() != expected_dim {
        errors.push(format!("covariance must be a {expected_dim}x{expected_dim} matrix"));
        return;
    }
    let mut rows: Vec<Vec<f64>> = Vec::with_capacity(expected_dim);
    for (r_idx, row_node) in row_nodes.iter().enumerate() {
        let Some(cols) = row_node.as_array() else {
            errors.push(format!("covariance row {r_idx} must have length {expected_dim}"));
            return;
        };
        if cols.len() != expected_dim {
            errors.push(format!("covariance row {r_idx} must have length {expected_dim}"));
            return;
        }
        let mut parsed = Vec::with_capacity(expected_dim);
        for (c_idx, v) in cols.iter().enumerate() {
            match v.as_f64() {
                Some(f) if f.is_finite() => parsed.push(f),
                _ => {
                    errors.push(format!("covariance[{r_idx}][{c_idx}] must be finite"));
                    return;
                }
            }
        }
        rows.push(parsed);
    }

    for i in 0..expected_dim {
        for j in (i + 1)..expected_dim {
            let scale = 1.0_f64.max(rows[i][j].abs()).max(rows[j][i].abs());
            if (rows[i][j] - rows[j][i]).abs() > 1e-10 * scale {
                errors.push(format!("covariance matrix is not symmetric at ({i}, {j})"));
                return;
            }
        }
    }

    let mut l_mat = vec![vec![0.0_f64; expected_dim]; expected_dim];
    for i in 0..expected_dim {
        for j in 0..=i {
            let s: f64 = (0..j).map(|k| l_mat[i][k] * l_mat[j][k]).sum();
            if i == j {
                let diag = rows[i][i] - s;
                if diag <= 0.0 || !diag.is_finite() {
                    errors.push(format!(
                        "covariance matrix is not positive-definite at pivot {i} ({diag})"
                    ));
                    return;
                }
                l_mat[i][j] = diag.sqrt();
            } else {
                l_mat[i][j] = (rows[i][j] - s) / l_mat[j][j];
            }
        }
    }
}

pub(crate) fn validate_cert(path: &Path, rep: &mut Report) {
    if !path.is_file() {
        rep.errors.push(format!("--cert {}: file not found", path.display()));
        return;
    }
    let raw = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            rep.errors.push(format!("--cert {}: {e}", path.display()));
            return;
        }
    };
    let cert: serde_json::Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(e) => {
            rep.errors.push(format!("--cert {}: failed to parse JSON: {e}", path.display()));
            return;
        }
    };
    let Some(root) = cert.as_object() else {
        rep.errors.push("certificate root must be a JSON object".into());
        return;
    };

    if let Some(schema) = root.get("schema") {
        if schema.as_str() != Some("fydida.calibration-cert/1") {
            rep.errors.push(format!(
                "schema must be \"fydida.calibration-cert/1\", got {schema}"
            ));
        }
    }

    match root.get("device").and_then(serde_json::Value::as_str).map(str::trim) {
        Some(s) if !s.is_empty() => {}
        _ => rep.errors.push("device must be a non-empty string".into()),
    }

    match root.get("shot").and_then(serde_json::Value::as_i64) {
        Some(s) if s > 0 => {}
        _ => rep.errors.push("shot must be a strictly positive integer".into()),
    }

    match root.get("time_ns").and_then(serde_json::Value::as_i64) {
        Some(t) if t >= 0 => {}
        _ => rep.errors.push("time_ns must be a non-negative integer nanosecond timestamp".into()),
    }

    let mut n_channels = 0usize;
    match root.get("channels").and_then(serde_json::Value::as_array) {
        Some(items) if !items.is_empty() => {
            n_channels = items.len();
            let mut seen_ids = HashSet::new();
            for (idx, ch) in items.iter().enumerate() {
                let Some(cm) = ch.as_object() else {
                    rep.errors.push(format!("channels[{idx}] must be an object"));
                    continue;
                };
                match cm.get("id").and_then(serde_json::Value::as_str).map(str::trim) {
                    Some(cid) if !cid.is_empty() => {
                        if !seen_ids.insert(cid.to_string()) {
                            rep.errors.push(format!("duplicate channel id: {cid}"));
                        }
                    }
                    _ => rep.errors.push(format!("channels[{idx}].id must be a non-empty string")),
                }
                match cm.get("sigma").and_then(serde_json::Value::as_f64) {
                    Some(sig) if sig.is_finite() && sig > 0.0 => {}
                    _ => rep.errors.push(format!(
                        "channels[{idx}].sigma must be a strictly positive finite number"
                    )),
                }
            }
        }
        _ => rep.errors.push("channels must be a non-empty list".into()),
    }

    if let Some(cov) = root.get("covariance") {
        if !cov.is_null() && n_channels > 0 {
            check_spd_cholesky(cov, n_channels, &mut rep.errors);
        }
    }

    if let Some(stages) = root.get("stages") {
        if !stages.is_null() {
            match stages.as_array() {
                Some(items) if !items.is_empty() => {
                    let mut seen_stages = HashSet::new();
                    for (idx, st) in items.iter().enumerate() {
                        let Some(sm) = st.as_object() else {
                            rep.errors.push(format!("stages[{idx}].stage must be one of M, D, K"));
                            continue;
                        };
                        let stage = sm.get("stage").and_then(serde_json::Value::as_str).unwrap_or("");
                        if !matches!(stage, "M" | "D" | "K") {
                            rep.errors.push(format!("stages[{idx}].stage must be one of M, D, K"));
                            continue;
                        }
                        if !seen_stages.insert(stage.to_string()) {
                            rep.errors.push(format!("duplicate stage entry: {stage}"));
                        }
                        let status = sm.get("status").and_then(serde_json::Value::as_str).unwrap_or("");
                        if !matches!(status, "qualified" | "blocked" | "conditional") {
                            rep.errors.push(format!(
                                "stages[{idx}].status must be qualified, blocked, or conditional"
                            ));
                        }
                    }
                }
                _ => rep.errors.push("stages, when provided, must be a non-empty list".into()),
            }
        }
    }

    match root.get("owner_signoff").and_then(serde_json::Value::as_str).map(str::trim) {
        Some(s) if !s.is_empty() => {}
        _ => rep.errors.push("owner_signoff must be a non-empty string".into()),
    }

    let valid_sha = root
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .is_some_and(|s| s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    if !valid_sha {
        rep.errors.push("sha256 must be a 64-character lowercase hex digest".into());
    }

    rep.details.insert("cert_path".into(), Node::Str(path.display().to_string()));
    rep.details.insert("cert_channels".into(), Node::Int(n_channels as i64));
}

pub fn run(args: &Args) {
    super::apply_facts(args);
    if args.word(1) == "workflow" {
        super::workflow::run_validate(args);
        return;
    }

    let dev = args.flag("device");
    let obs = args.flag("observations");
    let plan = args.flag("plan");
    let cert = args.flag("cert");
    if dev.is_none() && obs.is_none() && plan.is_none() && cert.is_none() {
        eprintln!("fy validate: give at least one of --device, --plan, --observations, or --cert (--help for usage)");
        std::process::exit(2);
    }

    let mut rep = Report::default();
    if let Some(d) = dev {
        validate_device(d, args.has("require-circuit"), args.has("require-magnetics"), &mut rep);
    }
    if let Some(o) = obs {
        validate_observations(Path::new(o), &mut rep);
    }
    if let Some(p) = plan {
        validate_plan(Path::new(p), &mut rep);
    }
    if let Some(c) = cert {
        validate_cert(Path::new(c), &mut rep);
    }
    rep.ok = rep.errors.is_empty();

    if args.has("json") {
        let mut out = Node::map();
        out.set("ok", Node::Bool(rep.ok)).ok();
        out.set("errors", Node::List(rep.errors.iter().cloned().map(Node::Str).collect())).ok();
        out.set("warnings", Node::List(rep.warnings.iter().cloned().map(Node::Str).collect())).ok();
        let mut details = Node::map();
        for (k, v) in rep.details {
            details.set(&k, v).ok();
        }
        out.set("details", details).ok();
        println!("{}", crate::json::to_string(&out, true));
    } else {
        for (k, v) in &rep.details {
            println!("{k}: {}", crate::json::to_string(v, false));
        }
        for w in &rep.warnings {
            eprintln!("WARN: {w}");
        }
        for e in &rep.errors {
            eprintln!("ERROR: {e}");
        }
        println!("{}", if rep.ok { "PASS: validation succeeded" } else { "FAIL: validation failed" });
    }

    if !rep.ok {
        std::process::exit(1);
    }
}

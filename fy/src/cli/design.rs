//! `fy run design` — 0D operating-point design, POPCON operating-space scans,
//! ohmic breakdown design, and device readiness checks.

use super::Args;

fn die(msg: &str) -> ! {
    eprintln!("fy run design: {msg}");
    std::process::exit(2);
}

fn push_common_run_flags(args: &Args, argv: &mut Vec<String>) {
    for f in args.all("facts") {
        argv.push("--facts".into());
        argv.push(f.to_string());
    }
    for c in args.all("cases") {
        argv.push("--cases".into());
        argv.push(c.to_string());
    }
    if let Some(d) = args.flag("device") {
        argv.push("--device".into());
        argv.push(d.to_string());
    }
    if let Some(p) = args.flag("preset") {
        argv.push("--preset".into());
        argv.push(p.to_string());
    }
    if let Some(r) = args.flag("record") {
        argv.push("--record".into());
        argv.push(r.to_string());
    }
    if args.has("offline") {
        argv.push("--offline".into());
    }
    if args.has("dry-run") {
        argv.push("--dry-run".into());
    }
    if args.has("json") {
        argv.push("--json".into());
    }
    for o in &args.open {
        argv.push(o.as_written());
    }
}

/// Split `--axes` strings and expand `k=lo:hi:n` specs into `k=v1,v2,...` grid specs.
pub(crate) fn expand_axis_spec(raw: &str) -> Result<Vec<String>, String> {
    // Allow either one `k=lo:hi:n` / `k=v1,v2` entry OR comma-separated `k1=...,k2=...` entries.
    let mut parts: Vec<String> = Vec::new();
    for piece in raw.split(',') {
        let t = piece.trim();
        if t.is_empty() {
            continue;
        }
        if t.contains('=') || parts.is_empty() {
            parts.push(t.to_string());
        } else if let Some(last) = parts.last_mut() {
            last.push(',');
            last.push_str(t);
        }
    }
    let mut grids = Vec::with_capacity(parts.len());
    for entry in parts {
        let (k, vals) = super::workflow::ops::expand_param_values(&entry)?;
        grids.push(format!("{k}={}", vals.join(",")));
    }
    Ok(grids)
}

pub fn run(args: &Args) {
    let emit_wf = args.has("emit-workflow");
    let sub = if args.word(0) == "run" { args.word(2) } else { args.word(1) };
    match sub {
        "point" => {
            if emit_wf {
                super::workflow::emit_single_step_workflow(
                    "design/point",
                    "code/universal_pulse",
                    args,
                    &[("tier", "fast".to_string())],
                );
                return;
            }
            let mut argv = vec!["run".to_string()];
            if let Some(cfg) = args.flag("config") {
                argv.push(cfg.to_string());
            } else {
                argv.push("0d-design".to_string());
            }
            push_common_run_flags(args, &mut argv);
            super::dispatch_spec_argv(&argv, super::run::run);
        }
        "popcon" => {
            let mut grid_specs: Vec<String> =
                args.all("grid").into_iter().map(str::to_string).collect();
            for raw in args.all("axes") {
                match expand_axis_spec(raw) {
                    Ok(mut expanded) => grid_specs.append(&mut expanded),
                    Err(e) => die(&e),
                }
            }
            if grid_specs.len() != 2 {
                die(&format!(
                    "`fy run design popcon` requires exactly 2 scan axes via `--axes` or `--grid`, got {}",
                    grid_specs.len()
                ));
            }
            if emit_wf {
                super::workflow::emit_single_step_workflow(
                    "design/popcon",
                    "code/scenario_design",
                    args,
                    &[("axes", grid_specs.join(";"))],
                );
                return;
            }
            let mut argv = vec!["run".to_string()];
            if let Some(cfg) = args.flag("config") {
                argv.push(cfg.to_string());
            } else {
                argv.push("0d-design".to_string());
            }
            for g in grid_specs {
                argv.push("--grid".into());
                argv.push(g);
            }
            push_common_run_flags(args, &mut argv);
            super::dispatch_spec_argv(&argv, super::run::run);
        }
        "breakdown" => {
            if emit_wf {
                super::workflow::emit_single_step_workflow(
                    "design/breakdown",
                    "code/breakdown",
                    args,
                    &[],
                );
                return;
            }
            super::apply_facts(args);
            if args.flag("input").is_none() && args.flag("config").is_some() {
                let mut argv = vec!["run".to_string(), args.flag("config").unwrap().to_string()];
                push_common_run_flags(args, &mut argv);
                super::dispatch_spec_argv(&argv, super::run::run);
            } else {
                super::workflow::ops::run_single_module("breakdown", args, &[]);
            }
        }
        "check-device" => {
            if emit_wf {
                let mut extra = Vec::new();
                if args.has("require-circuit") {
                    extra.push(("require_circuit", "true".to_string()));
                }
                if args.has("require-magnetics") {
                    extra.push(("require_magnetics", "true".to_string()));
                }
                super::workflow::emit_single_step_workflow(
                    "design/check-device",
                    "code/device_check",
                    args,
                    &extra,
                );
                return;
            }
            let mut argv = vec!["validate".to_string()];
            for f in args.all("facts") {
                argv.push("--facts".into());
                argv.push(f.to_string());
            }
            if let Some(d) = args.flag("device") {
                argv.push("--device".into());
                argv.push(d.to_string());
            }
            if args.has("require-circuit") {
                argv.push("--require-circuit".into());
            }
            if args.has("require-magnetics") {
                argv.push("--require-magnetics".into());
            }
            if args.has("json") {
                argv.push("--json".into());
            }
            super::dispatch_spec_argv(&argv, super::validate::run);
        }
        other => die(&format!("unknown subcommand `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_axis_spec_handles_pair_and_comma_lists() {
        let pair = expand_axis_spec("ne_bar=2e19:6e19:3,p_aux=2e6:6e6:3").unwrap();
        assert_eq!(pair.len(), 2);
        assert!(pair[0].starts_with("ne_bar="));
        assert!(pair[1].starts_with("p_aux="));

        let single = expand_axis_spec("ne=1,2,3").unwrap();
        assert_eq!(single, ["ne=1,2,3"]);
    }
}

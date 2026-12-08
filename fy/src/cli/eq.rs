//! `fy run eq` — native FYO-aligned equilibrium workflow subcommands (`solovev`, `reconstruct`, `inspect`).

use super::Args;
#[cfg(feature = "builtin-kernel")]
use crate::eq_workflow::{default_record_dir, inspect, reconstruct, solovev};
#[cfg(feature = "builtin-kernel")]
use std::path::PathBuf;

#[cfg(feature = "builtin-kernel")]
fn die(msg: &str) -> ! {
    eprintln!("fy run eq: {msg}");
    std::process::exit(2);
}

#[cfg(not(feature = "builtin-kernel"))]
pub fn run(_args: &Args) {
    eprintln!(
        "ERR_SCOPE ({}): `fy run eq` requires feature `builtin-kernel` or external `--plugin` workflow",
        sp_doc::dispatch::ERR_SCOPE
    );
    std::process::exit(1);
}

#[cfg(feature = "builtin-kernel")]
pub fn run(args: &Args) {
    super::apply_facts(args);

    let sub = if args.word(0) == "run" { args.word(2) } else { args.word(1) };
    let as_json = args.has("json");
    let emit_wf = args.has("emit-workflow");

    match sub {
        "solovev" => {
            let nr_raw = args.flag("nr").unwrap_or("65");
            let method = args.flag("method").unwrap_or("uniform_fdm").to_string();
            if emit_wf {
                super::workflow::emit_single_step_workflow(
                    "eq/solovev",
                    "code/fixed_boundary",
                    args,
                    &[
                        ("solovev", "true".to_string()),
                        ("nr", nr_raw.to_string()),
                        ("method", method),
                    ],
                );
                return;
            }
            let nr: usize = match args.flag("nr") {
                Some(raw) => raw
                    .parse()
                    .unwrap_or_else(|_| die(&format!("--nr must be 33, 65, or 129, got {raw:?}"))),
                None => 65,
            };
            let record_dir = args
                .flag("record")
                .map(PathBuf::from)
                .unwrap_or_else(|| default_record_dir("solovev"));
            let req = solovev::SolovevRequest {
                nr,
                method,
                record_dir,
                stop_after: args.flag("stop-after").map(str::to_string),
                resume_from: args.flag("resume-from").map(PathBuf::from),
            };
            match solovev::run(&req) {
                Ok(manifest) => {
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&manifest).expect("manifest json")
                        );
                    } else {
                        println!(
                            "eq solovev: {}  run_state={}  stages={}",
                            manifest.record_id,
                            manifest.run_state,
                            manifest.stages.len()
                        );
                    }
                    if manifest.run_state == "failed" {
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("fy run eq solovev: {e}");
                    std::process::exit(1);
                }
            }
        }
        "reconstruct" => {
            let config = args
                .flag("config")
                .unwrap_or_else(|| die("--config <path> is required for `fy run eq reconstruct`"));
            let record_dir = args
                .flag("record")
                .map(PathBuf::from)
                .unwrap_or_else(|| default_record_dir("reconstruct"));
            let req = reconstruct::ReconstructRequest {
                config_path: PathBuf::from(config),
                device_override: args.flag("device").map(str::to_string),
                record_dir,
                stop_after: args.flag("stop-after").map(str::to_string),
                resume_from: args.flag("resume-from").map(PathBuf::from),
            };
            match reconstruct::run(&req) {
                Ok(manifest) => {
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&manifest).expect("manifest json")
                        );
                    } else {
                        println!(
                            "eq reconstruct: {}  run_state={}  stages={}",
                            manifest.record_id,
                            manifest.run_state,
                            manifest.stages.len()
                        );
                    }
                    if manifest.run_state == "failed" {
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("fy run eq reconstruct: {e}");
                    std::process::exit(1);
                }
            }
        }
        "inspect" => {
            let record = args
                .flag("record")
                .unwrap_or_else(|| die("--record <dir> is required for `fy run eq inspect`"));
            let req = inspect::InspectRequest {
                record_dir: PathBuf::from(record),
                stage: args.flag("stage").map(str::to_string),
                channel: args.flag("channel").map(str::to_string),
                compare_dir: args.flag("compare").map(PathBuf::from),
            };
            match inspect::run(&req) {
                Ok(val) => {
                    if as_json {
                        println!("{}", serde_json::to_string_pretty(&val).expect("inspect json"));
                    } else {
                        let wf = val["manifest"]["workflow"].as_str().unwrap_or("?");
                        let state = val["manifest"]["run_state"].as_str().unwrap_or("?");
                        println!("eq inspect: workflow={wf} run_state={state} verified=true");
                    }
                }
                Err(e) => {
                    eprintln!("fy run eq inspect: {e}");
                    std::process::exit(1);
                }
            }
        }
        "solve" => {
            let mode = args.flag("mode").unwrap_or("fixed");
            let module = match (mode, args.has("evolve")) {
                ("fixed", _) => "fixed_boundary",
                ("free", true) => "evolve_free_boundary",
                ("free", false) => "forward",
                (other, _) => die(&format!("unknown --mode `{other}` (expected fixed or free)")),
            };
            let mut extra: Vec<(&str, String)> = Vec::new();
            if let Some(m) = args.flag("method") {
                extra.push(("method", m.to_string()));
            }
            if emit_wf {
                super::workflow::emit_single_step_workflow("eq/solve", module, args, &extra);
                return;
            }
            super::workflow::ops::run_single_module(module, args, &extra);
        }
        "analyze" => {
            let mut extra: Vec<(&str, String)> = Vec::new();
            if let Some(m) = args.flag("metrics") {
                extra.push(("metrics", m.to_string()));
            }
            if emit_wf {
                super::workflow::emit_single_step_workflow(
                    "eq/analyze",
                    "code/equilibrium_analyze",
                    args,
                    &extra,
                );
                return;
            }
            super::workflow::ops::run_single_module("equilibrium_analyze", args, &extra);
        }
        "em" => {
            let target = args.flag("target").unwrap_or("vstab");
            match target {
                "vertical" => {
                    if emit_wf {
                        super::workflow::emit_single_step_workflow(
                            "eq/em",
                            "code/vstab",
                            args,
                            &[("mode", "control".to_string())],
                        );
                        return;
                    }
                    super::workflow::ops::run_single_module(
                        "vstab",
                        args,
                        &[("mode", "control".to_string())],
                    );
                }
                "forces" | "coilshare" | "vessel" | "wall" | "vstab" => {
                    if emit_wf {
                        super::workflow::emit_single_step_workflow("eq/em", target, args, &[]);
                        return;
                    }
                    super::workflow::ops::run_single_module(target, args, &[]);
                }
                other => die(&format!("unknown --target `{other}`")),
            }
        }
        other => die(&format!(
            "unknown subcommand `{other}` (expected solovev, reconstruct, inspect, solve, analyze, or em)"
        )),
    }
}

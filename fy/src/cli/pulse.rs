//! `fy run pulse` — 1.5D discharge evolution, H&CD sources, interpretive transport,
//! and edge/pedestal modeling.

use super::Args;

fn die(msg: &str) -> ! {
    eprintln!("fy run pulse: {msg}");
    std::process::exit(2);
}

pub fn run(args: &Args) {
    let emit_wf = args.has("emit-workflow");
    let sub = if args.word(0) == "run" { args.word(2) } else { args.word(1) };
    match sub {
        "evolve" => {
            if emit_wf {
                let mut extra = Vec::new();
                if let Some(solver) = args.flag("solver") {
                    extra.push(("solver", solver.to_string()));
                }
                let op = match args.flag("solver") {
                    Some("graph") => "code/graph_transport",
                    Some("evolve") => "code/evolve",
                    _ => "code/universal_pulse",
                };
                super::workflow::emit_single_step_workflow("pulse/evolve", op, args, &extra);
                return;
            }
            let mut argv = vec!["run".to_string()];
            if let Some(cfg) = args.flag("config") {
                argv.push(cfg.to_string());
            } else {
                argv.push("1.5d-evolve".to_string());
            }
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
            if let Some(s) = args.flag("snapshot-every") {
                argv.push("--snapshot-every".into());
                argv.push(s.to_string());
            }
            if let Some(s) = args.flag("resume") {
                argv.push("--resume".into());
                argv.push(s.to_string());
            }
            if let Some(s) = args.flag("resume-from") {
                argv.push("--resume-from".into());
                argv.push(s.to_string());
            }
            if let Some(solver) = args.flag("solver") {
                argv.push(format!("solver={solver}"));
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
            super::dispatch_spec_argv(&argv, super::run::run);
        }
        "hcd" => {
            super::apply_facts(args);
            let source = args.flag("source").unwrap_or("ec");
            let (op, extra): (&str, Vec<(&str, String)>) = match source {
                "nbi" => ("beam", vec![]),
                "ec" => ("rf_ray", vec![("mode", "ec".into())]),
                "lh" => ("rf_ray", vec![("mode", "lh".into())]),
                "icrh" => ("icrh", vec![]),
                other => die(&format!("unknown H&CD --source `{other}`")),
            };
            if emit_wf {
                super::workflow::emit_single_step_workflow("pulse/hcd", op, args, &extra);
                return;
            }
            super::workflow::ops::run_single_module(op, args, &extra);
        }
        "interpretive" => {
            if emit_wf {
                super::workflow::emit_single_step_workflow(
                    "pulse/interpretive",
                    "code/interpretive",
                    args,
                    &[],
                );
                return;
            }
            super::apply_facts(args);
            super::workflow::ops::run_single_module("interpretive", args, &[]);
        }
        "edge" => {
            super::apply_facts(args);
            let model = args.flag("model").unwrap_or("eped-nn");
            let op = match model {
                "eped-nn" => "pedestal",
                "lengyel-sol" => "sol",
                "coupled" => "core_edge",
                other => die(&format!("unknown edge --model `{other}`")),
            };
            if emit_wf {
                super::workflow::emit_single_step_workflow("pulse/edge", op, args, &[]);
                return;
            }
            super::workflow::ops::run_single_module(op, args, &[]);
        }
        other => die(&format!("unknown subcommand `{other}`")),
    }
}

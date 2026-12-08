//! Native host command specification, path formatting, and thin wrapper over `sp_data::cli`.

use crate::document::Node;
use std::sync::OnceLock;

pub mod design;
#[cfg(feature = "diag")]
pub mod diag;
pub mod doctor;
pub mod eq;
pub(crate) mod external_ops;
pub mod facts;
pub mod host;
pub mod list;
pub mod pulse;
#[cfg(feature = "builtin-kernel")]
pub mod run;
#[cfg(not(feature = "builtin-kernel"))]
pub mod run {
    pub(crate) use super::{find_local_device_card, offline};
    use std::io::IsTerminal;

    pub fn run(args: &super::Args) {
        match args.word(1) {
            "op" | "plan" | "resume" | "inspect" => {
                super::workflow::run(args);
                return;
            }
            "eq" => {
                super::eq::run(args);
                return;
            }
            "design" => {
                if args.word(2) == "check-device" || args.has("emit-workflow") {
                    super::design::run(args);
                    return;
                }
                eprintln!(
                    "ERR_SCOPE ({}): `fy run design {}` requires feature `builtin-kernel` or `fy run --plugin ...`",
                    sp_doc::dispatch::ERR_SCOPE,
                    args.word(2)
                );
                std::process::exit(1);
            }
            "pulse" => {
                if args.has("emit-workflow") {
                    super::pulse::run(args);
                    return;
                }
                eprintln!(
                    "ERR_SCOPE ({}): `fy run pulse {}` requires feature `builtin-kernel` or `fy run --plugin ...`",
                    sp_doc::dispatch::ERR_SCOPE,
                    args.word(2)
                );
                std::process::exit(1);
            }
            _ => {}
        }
        super::apply_facts(args);
        let targets = args.all("target");
        if args.flag("spec").is_some()
            || targets.as_slice() == ["-"]
            || (targets.len() == 1 && targets[0].starts_with("builtin:"))
        {
            if let Ok(loaded) = super::workflow::load_workflow_input(args, "target") {
                super::workflow::execute_loaded_workflow(loaded, args);
                return;
            }
        }
        if targets.len() == 1 && !targets[0].ends_with(".toml") {
            if let Ok(loaded) = super::workflow::load_workflow_input(args, "target") {
                if super::workflow::is_workflow_or_operator_doc(&loaded.doc) {
                    super::workflow::execute_loaded_workflow(loaded, args);
                    return;
                }
            }
        }
        if args.flag("spec").is_none() && targets.is_empty() && !std::io::stdin().is_terminal() {
            if let Ok(loaded) = super::workflow::load_workflow_input(args, "target") {
                super::workflow::execute_loaded_workflow(loaded, args);
                return;
            }
        }
        eprintln!(
            "ERR_SCOPE ({}): `fy run` physics targets require feature `builtin-kernel` (workflows and external `--plugin` runs remain available)",
            sp_doc::dispatch::ERR_SCOPE
        );
        std::process::exit(1);
    }
}

/// Locate a local checkout `facts/<spec>/device.jsonld` or `facts/builtin/<spec>/device.jsonld` card.
pub(crate) fn find_local_device_card(spec: &str) -> Option<std::path::PathBuf> {
    let mut seeds = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        seeds.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            seeds.push(p.to_path_buf());
        }
    }
    for seed in seeds {
        let mut here: Option<&std::path::Path> = Some(seed.as_path());
        while let Some(dir) = here {
            for rel in [
                std::path::PathBuf::from("facts").join("builtin").join(spec).join("device.jsonld"),
                std::path::PathBuf::from("facts").join(spec).join("device.jsonld"),
            ] {
                let cand = dir.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
            here = dir.parent();
        }
    }
    None
}

pub(crate) fn offline(args: &Args) -> bool {
    args.has("offline")
        || std::env::var("FYLITE_OFFLINE")
            .map(|v| !v.trim().is_empty() && v != "0")
            .unwrap_or(false)
}
pub mod validate;
pub mod workflow;

/// Parse synthetic CLI argv against the built-in spec and forward to a subcommand handler.
pub(crate) fn dispatch_spec_argv(argv: &[String], handler: fn(&Args)) {
    match parse(spec(), HOST, &spec().prog, argv) {
        Parsed::Run(sub_args) => handler(&sub_args),
        Parsed::Help(text) => print!("{text}"),
        Parsed::Error(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    }
}

/// Apply `--facts` roots to both the host's `data_ops` layer and `sp_data::facts`,
/// reporting missing/invalid named roots to stderr.
pub(crate) fn apply_facts(args: &Args) {
    let given = args.all("facts");
    if !given.is_empty() {
        let roots = crate::data_ops::parse_roots(given);
        crate::data_ops::use_roots(Some(roots.clone()));
        sp_data::facts::use_roots(Some(roots));
    }
    for line in crate::data_ops::root_problems() {
        eprintln!("fylite: {line}");
    }
}

pub use sp_data::cli::{
    parse, parse_spec, usage, Action, ArgDef, Args, CommandDef, Kind, Nargs, OpenArg, Parsed,
    Spec, Spelling, HOST,
};

// ─────────────────────── 路径怎么写给人看（一处实现） ───────────────────────

/// 内置那一档在输出里的写法。★**字面量**（`const` 用不了运行期查询），但**由门子钉住**：
/// `the_labels_match_the_library` 把它与 `data_ops::facts_info()` 的答案对齐——库那边改了名，
/// 这条会红，而不是两处从此各说各话。
pub(crate) const BUILTIN: &str = "<buildin>";

/// 搜索路径的环境变量名（同上：字面量 + 门子钉住）。
#[cfg(any(feature = "builtin-kernel", test))]
pub(crate) const FACTS_ENV: &str = "SP_FACTS_PATH";

#[cfg(test)]
mod label_gate {
    use super::{BUILTIN, FACTS_ENV};

    /// ★2026-09-30（PLAN F-37）：这两个标签印在给人看的输出里，真源是**链进来的库**
    /// （`facts_info`）——常量为了 `const` 上下文只能是字面量，那就让这条门子保证它们不漂。
    #[test]
    fn the_labels_match_the_library() {
        let info = crate::data_ops::facts_info().expect("SpData answers facts_info");
        assert_eq!(BUILTIN, info.get("bundled_root").and_then(|v| v.as_str()).unwrap_or("?"));
        assert_eq!(FACTS_ENV, info.get("env").and_then(|v| v.as_str()).unwrap_or("?"));
    }
}

/// `$HOME` 收成 `~`。★只用在**给人看**的排版上：`--json` 那一面照旧给完整路径
/// ——机器要的是能直接打开的那一个，而 `~` 要 shell 才展得开。
pub(crate) fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && h != "/" && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// 「内置」的那几个根：编进二进制的那一档，加上**检出自己的暂存区**
/// （`dist/facts` 与 `dist/cases`——构建正是从它们出 `facts.rs` 与模板的）。
fn builtin_roots() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Some(r) = crate::data_ops::facts_repo_facts() {
        v.push(r);
    }
    if let Some(r) = crate::corpus::repo_cases() {
        v.push(r);
    }
    v
}

/// 一条路径写给人看。
///
/// ★★★**内置那一档的构建期路径不出现在输出里**（用户裁定 2026-09-08）：它说的是
/// 构建这份二进制的那台机器的目录布局，而读者拿它既打不开（发行版上根本没有那个
/// 目录）也不该看见。落在内置根里的文件因此写成 `<buildin>/device/east.jsonld`
/// ——**哪一份**仍然说得出，只是不再连着谁的家目录一起说。
/// ★其余路径照打（收掉 `$HOME`）：那是调用方自己用 `--facts` / `$FY_FACTS_PATH`
/// 给进来的，回显它是在回答「我给的那个根生效了吗」。
pub(crate) fn shown(p: &std::path::Path) -> String {
    if p.as_os_str() == BUILTIN {
        return BUILTIN.to_string();
    }
    if let Ok(Some(emb)) = crate::embedded_facts::root() {
        if p == emb {
            return BUILTIN.to_string();
        }
        if let Ok(rel) = p.strip_prefix(&emb) {
            return format!("{BUILTIN}/{}", rel.display());
        }
    }
    for r in builtin_roots() {
        if p == r {
            return BUILTIN.to_string();
        }
        if let Ok(rel) = p.strip_prefix(&r) {
            return format!("{BUILTIN}/{}", rel.display());
        }
    }
    tilde(p)
}

pub const SPEC_TEXT: &str = include_str!("../../cli.json");

/// The spec, parsed once for the process via `sp_data::cli::parse_spec`.
pub fn spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| parse_spec(SPEC_TEXT).unwrap_or_else(|e| panic!("{e}")))
}

/// The strings of a JSON array (`Node::Array`, `Node::List`, or scalar `Node::Str`),
/// shared with `host::banner`.
pub(crate) fn str_items(n: &Node) -> Vec<String> {
    match n {
        Node::List(l) => l.iter().filter_map(Node::as_str).map(str::to_string).collect(),
        Node::Array(a) => a.as_str().map(|s| s.to_vec()).unwrap_or_default(),
        Node::Str(s) => vec![s.clone()],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    fn run(s: &str) -> Args {
        match parse(spec(), HOST, "fylite", &argv(s)) {
            Parsed::Run(a) => a,
            other => panic!("{s:?} did not parse: {other:?}"),
        }
    }

    fn err(s: &str) -> String {
        match parse(spec(), HOST, "fylite", &argv(s)) {
            Parsed::Error(e) => e,
            other => panic!("{s:?} should have been refused: {other:?}"),
        }
    }

    #[test]
    fn the_spec_parses_and_enforces_six_verbs_plus_help_adr() {
        use std::collections::BTreeSet;
        let names: BTreeSet<&str> = spec()
            .commands_for(HOST)
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        let expected: BTreeSet<&str> = [
            "run", "data", "list", "validate", "doctor", "serve", "help",
        ]
        .into_iter()
        .collect();
        assert_eq!(names, expected, "FYL-ADR-120 requires exact 6 verbs + help");
        for retired_cmd in ["design", "eq", "pulse", "diag", "dida", "workflow", "facts", "host", "workbench", "module"] {
            assert!(
                spec().retired.iter().any(|(k, _)| k == retired_cmd),
                "missing retired mapping for `{retired_cmd}`"
            );
            assert!(
                !names.contains(retired_cmd),
                "retired command `{retired_cmd}` must not remain live at top level"
            );
        }
        assert!(spec().default_command.is_none());
        assert_eq!(spec().prog, "fy");
    }

    #[test]
    fn workflow_ops_and_inline_or_pipe_commands_parse() {
        let ops = run("list ops --domain hcd --json");
        assert_eq!(ops.command, ["list", "ops"]);
        assert_eq!(ops.flag("domain"), Some("hcd"));
        assert!(ops.has("json"));

        let op = run("run op rf_ray --template");
        assert_eq!(op.command, ["run", "op"]);
        assert_eq!(op.flag("name"), Some("rf_ray"));
        assert!(op.has("template"));

        let wf_inline = run("validate workflow -c pedestal --json");
        assert_eq!(wf_inline.command, ["validate", "workflow"]);
        assert_eq!(wf_inline.flag("spec"), Some("pedestal"));

        let wf_pipe = run("run - --from-record prev_rec --param ne_ped=0.4:0.8:3");
        assert_eq!(wf_pipe.command, ["run"]);
        assert_eq!(wf_pipe.all("target"), ["-"]);
        assert_eq!(wf_pipe.flag("from-record"), Some("prev_rec"));
        assert_eq!(wf_pipe.all("param"), ["ne_ped=0.4:0.8:3"]);

        let short_pipe = run("run - --dry-run");
        assert_eq!(short_pipe.command, ["run"]);
        assert_eq!(short_pipe.all("target"), ["-"]);
        assert!(short_pipe.has("dry-run"));

        let short_inline = run("run -c pedestal --code code/pedestal --dry-run");
        assert_eq!(short_inline.command, ["run"]);
        assert_eq!(short_inline.flag("spec"), Some("pedestal"));
        assert_eq!(short_inline.flag("code"), Some("code/pedestal"));

        let builtins = run("list builtins --track eq --json");
        assert_eq!(builtins.command, ["list", "builtins"]);
        assert_eq!(builtins.flag("track"), Some("eq"));
        assert!(builtins.has("json"));

        let run_builtin = run("run builtin:pulse/edge --dry-run");
        assert_eq!(run_builtin.command, ["run"]);
        assert_eq!(run_builtin.all("target"), ["builtin:pulse/edge"]);

        let run_analyze = run("run builtin:eq/analyze --dry-run");
        assert_eq!(run_analyze.command, ["run"]);
        assert_eq!(run_analyze.all("target"), ["builtin:eq/analyze"]);

        let emit_pulse = run("run pulse hcd --source ec --emit-workflow");
        assert_eq!(emit_pulse.command, ["run", "pulse", "hcd"]);
        assert!(emit_pulse.has("emit-workflow"));

        let data_facts = run("data facts status --root /tmp/facts --json");
        assert_eq!(data_facts.command, ["data", "facts", "status"]);
        assert_eq!(data_facts.flag("root"), Some("/tmp/facts"));
        assert!(data_facts.has("json"));

        let serve_stdio = run("serve stdio");
        assert_eq!(serve_stdio.command, ["serve", "stdio"]);

        let serve_http = run("serve --personal-root /tmp/p --port 8765");
        assert_eq!(serve_http.command, ["serve"]);
        assert_eq!(serve_http.all("personal-root"), ["/tmp/p"]);

        let help_cmd = run("help run eq");
        assert_eq!(help_cmd.command, ["help"]);
        assert_eq!(help_cmd.all("topic"), ["run", "eq"]);

        assert!(err("module list").contains("retired"));
        assert!(err("eq solovev").contains("run eq"));
        assert!(err("design point").contains("run design"));
        assert!(err("pulse evolve").contains("run pulse"));
        assert!(err("diag reconstruct").contains("run diag"));
        assert!(err("facts status").contains("data facts"));
        assert!(err("host").contains("serve stdio"));
        assert!(err("workflow ops").contains("list ops"));
    }

    #[test]
    fn no_command_prints_help_and_browser_commands_are_rejected() {
        assert!(matches!(parse(spec(), HOST, &spec().prog, &[]), Parsed::Help(_)));
        assert!(err("app").contains("unknown command"));
        assert!(err("--port 8123").contains("unknown option"));
    }

    #[test]
    fn a_group_descends_and_binds_positionals() {
        let a = run("data in.json -o out.h5 --format hdf5 --layout imas");
        assert_eq!(a.command, ["data"]);
        assert_eq!(a.all("input"), ["in.json"]);
        assert_eq!(a.flag("output"), Some("out.h5"));
        assert_eq!(a.flag("format"), Some("hdf5"));
        let a = run("data a.json b.json --policy keep -o out.json");
        assert_eq!(a.all("input"), ["a.json", "b.json"]);
        assert_eq!(a.flag("output"), Some("out.json"));
        let a = run("data info shot.nc --json");
        assert_eq!(a.command, ["data", "info"]);
        assert_eq!(a.all("file"), ["shot.nc"]);
        assert!(a.has("json"));
        let a = run("run p1.jsonld p2.jsonld -o rec");
        assert_eq!(a.all("target"), ["p1.jsonld", "p2.jsonld"]);
        assert_eq!(a.flag("record"), Some("rec"));
        let a = run("list scenarios reconstruction --line analysis");
        assert_eq!(a.command, ["list", "scenarios"]);
        assert_eq!(a.all("name"), ["reconstruction"]);
        assert_eq!(a.flag("line"), Some("analysis"));
    }

    #[test]
    fn a_scenario_parameter_is_collected_not_refused() {
        let a = run("run analysis --device east shot=123456 time=4.4 --only-magnetic=true");
        assert_eq!(a.all("target"), ["analysis"]);
        assert_eq!(a.flag("device"), Some("east"));
        assert!(a.open.iter().all(|o| o.key != "shot" && o.key != "time"), "{:?}", a.open);
        assert_eq!(a.flag("shot"), Some("123456"));
        assert_eq!(a.flag("time"), Some("4.4"));
        let b = run("run analysis --device east --shot 123456 --time 4.4");
        assert_eq!((b.flag("shot"), b.flag("time")), (a.flag("shot"), a.flag("time")));
        assert!(err("run analysis shot=nine").contains("wants an integer"));
        let one = a.open.iter().find(|o| o.key == "only-magnetic").expect("collected");
        assert_eq!(one.literal(), "true");
        let a = run("run model transport --alpha --no-bootstrap chi0=0.4");
        let got: Vec<(&str, &str)> = a.open.iter().map(|o| (o.key.as_str(), o.literal())).collect();
        assert_eq!(got, [("alpha", "true"), ("bootstrap", "false"), ("chi0", "0.4")]);
        let spaced = run("run model evolve --chi0 0.4 --dt -0.05 --alpha --no-bootstrap");
        assert_eq!(spaced.all("target"), ["model", "evolve"]);
        let sgot: Vec<(&str, &str)> = spaced.open.iter().map(|o| (o.key.as_str(), o.literal())).collect();
        assert_eq!(sgot, [("chi0", "0.4"), ("dt", "-0.05"), ("alpha", "true"), ("bootstrap", "false")]);
        let a = run("run -- weird=name.jsonld");
        assert!(a.open.is_empty());
        assert_eq!(a.all("target"), ["weird=name.jsonld"]);
        assert!(err("data tables --only-magnetic=true").contains("unknown option"));
    }

    #[test]
    fn a_retired_word_is_refused_with_its_replacement() {
        let e = err("case run plan.jsonld -o rec");
        assert!(e.contains("`case run` is retired") && e.contains("run <the same plans>"), "{e}");
        let e = err("case describe");
        assert!(e.contains("list kernel"), "{e}");
        let e = err("case");
        assert!(e.contains("`case` is retired"), "{e}");
        let e = err("workbench");
        assert!(e.contains("`workbench` is retired") && e.contains("serve"), "{e}");
    }

    #[test]
    fn refusals_are_by_name() {
        assert!(err("data in.json --bogus").contains("unknown option \"--bogus\""));
        let renamed = err("data fingerprint --machine east --ids wall --shot 1");
        assert!(renamed.contains("--machine") && renamed.contains("renamed to --device"),
                "{renamed}");
        assert!(err("data info").contains("needs at least one <file>"));
        assert!(err("data in.json --format xml").contains("takes one of"));
        assert!(err("frobnicate").contains("unknown command"));
    }

    #[test]
    fn help_is_generated_from_the_spec() {
        let u = usage(spec(), HOST, &spec().prog, &[]);
        assert!(!u.contains("app ") && u.contains("data ") && u.contains("run ") && u.contains("list "));
        assert!(!u.contains("runs `app`"));
        let u = usage(spec(), HOST, &spec().prog, &["data"]);
        assert!(u.contains("--format json|geqdsk|hdf5|netcdf|imas-hdf5|zarr|onetwo"), "{u}");
        assert!(!u.contains("--bin-dir"));
        let u = usage(spec(), HOST, &spec().prog, &["run"]);
        assert!(u.contains("[key=value...]") && u.contains("scenario parameters:"), "{u}");
        assert!(!usage(spec(), HOST, &spec().prog, &["data", "info"]).contains("key=value..."));
        match parse(spec(), HOST, "fylite", &argv("run --help")) {
            Parsed::Help(h) => assert!(h.contains("--record")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn notes_and_examples_print_after_the_arguments() {
        let u = usage(spec(), HOST, &spec().prog, &["data"]);
        let (a, n, e, h) = (u.find("arguments:"), u.find("\nnotes:\n"), u.find("\nexamples:\n"), u.find("-h, --help"));
        assert!(a < n && n < e && e < h && a.is_some(), "{u}");
        assert!(u.contains("  fy data "), "{u}");
        let top = usage(spec(), HOST, &spec().prog, &[]);
        assert!(top.contains("\nexamples:\n") && top.contains("\nnotes:\n"), "{top}");
        let k = usage(spec(), HOST, &spec().prog, &["list", "kernel"]);
        assert!(!k.contains("notes:") && !k.contains("examples:"), "{k}");
    }
}

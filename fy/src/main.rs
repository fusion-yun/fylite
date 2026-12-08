//! The native fylite command-line entry point. Commands are declared in fy/cli.json.

use fy_host::cli;

fn kernel_version_word() -> String {
    #[cfg(feature = "builtin-kernel")]
    {
        if fy_host::kernel::Kernel::is_linked_in() {
            let v = env!("FYLITE_KERNEL_VERSION");
            return if v.is_empty() { "linked".to_string() } else { v.to_string() };
        }
        return "external".to_string();
    }
    #[cfg(not(feature = "builtin-kernel"))]
    {
        "none".to_string()
    }
}

/// `fy --version`：一行，`<VERSION>+<commit> <版别> <档位> <链接>`，例
/// `0.0.1-alpha+6ea7c9d3 internal full static`。★第一段是下游登记与核对的那个串
/// （数据中心 `fy-releases.json`，PLAN DC-30.X3），其后三段说清是哪一种构建。版别在运行时问
/// （与 banner 同源：`facts::flavour`），其余构建时定（见 `build.rs`）。
///
/// ★★末尾另有两段 `sp=<数据层 sp-data 的版本+提交> kernel=<内核版本|external>`：两层**各自独立的
/// 版本号**。第一段照旧，下游按它核对。（2026-09-26..27 第一段之后是 `runtime=<中间层版本>`；FYL-ADR-104 Z-2
/// 起数据层是 spdata 的 `sp-data`。）
fn version_line() -> String {
    format!(
        "{}+{} {} {} {} sp={} kernel={}",
        env!("FY_BUILD_VERSION"),
        env!("FY_BUILD_COMMIT"),
        fy_host::data_ops::facts_flavour(),
        env!("FY_BUILD_MODE"),
        env!("FY_BUILD_LINK"),
        sp_data::IDENTITY,
        kernel_version_word(),
    )
}

pub(crate) fn main() -> std::process::ExitCode {
    #[cfg(all(feature = "diag", feature = "builtin-kernel"))]
    for code in ["dida_assimilate", "dida_reconstruct", "dida_uq"] {
        fy_kernel::document::case::register_external_operator(code);
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let non_banner: Vec<String> = argv
        .iter()
        .filter(|arg| arg.as_str() != "--nobanner")
        .cloned()
        .collect();
    if non_banner.len() >= 2 && non_banner[0] == "run" && non_banner[1] == "diag" {
        let registry = fy_host::cli::spec();
        if registry.command(fy_host::cli::HOST, &["run", "diag"]).is_some() {
            #[cfg(feature = "diag")]
            {
                return fy_host::cli::diag::run(
                    &format!("{} run diag", registry.prog),
                    &non_banner[2..],
                );
            }
            #[cfg(not(feature = "diag"))]
            {
                eprintln!(
                    "ERR_SCOPE ({}): `fy run diag` requires feature `diag`",
                    sp_doc::dispatch::ERR_SCOPE
                );
                return std::process::ExitCode::from(1);
            }
        }
    }
    sp_data::facts::set_builtin_root(fy_host::embedded_facts::root().ok().flatten());
    //: ★`App` (sp-data) answers `--version`, invokes `before_parse` (stderr banner),
    //: parses `cli::spec()` with `FY_` env-prefix, pre-mounts `data`, and dispatches
    //: fylite host commands under the permanent six-verb + help grammar (`FYL-ADR-120`).
    let app = sp_data::cli::App::from_spec(cli::spec().clone(), cli::HOST, version_line())
        .env_prefix("FY")
        .before_parse(|argv| fy_host::banner::emit_argv(argv))
        .command("doctor", |a| { cli::doctor::run(a); 0 }).unwrap()
        .command("data facts", |a| { cli::facts::run(a); 0 }).unwrap()
        .command("run", |a| { cli::run::run(a); 0 }).unwrap()
        .command("list", |a| { cli::list::run(a); 0 }).unwrap()
        .command("validate", |a| { cli::validate::run(a); 0 }).unwrap()
        .command("serve", |a| {
            if a.word(1) == "stdio" {
                cli::host::run(a);
                0
            } else {
                #[cfg(feature = "serve")]
                {
                    if let Err(error) = fy_host::serve::run(a, version_line()) {
                        die(&error);
                    }
                    0
                }
                #[cfg(not(feature = "serve"))]
                {
                    let _ = a;
                    die("`fy serve` HTTP mode requires feature `serve` (use `fy serve stdio` for the stdio bridge)");
                }
            }
        })
        .unwrap()
        .command("help", |a| {
            let topics = a.all("topic");
            if topics.len() >= 2 && topics[0] == "run" && topics[1] == "diag" {
                #[cfg(feature = "diag")]
                {
                    print!(
                        "{}",
                        cli::usage(cli::diag::spec(), cli::HOST, "fy run diag", &topics[2..])
                    );
                    return 0;
                }
            }
            let text = cli::usage(cli::spec(), cli::HOST, &cli::spec().prog, &topics);
            if !topics.is_empty() && cli::spec().command(cli::HOST, &topics).is_none() {
                eprintln!("{text}");
                return 2;
            }
            print!("{text}");
            0
        })
        .unwrap();
    std::process::ExitCode::from(app.run(&argv) as u8)
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(2);
}

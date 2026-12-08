//! `fy data facts` — thin host wrapper delegating to `sp_data::cli::run_facts`.

use super::Args;

/// Dispatch `fy data facts <action>` through the `sp_data::cli` package frontend.
pub fn run(args: &Args) {
    let mut forwarded = args.clone();
    if forwarded.word(0) == "data" && forwarded.word(1) == "facts" {
        forwarded.command.remove(0);
    }
    let code = sp_data::cli::run_facts(&forwarded, &sp_data::api::Context::default());
    if code != 0 {
        std::process::exit(code);
    }
}

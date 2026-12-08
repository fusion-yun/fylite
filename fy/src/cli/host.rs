//! A persistent stdio JSON-lines bridge (`fy serve stdio`) for external workflow orchestration.
use super::Args;
use std::io::{self, BufRead, Write};

pub fn run(_args: &Args) {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let reply = match line {
            Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                #[cfg(feature = "builtin-kernel")]
                Ok(request) => match crate::bridge::dispatch(&request) {
                    Ok(result) => serde_json::json!({"ok":true,"result":result}),
                    Err(error) => serde_json::json!({"ok":false,"error":error}),
                },
                #[cfg(not(feature = "builtin-kernel"))]
                Ok(_request) => serde_json::json!({
                    "ok": false,
                    "error": format!("ERR_SCOPE ({}): `fy serve stdio` requires feature `builtin-kernel`", sp_doc::dispatch::ERR_SCOPE)
                }),
                Err(error) => serde_json::json!({"ok":false,"error":error.to_string()}),
            },
            Err(error) => {
                eprintln!("fy serve stdio: {error}");
                std::process::exit(2);
            }
        };
        if writeln!(stdout, "{reply}")
            .and_then(|_| stdout.flush())
            .is_err()
        {
            std::process::exit(2);
        }
    }
}

//! Probe the Rust operation vocabulary or perform a JSON call for Python tooling.
#![forbid(unsafe_code)]

use std::io::{self, Read};
use std::process::ExitCode;

fn call(op: &str) -> Result<String, String> {
    let mut text = String::new();
    io::stdin()
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    let mut request = sp_data::json::parse(&text).map_err(|error| error.to_string())?;
    if let sp_data::document::Node::Map(map) = &mut request {
        map.insert("arrays", "json".into());
    }
    sp_data::api::call(op, &request)
        .map(|response| response.to_json())
        .map_err(|error| error.to_string())
}

fn run(args: &[String]) -> Result<String, String> {
    match args {
        [flag] if flag == "--version" => Ok(sp_data::IDENTITY.into()),
        [flag, op] if flag == "--call" => call(op),
        [] => Err("usage: spdata_ops --version | --call OP | OP [OP …]".into()),
        ops => {
            let missing: Vec<_> = ops
                .iter()
                .filter(|op| !sp_data::api::OPS.contains(&op.as_str()))
                .collect();
            if missing.is_empty() {
                Ok(format!(
                    "[ops] all {} host operations are present",
                    ops.len()
                ))
            } else {
                Err(format!(
                    "[ops] missing: {}",
                    missing
                        .into_iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
        }
    }
}

fn main() -> ExitCode {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

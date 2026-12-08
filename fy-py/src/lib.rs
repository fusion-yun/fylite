//! Minimal PyO3 extension exposing FyLite FYO / JSON-LD entrypoints (`fylite._native`).

use pyo3::exceptions::{PyRuntimeError, PyValueError};
mod buffer_bridge;

use pyo3::prelude::*;
use serde_json::Value;
use std::path::Path;

fn to_json_string(val: Value) -> PyResult<String> {
    serde_json::to_string(&val)
        .map_err(|e| PyRuntimeError::new_err(format!("JSON serialization error: {e}")))
}

fn parse_optional_json(raw: Option<&str>, label: &str) -> PyResult<Option<Value>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(text) => serde_json::from_str::<Value>(text)
            .map(Some)
            .map_err(|e| PyValueError::new_err(format!("invalid {label} JSON: {e}"))),
        None => Ok(None),
    }
}

fn parse_required_json(raw: &str, label: &str) -> PyResult<Value> {
    serde_json::from_str::<Value>(raw)
        .map_err(|e| PyValueError::new_err(format!("invalid {label} JSON: {e}")))
}

#[pyfunction]
fn capabilities(py: Python<'_>) -> PyResult<String> {
    let val = py
        .detach(fy_host::sdk::capabilities)
        .map_err(PyRuntimeError::new_err)?;
    to_json_string(val)
}

#[pyfunction]
fn dispatch(py: Python<'_>, request_jsonld: &str) -> PyResult<String> {
    let req = parse_required_json(request_jsonld, "request_jsonld")?;
    let val = py
        .detach(|| fy_host::sdk::dispatch(&req))
        .map_err(PyRuntimeError::new_err)?;
    to_json_string(val)
}

#[pyfunction]
#[pyo3(signature = (kind, payload, options_json=None))]
fn validate(
    py: Python<'_>,
    kind: &str,
    payload: &str,
    options_json: Option<&str>,
) -> PyResult<String> {
    let opts = parse_optional_json(options_json, "options_json")?;
    let kind_owned = kind.to_string();
    let payload_owned = payload.to_string();
    let val = py
        .detach(|| fy_host::sdk::validate(&kind_owned, &payload_owned, opts.as_ref()))
        .map_err(PyRuntimeError::new_err)?;
    to_json_string(val)
}

#[pyfunction]
#[pyo3(signature = (text, format="toml", device=None, overrides_json=None))]
fn compile_l1(
    py: Python<'_>,
    text: &str,
    format: &str,
    device: Option<&str>,
    overrides_json: Option<&str>,
) -> PyResult<String> {
    let overrides = parse_optional_json(overrides_json, "overrides_json")?;
    let text_owned = text.to_string();
    let format_owned = format.to_string();
    let dev_owned = device.map(str::to_string);
    let val = py
        .detach(|| {
            fy_host::sdk::compile_l1(
                &text_owned,
                &format_owned,
                dev_owned.as_deref(),
                overrides.as_ref(),
            )
        })
        .map_err(PyRuntimeError::new_err)?;
    to_json_string(val)
}

#[pyfunction]
#[pyo3(signature = (plan_jsonld, record_dir=None, base_dir=None))]
fn run_plan(
    py: Python<'_>,
    plan_jsonld: &str,
    record_dir: Option<&str>,
    base_dir: Option<&str>,
) -> PyResult<String> {
    let plan_owned = plan_jsonld.to_string();
    let rec_owned = record_dir.map(str::to_string);
    let base_owned = base_dir.map(str::to_string);
    let val = py
        .detach(|| {
            fy_host::sdk::run_plan(
                &plan_owned,
                rec_owned.as_deref().map(Path::new),
                base_owned.as_deref().map(Path::new),
            )
        })
        .map_err(PyRuntimeError::new_err)?;
    to_json_string(val)
}

#[pyfunction]
fn run_eq(
    py: Python<'_>,
    action: &str,
    request_json: &str,
    record_dir: &str,
) -> PyResult<String> {
    let req = parse_required_json(request_json, "request_json")?;
    let action_owned = action.to_string();
    let rec_owned = record_dir.to_string();
    let val = py
        .detach(|| fy_host::sdk::run_eq(&action_owned, &req, Path::new(&rec_owned)))
        .map_err(PyRuntimeError::new_err)?;
    to_json_string(val)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(capabilities, m)?)?;
    m.add_function(wrap_pyfunction!(dispatch, m)?)?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(compile_l1, m)?)?;
    m.add_function(wrap_pyfunction!(run_plan, m)?)?;
    m.add_function(wrap_pyfunction!(run_eq, m)?)?;
    buffer_bridge::register_module(m)?;
    Ok(())
}

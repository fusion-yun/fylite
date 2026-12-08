//! Separate native pulse diagnostics from the standard FYO payload.

use serde_json::{json, Map, Value};

fn take_extensions(fields: &mut Map<String, Value>) -> Map<String, Value> {
    let keys: Vec<_> = fields
        .keys()
        .filter(|name| name.starts_with("fylite:"))
        .cloned()
        .collect();
    keys.into_iter()
        .filter_map(|key| fields.remove(&key).map(|value| (key, value)))
        .collect()
}

fn object(value: &mut Value) -> Result<&mut Map<String, Value>, &'static str> {
    value.as_object_mut().ok_or("missing assembled pulse row")
}

fn rows(value: &mut Value) -> Result<&mut Vec<Value>, &'static str> {
    value.as_array_mut().ok_or("missing assembled pulse series")
}

fn save_row(series: &mut Vec<Value>, mut fields: Map<String, Value>, time: &Value) {
    if !fields.is_empty() {
        fields.insert("time".into(), time.clone());
        series.push(Value::Object(fields));
    }
}

/// Publish only standard payload fields in the six IDS. Keep diagnostics on
/// their original time axis in the entry, including the source identifier.
pub(super) fn prepare(
    documents: &mut Value,
    record: &mut Map<String, Value>,
) -> Result<(), &'static str> {
    let summary = object(&mut documents["summary"]["global_quantities"])?;
    record.insert(
        "fylite:pulse_summary_extensions".into(),
        Value::Object(take_extensions(summary)),
    );

    let mut equilibrium = Vec::new();
    for frame in rows(&mut documents["equilibrium"]["time_slice"])? {
        let frame = object(frame)?;
        let mut extensions = take_extensions(frame);
        if let Some(profiles) = frame.get_mut("profiles_1d") {
            let profiles = take_extensions(object(profiles)?);
            if !profiles.is_empty() {
                extensions.insert("profiles_1d".into(), Value::Object(profiles));
            }
        }
        if let Some(boundary) = frame.get_mut("boundary") {
            let boundary = object(boundary)?;
            if boundary.get("type").is_some_and(Value::is_string) {
                if let Some(topology) = boundary.remove("type") {
                    extensions.insert("boundary_type".into(), topology);
                }
            }
            if let Some(strike) = boundary.get_mut("strike_point").filter(|v| v.is_object()) {
                *strike = Value::Array(vec![strike.take()]);
            }
        }
        save_row(&mut equilibrium, extensions, &frame["time"]);
    }
    if !equilibrium.is_empty() {
        record.insert(
            "fylite:pulse_equilibrium_receipts".into(),
            json!(equilibrium),
        );
    }

    let mut fast_ions = Vec::new();
    for frame in rows(&mut documents["core_profiles"]["profiles_1d"])? {
        let frame = object(frame)?;
        if let Some(channels) = frame.remove("fylite:nbi_fast_ions") {
            fast_ions.push(json!({"time": frame["time"], "channels": channels}));
        }
        if let Some(mut legacy) = frame.remove("profiles_1d") {
            let legacy = object(&mut legacy)?;
            if let Some(toroidal) = legacy.remove("j_tor") {
                frame.insert("j_phi".into(), toroidal);
            }
            frame.extend(std::mem::take(legacy));
        }
        if let Some(ions) = frame.get_mut("ion") {
            for ion in rows(ions)? {
                let ion = object(ion)?;
                if ion.get("label").is_some() && ion.get("label") == ion.get("name") {
                    ion.remove("label");
                }
            }
        }
    }
    if !fast_ions.is_empty() {
        record.insert("fylite:nbi_fast_ions".into(), json!(fast_ions));
    }

    for (ids, group, receipt) in [
        ("core_sources", "source", "fylite:pulse_source_receipts"),
        (
            "core_transport",
            "model",
            "fylite:pulse_transport_diagnostics",
        ),
    ] {
        let mut receipts = Vec::new();
        for series in rows(&mut documents[ids][group])? {
            let mut diagnostics = Vec::new();
            for row in rows(&mut series["profiles_1d"])? {
                let row = object(row)?;
                let mut extensions = take_extensions(row);
                if ids == "core_transport" {
                    if let Some(grid) = row.remove("grid") {
                        if row.contains_key("electrons") {
                            row.insert("grid_d".into(), grid.clone());
                            row.insert("grid_v".into(), grid);
                        } else {
                            extensions.insert("grid".into(), grid);
                        }
                    }
                    for name in ["chi_e", "chi_i", "d_ne", "v_pinch"] {
                        row.remove(name);
                    }
                }
                save_row(&mut diagnostics, extensions, &row["time"]);
            }
            if !diagnostics.is_empty() {
                receipts.push(json!({
                    "identifier": series["identifier"], "profiles_1d": diagnostics
                }));
            }
        }
        if !receipts.is_empty() {
            record.insert(receipt.into(), json!(receipts));
        }
    }
    Ok(())
}

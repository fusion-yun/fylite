//! Host-owned `--resume-from` record loading and lag continuity gating.

pub use fy_kernel::document::resume::{
    from_ports, from_record, same_kernel, Carried,
};
use crate::node::{self as json, Node};
use std::path::{Path, PathBuf};

fn num(n: &Node) -> Option<f64> {
    match n {
        Node::Float(f) => Some(*f),
        Node::Int(i) => Some(*i as f64),
        Node::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// `--resume-from` path: either a `record.jsonld` file or a directory containing it.
pub fn read(path: &Path) -> Result<(Carried, PathBuf), String> {
    let file = if path.is_dir() {
        path.join("record.jsonld")
    } else {
        path.to_path_buf()
    };
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("--resume-from {}: {e}", file.display()))?;
    let node =
        json::parse(&text).map_err(|e| format!("--resume-from {}: {e:?}", file.display()))?;
    let ty = node
        .as_map()
        .and_then(|m| m.get("type"))
        .and_then(Node::as_str);
    if ty != Some("spo:ComputationRecord") {
        return Err(format!(
            "--resume-from {}: this is not a record (type {:?}, wanted spo:ComputationRecord)",
            file.display(),
            ty.unwrap_or("-")
        ));
    }
    let carried = from_record(&node);
    if carried.is_empty() {
        return Err(format!(
            "--resume-from {}: this record carries no state to continue from — a single-step \
             code has no mid-march state, and that is an answer rather than a fault",
            file.display()
        ));
    }
    // A binding assembled from a relative receipt path must not later be
    // resolved relative to the new plan's directory a second time.
    let full = if file.is_absolute() {
        file.clone()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("resume working directory: {e}"))?
            .join(&file)
    };
    let base = full.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok((carried, base))
}

/// Verify whether all six declared lagged state slots carried over intact.
pub fn lag_carried(carried: &Carried, base: &Path) -> Result<(), String> {
    const REQUIRED_SLOTS: [(&str, &str); 6] = [
        ("psi_prev", "profiles_1d/fylite:psi_prev"),
        ("sigma_prev", "profiles_1d/fylite:sigma_prev"),
        ("psi_prev_dt", "profiles_1d/fylite:psi_prev_dt"),
        ("exch_prev", "profiles_1d/fylite:exch_prev"),
        ("dn_prev", "profiles_1d/fylite:dn_prev"),
        ("vn_prev", "profiles_1d/fylite:vn_prev"),
    ];
    const RAW_LAG: [&str; 5] = [
        "psi_prev_out",
        "sigma_prev_out",
        "exch_prev_out",
        "dn_prev_out",
        "vn_prev_out",
    ];
    if let Some((_, uri)) = carried.documents.iter().find(|(n, _)| n == "core_profiles") {
        let path = if Path::new(uri).is_absolute() {
            PathBuf::from(uri)
        } else {
            base.join(uri)
        };
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "cannot verify carried lag slots in `{}`: {e}",
                path.display()
            )
        })?;
        let doc = json::parse(&text).map_err(|e| {
            format!(
                "cannot parse carried core_profiles `{}`: {e:?}",
                path.display()
            )
        })?;
        let missing: Vec<&str> = REQUIRED_SLOTS
            .iter()
            .filter_map(|(name, slot_path)| doc.walk(slot_path, true).is_none().then_some(*name))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        return Err(format!(
            "core_profiles `{}` is missing required carried lag slot(s): {}",
            path.display(),
            missing.join(", ")
        ));
    }
    let Some(uri) = &carried.entry_uri else {
        return Err(
            "record has neither a carried `core_profiles` document nor a raw entry document to verify lag slots"
                .into(),
        );
    };
    let path = if Path::new(uri).is_absolute() {
        PathBuf::from(uri)
    } else {
        base.join(uri)
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read carried entry document `{}`: {e}", path.display()))?;
    let doc = json::parse(&text)
        .map_err(|e| format!("cannot parse carried entry document `{}`: {e:?}", path.display()))?;
    let Some(m) = doc.as_map() else {
        return Err(format!(
            "carried entry document `{}` is not a map",
            path.display()
        ));
    };
    let mut live = Vec::new();
    for key in RAW_LAG {
        let any = m.get(key).and_then(|n| match n {
            Node::Array(a) => a.to_f64().map(|v| v.iter().any(|x| *x != 0.0)),
            Node::List(l) => Some(l.iter().filter_map(num).any(|x| x != 0.0)),
            _ => None,
        });
        if any == Some(true) {
            live.push(key);
        }
    }
    if live.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the lagged arrays this run ended on ({}) were not handed over in `core_profiles`",
        live.join(" / ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_receipt_base_is_absolute_for_rebinding_into_another_plan() {
        let relative = PathBuf::from(format!(
            "output/relative-resume-base-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&relative).unwrap();
        let file = relative.join("record.jsonld");
        std::fs::write(&file, r#"{"type":"spo:ComputationRecord","fylite:state":{"settings":{"t_start":0.5},"documents":{"core_profiles":"state.jsonld"}}}"#).unwrap();
        let (carried, base) = read(&file).unwrap();
        assert!(base.is_absolute());
        assert_eq!(base, std::env::current_dir().unwrap().join(&relative));
        assert_eq!(carried.documents[0].1, "state.jsonld");
        std::fs::remove_dir_all(relative).unwrap();
    }

    #[test]
    fn magnetic_history_interval_is_declared_in_the_carried_document() {
        let slot = crate::fyo_interface::TABLES
            .iter()
            .find(|t| t.name == "CORE_PROFILES")
            .expect("core profile declaration")
            .slots
            .iter()
            .find(|s| s.key == "psi_prev_dt")
            .expect("magnetic interval declaration");
        assert_eq!((slot.units, slot.rank), ("s", "0d"));
        let (_, rows) = crate::fyo_interface::RESUME
            .iter()
            .find(|(code, _)| *code == "evolve")
            .expect("evolve resume declaration");
        assert!(rows
            .iter()
            .any(|r| r.kind == "lag" && r.out == "psi_prev_dt" && r.input == "psi_prev_dt"));
        let temp =
            std::env::temp_dir().join(format!("fylite-magnetic-clock-{}", std::process::id()));
        std::fs::create_dir_all(&temp).expect("test state directory");
        let file = temp.join("state.jsonld");
        let body = r#"{"type":"fyo:core_profiles","profiles_1d":{"fylite:psi_prev":[1.0,2.0],"fylite:sigma_prev":[3.0,4.0],"fylite:exch_prev":[0.0,0.0],"fylite:dn_prev":[0.5,0.5],"fylite:vn_prev":[0.0,0.0],"fylite:psi_prev_dt":[0.000001]}}"#;
        std::fs::write(&file, body).expect("test state document");
        let record = json::parse(r#"{"executed_code":{"id":"code/evolve"},"inputs":[{"binds_port":{"port_name":"core_profiles","port_direction":"output"},"bound_to":{"type":"fyo:core_profiles"},"bound_concretization":{"storage_uri":"state.jsonld"}}]}"#).expect("test record");
        let carried = from_record(&record);
        assert_eq!(
            carried.documents,
            vec![("core_profiles".to_string(), "state.jsonld".to_string())]
        );
        lag_carried(&carried, &temp).expect("complete magnetic lag history");
        let doc = json::parse(&std::fs::read_to_string(&file).expect("carried state read"))
            .expect("carried state parse");
        assert!(
            doc.walk(slot.path, true).is_some(),
            "host lost scalar magnetic history"
        );
        std::fs::remove_dir_all(&temp).expect("test state cleanup");
    }

    #[test]
    fn partial_lag_slots_are_refused_fail_closed() {
        let temp =
            std::env::temp_dir().join(format!("fylite-partial-lag-{}", std::process::id()));
        std::fs::create_dir_all(&temp).expect("test state directory");
        let file = temp.join("state.jsonld");
        let partial = r#"{"type":"fyo:core_profiles","profiles_1d":{"fylite:psi_prev":[1.0,2.0],"fylite:sigma_prev":[3.0,4.0],"fylite:exch_prev":[0.0,0.0]}}"#;
        std::fs::write(&file, partial).expect("partial state document");
        let record = json::parse(r#"{"executed_code":{"id":"code/evolve"},"inputs":[{"binds_port":{"port_name":"core_profiles","port_direction":"output"},"bound_to":{"type":"fyo:core_profiles"},"bound_concretization":{"storage_uri":"state.jsonld"}}]}"#).expect("test record");
        let carried = from_record(&record);
        let err = lag_carried(&carried, &temp).expect_err("partial lag slots must refuse");
        assert!(err.contains("psi_prev_dt"), "{err}");
        assert!(err.contains("dn_prev"), "{err}");
        assert!(err.contains("vn_prev"), "{err}");
        std::fs::remove_dir_all(&temp).expect("test state cleanup");
    }
}

//! Display tessellation of a successful axisymmetric fixed-boundary result.
use super::{sha256, workspace, Result};
use serde_json::{json, Value};
use std::f64::consts::TAU;
use std::path::Path;

const MAX_RINGS: usize = 256;
const SECTORS: usize = 48;

fn outline(entry: &Value) -> Option<Vec<[f64; 2]>> {
    let r = entry["boundary_r"].as_array()?;
    let z = entry["boundary_z"].as_array()?;
    if r.len() != z.len() || r.len() < 3 {
        return None;
    }
    let mut points = Vec::new();
    for (r, z) in r.iter().zip(z) {
        let p = [r.as_f64()?, z.as_f64()?];
        if p[0] <= 0.0 || !p.iter().all(|v| v.is_finite()) {
            return None;
        }
        if points.last() != Some(&p) {
            points.push(p);
        }
    }
    if points.first() == points.last() {
        points.pop();
    }
    if points.len() < 3 {
        return None;
    }
    let area2: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    if !area2.is_finite() || area2.abs() <= f64::EPSILON {
        return None;
    }
    if area2 < 0.0 {
        points.reverse();
    }
    let count = points.len().min(MAX_RINGS);
    Some(
        (0..count)
            .map(|index| points[index * points.len() / count])
            .collect(),
    )
}

fn surface(points: &[[f64; 2]]) -> (Vec<f64>, Vec<usize>, Vec<usize>) {
    let count = points.len();
    let mut vertices = Vec::with_capacity(count * SECTORS * 3);
    let mut faces = Vec::with_capacity(count * SECTORS * 6);
    let mut segments = Vec::with_capacity(count * SECTORS * 2);
    for sector in 0..SECTORS {
        let (sin, cos) = (TAU * sector as f64 / SECTORS as f64).sin_cos();
        for &[r, z] in points {
            vertices.extend([r * cos, r * sin, z]);
        }
        for point in 0..count {
            let next = (point + 1) % count;
            let a = sector * count + point;
            let b = sector * count + next;
            let c = ((sector + 1) % SECTORS) * count + point;
            let d = ((sector + 1) % SECTORS) * count + next;
            faces.extend([a, c, b, b, c, d]);
            segments.extend([point, point]);
        }
    }
    (vertices, faces, segments)
}

pub fn write_from_record(dir: &Path) -> Result<()> {
    let name = "workflow_record.jsonld";
    let bytes = workspace::read_file(&dir.join(name), 16 * 1024 * 1024)?;
    let record: Value = serde_json::from_slice(&bytes)
        .map_err(|_| super::Error::new(422, "Workflow record cannot be decoded"))?;
    if record["run_state"] != "succeeded" {
        return Ok(());
    }
    let Some(order) = record["topo_order"].as_array() else {
        return Ok(());
    };
    let Some((step, points)) = order
        .iter()
        .rev()
        .filter_map(Value::as_str)
        .find_map(|step| {
            let entry = &record["steps"][step];
            let operator = entry["operator"]
                .as_str()?
                .strip_prefix("code/")
                .unwrap_or(entry["operator"].as_str()?);
            if operator != "fixed_boundary" || entry["run_state"] != "succeeded" {
                return None;
            }
            outline(&entry["outputs"]["entry"]).map(|points| (step, points))
        })
    else {
        return Ok(());
    };
    let (vertices, faces, segments) = surface(&points);
    let mesh = json!({
        "kind": "axisymmetric-boundary-mesh", "units": "m", "axes": ["X", "Y", "Z"],
        "source": {"record": name, "sha256": sha256(&bytes), "step": step, "port": "entry"},
        "poloidal_points": points.len(), "toroidal_sectors": SECTORS,
        "vertices": vertices, "faces": faces,
        "boundary_mapping": {"version": 1, "rz": points, "face_to_segment": segments},
    });
    let content =
        serde_json::to_vec(&mesh).map_err(|_| super::Error::internal("Mesh encoding failed"))?;
    workspace::write_atomic(&dir.join("equilibrium-boundary.mesh.json"), &content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revolves_a_closed_outline_and_wraps_both_seams() {
        let ring = outline(
            &json!({"boundary_r":[1.0, 2.0, 2.0, 1.0, 1.0], "boundary_z":[-1.0,-1.0,1.0,1.0,-1.0]}),
        )
        .unwrap();
        let (vertices, faces, segments) = surface(&ring);
        assert_eq!(vertices.len(), SECTORS * 4 * 3);
        assert_eq!(faces.len(), SECTORS * 4 * 6);
        assert!(faces
            .chunks_exact(3)
            .all(|tri| tri[0] != tri[1] && tri[0] != tri[2] && tri[1] != tri[2]));
        assert!(faces[faces.len() - 6..].contains(&0));
        assert_eq!(&vertices[..3], &[1.0, 0.0, -1.0]);
        for (triangle, segment) in faces.chunks_exact(3).zip(&segments) {
            assert!(triangle.iter().all(|index| {
                index % ring.len() == *segment || index % ring.len() == (segment + 1) % ring.len()
            }));
        }
        assert_eq!(segments.len(), SECTORS * ring.len() * 2);
    }
}

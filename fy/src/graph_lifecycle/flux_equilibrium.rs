//! Refresh magnetic feedback from accepted circuit currents using the native GS door.
use fy_kernel::case::{
    self, GraphExteriorProvider, GraphFluxCalibration, GraphFluxMesh, GraphLowCurrentState,
    GraphTailGeometryTransfer, GraphTailNetwork,
};
use fy_kernel::tree::Doc;
use serde_json::{json, Value};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub equilibrium_plan: Value,
    pub active_channels: usize,
    pub refresh_after_a: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_seed: Option<Seed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_geometry: Option<GeometryRequest>,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GeometryRequest {
    f_edge_t_m: f64,
    psi_bins: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    electrical_probe_dt_s: Option<f64>,
    #[serde(default)]
    pub(super) install_accepted_geometry: bool,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Seed {
    basis_id: String,
    time_s: f64,
    boundary_kind: i32,
    psi_wb: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) material_transfer: Option<GraphTailGeometryTransfer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reference_current_a: Vec<f64>,
}

impl Seed {
    pub(super) fn belongs_to(&self, fit: &GraphFluxCalibration) -> bool {
        self.valid_for_basis(&fit.basis_id)
            && self.time_s == fit.time_s
            && self.reference_current_a.is_empty()
    }

    fn valid_for_basis(&self, basis: &str) -> bool {
        self.basis_id == basis
            && self.time_s.is_finite()
            && matches!(self.boundary_kind, 0 | 1)
            && !self.psi_wb.is_empty()
            && self.psi_wb.iter().all(|psi| psi.is_finite())
            && self.material_transfer.as_ref().is_none_or(|transfer| {
                transfer.mesh.basis_id == basis
                    && transfer.mesh.time_s == self.time_s
                    && (0. ..1e-12).contains(&transfer.inventory_relative_defect)
            })
    }

    pub(super) fn has_material_transfer(&self) -> bool {
        self.material_transfer.is_some()
    }

    pub(super) fn material_anchor(
        &self,
        basis: &str,
        channels: usize,
        time_s: f64,
        current: Option<&[f64]>,
    ) -> bool {
        self.valid_for_basis(basis)
            && self.has_material_transfer()
            && self.time_s <= time_s
            && self.reference_current_a.len() == channels
            && self.reference_current_a.iter().all(|i| i.is_finite())
            && (self.time_s < time_s || current.is_none_or(|i| i == self.reference_current_a))
    }
}

impl Config {
    pub(super) fn matches_material_request(&self, seed: &Seed) -> bool {
        match (&self.material_geometry, &seed.material_transfer) {
            (None, None) => true,
            (Some(request), Some(transfer)) => {
                transfer.electrical_probe.as_ref().map(|probe| probe.dt_s) == request.electrical_probe_dt_s
                    && transfer.electrical_probe.as_ref().is_none_or(|probe| probe.within_gates())
            }
            _ => false,
        }
    }

    fn calibrates(&self) -> bool {
        self.equilibrium_plan["inputs"]["flux_calibration_request"].is_object()
    }

    pub(super) fn validate(&self, network: Option<&GraphTailNetwork>) -> Result<(), String> {
        let network = network.ok_or("tail magnetic equilibrium requires an exterior circuit")?;
        let basis = network
            .basis_id
            .as_deref()
            .filter(|basis| !basis.is_empty())
            .ok_or("tail magnetic equilibrium requires a declared circuit basis")?;
        let handoff = network
            .flux_control
            .as_ref()
            .and_then(|control| control.calibration.as_ref());
        let n = network.resistance_ohm.len();
        if self.active_channels == 0
            || self.active_channels >= n
            || self.refresh_after_a.len() != n
            || self
                .refresh_after_a
                .iter()
                .any(|step| !step.is_finite() || *step <= 0.)
            || !self.equilibrium_plan["settings"].is_object()
            || !self.equilibrium_plan["inputs"]["device"].is_object()
            || (self.calibrates() && handoff.is_none())
            || (!self.calibrates()
                && (self.material_geometry.is_none() || network.flux_control.is_some()))
            || self.equilibrium_plan["inputs"]
                .get("flux_calibration_seed")
                .is_some()
            || self.handoff_seed.as_ref().is_some_and(|seed| {
                !seed.valid_for_basis(basis)
                    || seed.has_material_transfer()
                    || !seed.reference_current_a.is_empty()
                    || handoff.is_some_and(|fit| !seed.belongs_to(fit))
            })
            || self.material_geometry.as_ref().is_some_and(|mesh| {
                !mesh.f_edge_t_m.is_finite()
                    || mesh.f_edge_t_m == 0.
                    || !(16..=256).contains(&mesh.psi_bins)
                    || mesh.electrical_probe_dt_s.is_some_and(|dt| !dt.is_finite() || dt <= 0.)
                    || (mesh.install_accepted_geometry && mesh.electrical_probe_dt_s.is_none())
            })
            || self.equilibrium_plan["inputs"]
                .get("flux_material_mesh")
                .is_some()
        {
            return Err(
                "invalid tail flux recalibration basis, current thresholds or native plan".into(),
            );
        }
        Ok(())
    }

    pub(super) fn needs_refresh(
        &self,
        current: &[f64],
        active: Option<&GraphFluxCalibration>,
        seed: &Seed,
    ) -> bool {
        let reference = active.map_or(seed.reference_current_a.as_slice(), |fit| {
            fit.reference_current_a.as_slice()
        });
        current
            .iter()
            .zip(reference)
            .zip(&self.refresh_after_a)
            .any(|((current, reference), limit)| (current - reference).abs() >= *limit)
    }

    pub(super) fn solve(
        &self,
        state: &GraphLowCurrentState,
        current: &[f64],
        basis: &str,
        seed: Option<&Seed>,
        exterior: Option<&GraphExteriorProvider<'_>>,
        accepted_source_scale: f64,
    ) -> Result<(Option<GraphFluxCalibration>, Seed), String> {
        let time_s = state.time_s;
        let mut plan = self.equilibrium_plan.clone();
        let settings = &mut plan["settings"];
        settings["initial_only"] = json!(1);
        settings["keep_psi"] = json!(1);
        let last = current.len() - 1;
        let inputs = &mut plan["inputs"];
        inputs["pulse"] = json!({
            "fylite:time": [time_s], "fylite:ip": [current[last]],
            "fylite:channel_aturns": current[..self.active_channels],
            "fylite:passive_current": current[self.active_channels..last],
        });
        if seed.is_none() && self.handoff_seed.as_ref().is_some_and(|start| start.time_s != time_s) {
            return Err("tail magnetic handoff seed differs from the accepted clock".into());
        }
        if let Some(seed) = seed.or(self.handoff_seed.as_ref()) {
            if seed.time_s > time_s {
                return Err("tail magnetic seed differs from its accepted clock".into());
            }
            inputs["flux_calibration_seed"] = json!({
                "basis_id": seed.basis_id, "psi_wb": seed.psi_wb, "boundary_kind": seed.boundary_kind,
            });
        }
        if let Some(mesh) = &self.material_geometry {
            let (rho, b_ref_t) = state
                .tail_material_labels()
                .ok_or("missing graph material flux labels")?;
            inputs["flux_material_mesh"] = json!({
                "rho_normalized": rho, "b_ref_t": b_ref_t, "f_edge_t_m": mesh.f_edge_t_m,
                "psi_bins": mesh.psi_bins,
            });
            if mesh.electrical_probe_dt_s.is_some() {
                inputs["flux_material_mesh"]["electrical"] = json!(1);
            }
        }
        let node = crate::json::parse(&plan.to_string()).map_err(|error| error.to_string())?;
        let doc = Doc::from_val(&node);
        let outcome = case::run_doc("code/evolve_free_boundary", &doc)
            .map_err(|error| format!("tail flux equilibrium at {time_s} s: {}", error.message))?;
        let native_ip = outcome.fields.iter().find(|field| field.path == "ip")
            .and_then(|field| field.data.first()).copied().ok_or("missing native signed plasma current")?;
        let input_ip = current[last];
        if !native_ip.is_finite()
            || (native_ip - input_ip).abs() > 128. * f64::EPSILON * native_ip.abs().max(input_ip.abs())
        {
            return Err("native tail equilibrium did not reproduce the accepted signed plasma current".into());
        }
        let calibration = if self.calibrates() {
            let value = &outcome
                .document_fields
                .iter()
                .find(|field| field.path == "flux_calibration")
                .ok_or("native tail equilibrium did not return its calibration")?
                .value;
            let text = |key| {
                value
                    .get(key)
                    .and_then(|v| v.as_str())
                    .ok_or("invalid flux calibration text")
            };
            let scalar = |key| {
                value
                    .get(key)
                    .and_then(|v| v.as_f64())
                    .ok_or("invalid flux calibration scalar")
            };
            let row = |key| {
                value
                    .get(key)
                    .and_then(|v| v.as_f64s())
                    .ok_or("invalid flux calibration row")
            };
            let calibration = GraphFluxCalibration {
                basis_id: text("basis_id")?.into(),
                time_s: scalar("time_s")?,
                reference_current_a: row("reference_current_a")?.to_vec(),
                reference_flux_wb: row("reference_flux_wb")?.to_vec(),
                response_wb_per_a: row("response_wb_per_a")?.to_vec(),
            };
            if calibration.basis_id != basis || calibration.time_s != time_s {
                return Err(
                    "native tail equilibrium differs from the declared circuit basis or clock"
                        .into(),
                );
            }
            Some(calibration)
        } else {
            None
        };
        let &[kind] = outcome
            .fields
            .iter()
            .find(|field| field.path == "bnd_kind")
            .ok_or("native tail equilibrium did not return its boundary kind")?
            .data
            .as_slice()
        else {
            return Err("native tail equilibrium needs one accepted boundary kind".into());
        };
        let psi_wb = outcome
            .fields
            .into_iter()
            .find(|field| field.path == "psi")
            .ok_or("native tail equilibrium did not return a warm-start field")?
            .data;
        let material_transfer = if let Some(request) = &self.material_geometry {
            let value = &outcome
                .document_fields
                .iter()
                .find(|field| field.path == "flux_material_mesh")
                .ok_or("native tail equilibrium did not return a material mesh")?
                .value;
            let mesh = GraphFluxMesh::from_native_value(value)?;
            if mesh.basis_id != basis {
                return Err("native material mesh differs from the accepted circuit basis".into());
            }
            let mut transfer = state.prepare_material_geometry(mesh, exterior)?;
            if let Some(dt) = request.electrical_probe_dt_s {
                state.probe_material_geometry_current(&mut transfer, accepted_source_scale, dt)?;
            }
            Some(transfer)
        } else {
            None
        };
        let seed = Seed {
            basis_id: basis.into(),
            time_s,
            boundary_kind: kind as i32,
            psi_wb,
            material_transfer,
            reference_current_a: if calibration.is_none() {
                current.to_vec()
            } else {
                Vec::new()
            },
        };
        Ok((calibration, seed))
    }
}

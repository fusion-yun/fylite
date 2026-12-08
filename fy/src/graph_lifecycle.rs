//! Host-owned snapshots for the native burnthrough, 1.5D graph, and prescribed resistive tail.
use crate::pulse_snapshot::{Cadence, Identity};
use fy_kernel::{
    burnthrough::BurnthroughConfig,
    case::{
        run_graph_transport_from_burnthrough_controlled, GraphBurnthroughControl,
        GraphCurrentShutdown, GraphExpansion, GraphExteriorHistory, GraphExteriorProvider,
        GraphLowCurrentState, GraphPulseCheckpoint, GraphTailCircuit, GraphTailNetwork, GraphTailThermal,
        GraphTerminalReceiver, GraphTransportConfig,
    },
    coupling::events,
};
use serde_json::{json, Value};
use std::{fs, io, path::Path, time::{Duration, Instant}};

mod flux_equilibrium;

pub(crate) const PORT: &str = "graph_lifecycle";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentPlan {
    startup: BurnthroughConfig,
    graph: GraphTransportConfig,
    heating_onset_s: f64,
    shutdown: GraphCurrentShutdown,
    #[serde(default)]
    exterior_history: Vec<GraphExteriorHistory>,
    tail_step_s: f64,
    tail_end_s: f64,
    ramp_to_zero_s: f64,
    cutoff_a: f64,
    #[serde(default)]
    ohmic_heating: bool,
    #[serde(default)]
    bremsstrahlung: bool,
    electron_heat_transport: Option<ElectronHeatTransport>,
    series_circuit: Option<GraphTailCircuit>,
    coupled_circuit: Option<GraphTailNetwork>,
    tail_flux_recalibration: Option<flux_equilibrium::Config>,
    thermal_receiver: String,
    fast_receiver: Option<String>,
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct ElectronHeatTransport {
    diffusivity_m2_s: f64,
    edge_temperature_ev: f64,
}

#[derive(Clone, Copy, Default)]
struct TailOptions<'a> {
    bremsstrahlung: bool,
    electron_heat_transport: Option<ElectronHeatTransport>,
    series_circuit: Option<GraphTailCircuit>,
    coupled_circuit: Option<&'a GraphTailNetwork>,
    tail_flux_recalibration: Option<&'a flux_equilibrium::Config>,
}

pub(crate) fn run_bound(
    inputs: &[crate::case::Resolved], directory: &Path, kernel_sha256: &str,
    interval: Duration, resume: Option<&Path>,
) -> Result<(crate::case::Outcome, crate::kernel::RawOutcome), crate::kernel::KernelError> {
    let fail = |message| crate::kernel::KernelError { code: -3, message };
    let input = match inputs {
        [input] if input.port == PORT && input.docs.len() == 1 && !input.open => &input.docs[0],
        _ => return Err(fail("code/graph_lifecycle requires one resolved graph_lifecycle document".into())),
    };
    let doc: DocumentPlan = serde_json::from_str(&crate::json::to_string(input, false))
        .map_err(|error| fail(format!("inputs/graph_lifecycle: {error}")))?;
    if doc.exterior_history.iter().any(|row| !row.time_s.is_finite())
        || doc.exterior_history.windows(2).any(|rows| rows[0].time_s >= rows[1].time_s)
    {
        return Err(fail("inputs/graph_lifecycle/exterior_history must have increasing phase clocks".into()));
    }
    let exterior_json = serde_json::to_vec(&doc.exterior_history)
        .map_err(|error| fail(error.to_string()))?;
    let exterior_id = crate::checksum::sha256_hex(&exterior_json);
    let exterior = |request: GraphExpansion| {
        doc.exterior_history.iter().find(|row| row.time_s == request.time_s).cloned()
            .ok_or_else(|| format!("missing exterior history at {} s", request.time_s))
    };
    let plan = Plan {
        startup: &doc.startup, graph: &doc.graph, heating_onset_s: doc.heating_onset_s,
        shutdown: doc.shutdown,
        exterior: (!doc.exterior_history.is_empty())
            .then_some((exterior_id.as_str(), &exterior as &GraphExteriorProvider<'_>)),
        tail_step_s: doc.tail_step_s, tail_end_s: doc.tail_end_s, ramp_to_zero_s: doc.ramp_to_zero_s,
        cutoff_a: doc.cutoff_a, thermal_receiver: &doc.thermal_receiver,
        ohmic_heating: doc.ohmic_heating,
        fast_receiver: doc.fast_receiver.as_deref(),
    };
    let options = TailOptions {
        bremsstrahlung: doc.bremsstrahlung,
        electron_heat_transport: doc.electron_heat_transport,
        series_circuit: doc.series_circuit,
        coupled_circuit: doc.coupled_circuit.as_ref(),
        tail_flux_recalibration: doc.tail_flux_recalibration.as_ref(),
    };
    let receiver = run_with_tail_options(&plan, directory, kernel_sha256, interval, resume, options, |phase, time| {
        use io::Write;
        let _ = writeln!(io::stderr().lock(), "Graph lifecycle snapshot saved: phase={phase:?}, time_s={time}");
        Ok(())
    }).map_err(|error| fail(error.to_string()))?;
    let receipt = receiver.committed().ok_or_else(|| fail("missing terminal material receipt".into()))?;
    let mut document = json!({
        "fylite:pulse_completion": {
            "reason": "terminal_material_transfer",
            "accepted_end_s": receipt.time_s,
            "scheduled_end_s": doc.tail_end_s,
        },
        "fylite:terminal_material": receipt,
        "fylite:tail_ohmic_heating": doc.ohmic_heating,
    });
    if doc.bremsstrahlung {
        document["fylite:tail_bremsstrahlung"] = json!(true);
    }
    if let Some(transport) = doc.electron_heat_transport {
        document["fylite:tail_electron_heat_transport"] = json!(transport);
    }
    if let Some(circuit) = doc.series_circuit {
        document["fylite:tail_series_circuit"] = json!(circuit);
    }
    if let Some(network) = &doc.coupled_circuit {
        document["fylite:tail_coupled_circuit"] = json!(network);
    }
    let record = crate::json::parse(&document.to_string()).map_err(|error| fail(error.to_string()))?;
    Ok((
        crate::case::Outcome {
            code: "code/graph_lifecycle".into(), record: Some(record),
            facts: vec![
                ("accepted_end_s".into(), "s".into(), receipt.time_s),
                ("terminal_absolute_current_a".into(), "A".into(), receipt.thermal.current.absolute_a),
            ],
            notes: vec!["Pure-deuterium fixed-geometry resistive tail with terminal material transfer.".into()],
            ..Default::default()
        },
        crate::kernel::RawOutcome { manifest: String::new(), data: Vec::new() },
    ))
}

pub struct Plan<'a> {
    pub startup: &'a BurnthroughConfig,
    pub graph: &'a GraphTransportConfig,
    pub heating_onset_s: f64,
    pub shutdown: GraphCurrentShutdown,
    /// The resolved history identity must cover all responses of its provider.
    pub exterior: Option<(&'a str, &'a GraphExteriorProvider<'a>)>,
    pub tail_step_s: f64,
    pub tail_end_s: f64,
    pub ramp_to_zero_s: f64,
    pub cutoff_a: f64,
    pub ohmic_heating: bool,
    pub thermal_receiver: &'a str,
    pub fast_receiver: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Graph,
    Tail,
    Terminal,
}

fn invalid(error: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.into())
}

impl Plan<'_> {
    fn identity(&self, options: TailOptions<'_>) -> io::Result<Value> {
        if let Some(network) = options.coupled_circuit {
            if options.series_circuit.is_some() {
                return Err(invalid("tail electrical boundary has two circuit owners"));
            }
            network.validate().map_err(invalid)?;
        }
        if let Some(configuration) = options.tail_flux_recalibration {
            configuration.validate(options.coupled_circuit).map_err(invalid)?;
        }
        if options.series_circuit.is_some_and(|model| !model.is_valid()) {
            return Err(invalid("invalid graph tail series circuit coefficients"));
        }
        if options.bremsstrahlung && !self.ohmic_heating {
            return Err(invalid("graph tail bremsstrahlung requires Ohmic heating feedback"));
        }
        if options.electron_heat_transport.is_some_and(|transport| {
            !options.bremsstrahlung || !transport.diffusivity_m2_s.is_finite()
                || transport.diffusivity_m2_s <= 0. || !transport.edge_temperature_ev.is_finite()
                || transport.edge_temperature_ev < 0.
        }) {
            return Err(invalid("graph tail electron heat transport requires bremsstrahlung and valid boundary coefficients"));
        }
        if !self.tail_step_s.is_finite() || self.tail_step_s <= 0.
            || !self.tail_end_s.is_finite() || self.tail_end_s <= self.shutdown.start_s
            || !self.ramp_to_zero_s.is_finite() || self.ramp_to_zero_s <= 0.
            || self.exterior.is_some_and(|(id, _)| id.trim().is_empty())
        {
            return Err(invalid("invalid graph tail plan or exterior history identity"));
        }
        let mut value = json!({
            "kind": "graph_lifecycle",
            "startup": self.startup, "graph": self.graph,
            "heating_onset_s": self.heating_onset_s, "shutdown": self.shutdown,
            "exterior_history": self.exterior.map(|(id, _)| id),
            "tail_step_s": self.tail_step_s, "tail_end_s": self.tail_end_s,
            "ramp_to_zero_s": self.ramp_to_zero_s, "cutoff_a": self.cutoff_a,
            "ohmic_heating": self.ohmic_heating,
            "thermal_receiver": self.thermal_receiver, "fast_receiver": self.fast_receiver,
        });
        if options.bremsstrahlung {
            value["bremsstrahlung"] = json!(true);
        }
        if let Some(transport) = options.electron_heat_transport {
            value["electron_heat_transport"] = json!(transport);
        }
        if let Some(circuit) = options.series_circuit {
            value["series_circuit"] = json!(circuit);
        }
        if let Some(network) = options.coupled_circuit {
            value["coupled_circuit"] = json!(network);
        }
        if let Some(configuration) = options.tail_flux_recalibration {
            value["tail_flux_recalibration"] = json!(configuration);
        }
        Ok(value)
    }
}

/// Run one graph pulse through the material transfer event with the host's
/// atomic two-generation snapshot store. The declared tail ramps the accepted
/// voltage and full noninductive profile to zero, then holds both at zero.
/// The caller supplies the exterior history and the loaded kernel identity.
pub fn run(
    plan: &Plan<'_>, directory: &Path, kernel_sha256: &str, interval: Duration,
    resume: Option<&Path>, saved: impl FnMut(Phase, f64) -> io::Result<()>,
) -> io::Result<GraphTerminalReceiver> {
    run_with_tail_options(plan, directory, kernel_sha256, interval, resume, TailOptions::default(), saved)
}

fn run_with_tail_options(
    plan: &Plan<'_>, directory: &Path, kernel_sha256: &str, interval: Duration,
    resume: Option<&Path>, options: TailOptions<'_>, mut saved: impl FnMut(Phase, f64) -> io::Result<()>,
) -> io::Result<GraphTerminalReceiver> {
    let identity = Identity::new(&plan.identity(options)?, kernel_sha256)?;
    let mut cadence = Cadence::new(interval)?;
    let started = Instant::now();
    let flux_configuration = options.tail_flux_recalibration;
    let flux_basis = options.coupled_circuit.and_then(|network| network.basis_id.as_deref());
    let handoff_fit = options.coupled_circuit.and_then(|network| network.flux_control.as_ref()?.calibration.as_ref());
    let mut baseline = resume.map(fs::read).transpose()?;
    let window = baseline.as_deref().map(|bytes| identity.decode(bytes)).transpose()?;
    let mut receiver = GraphTerminalReceiver::new(plan.cutoff_a, plan.thermal_receiver, plan.fast_receiver)
        .map_err(invalid)?;

    let checkpoint: Option<GraphPulseCheckpoint> = match &window {
        Some(window) => {
            let phase = window["phase"].as_str();
            let expected_fields = match phase {
                Some("graph") => 3,
                Some("tail") => 5 + usize::from(flux_configuration.is_some()),
                Some("terminal") => 6 + usize::from(flux_configuration.is_some()),
                _ => return Err(invalid("invalid graph lifecycle snapshot phase")),
            };
            if window["kind"] != "graph_lifecycle"
                || window.as_object().is_none_or(|fields| fields.len() != expected_fields)
            {
                return Err(invalid("invalid graph lifecycle snapshot window"));
            }
            Some(serde_json::from_value(window["graph"].clone()).map_err(io::Error::other)?)
        }
        None => None,
    };

    let mut persist = |phase, time, window: Value| {
        identity.save_with_baseline(directory, &window, baseline.as_deref())?;
        baseline = None;
        saved(phase, time)
    };
    let from_tail = window.as_ref().is_some_and(|window| window["phase"] != "graph");
    let pulse = run_graph_transport_from_burnthrough_controlled(
        plan.graph, plan.startup, plan.heating_onset_s, checkpoint,
        GraphBurnthroughControl { exterior: plan.exterior.map(|(_, provider)| provider), shutdown: Some(plan.shutdown) },
        |state| {
            if from_tail {
                return Err(invalid("tail snapshot lacks an accepted graph handoff"));
            }
            cadence.accepted(started.elapsed(), || persist(Phase::Graph, state.time_s, json!({
                "kind": "graph_lifecycle", "phase": "graph", "graph": state,
            }))).map(|_| ())
        },
    ).map_err(invalid)?;
    let initial = pulse.low_current_state.ok_or_else(|| invalid("graph horizon reached before low-current handoff"))?;
    let transport = options.electron_heat_transport.map(|configuration| initial.heat_transport(
        configuration.diffusivity_m2_s, configuration.edge_temperature_ev,
    )).transpose().map_err(invalid)?;
    if initial.time_s > plan.tail_end_s {
        return Err(invalid("graph tail horizon precedes its handoff"));
    }
    let make_tail = |phase: &str, state: &GraphLowCurrentState, ledger: &[f64; 5],
                     seed: Option<&flux_equilibrium::Seed>| {
        let mut value = json!({
            "kind": "graph_lifecycle", "phase": phase, "graph": pulse.checkpoint, "tail": state,
            "ledger": ledger,
        });
        if let Some(seed) = seed {
            value["flux_equilibrium"] = json!(seed);
        }
        value
    };
    let mut state = initial.clone();
    let mut flux_seed: Option<flux_equilibrium::Seed> = None;
    // Initial energy, final energy, integrated work, largest power and row defects.
    let mut ledger = [0_f64; 5];
    if from_tail {
        let window = window.as_ref().expect("restored tail has a window");
        state = serde_json::from_value(window["tail"].clone()).map_err(io::Error::other)?;
        state.validate_restored_tail(&initial).map_err(invalid)?;
        state.validate_tail_circuit(&initial, options.series_circuit).map_err(invalid)?;
        state.validate_tail_network(&initial, options.coupled_circuit).map_err(invalid)?;
        if let Some(configuration) = flux_configuration {
            let seed: flux_equilibrium::Seed = serde_json::from_value(window["flux_equilibrium"].clone())
                .map_err(io::Error::other)?;
            let bound = if let Some(fit) = state.tail_flux_calibration().or(handoff_fit) {
                seed.belongs_to(fit)
            } else {
                flux_basis.zip(options.coupled_circuit).is_some_and(|(basis, network)| {
                    seed.material_anchor(basis, network.resistance_ohm.len(), state.time_s, state.tail_network_currents_a())
                })
            };
            if !bound || !configuration.matches_material_request(&seed) {
                return Err(invalid("restored magnetic seed differs from the active flux calibration"));
            }
            flux_seed = Some(seed);
        } else if state.tail_flux_calibration().is_some() {
            return Err(invalid("restored flux update has no declared native equilibrium owner"));
        }
        ledger = serde_json::from_value(window["ledger"].clone()).map_err(io::Error::other)?;
        if state.time_s > plan.tail_end_s || !closed_tail_ledger(&ledger)
            || (!plan.ohmic_heating && state.deposited_ohmic_j() != 0.)
            || (!options.bremsstrahlung && state.radiated_bremsstrahlung_j() != 0.)
            || (transport.is_none() && state.conducted_heat_j() != 0.)
            || (state.time_s == initial.time_s && ledger != [0.; 5])
            || (state.time_s > initial.time_s && ledger[0] <= 0.)
        {
            return Err(invalid("invalid graph lifecycle tail clock or ledger"));
        }
        if window["phase"] == "terminal" {
            let bytes = window["receiver"].as_str().ok_or_else(|| invalid("missing terminal receiver"))?;
            receiver.restore(bytes.as_bytes(), &state).map_err(invalid)?;
            if receiver.committed().is_none() {
                return Err(invalid("terminal snapshot has no committed transfer"));
            }
            persist(Phase::Terminal, state.time_s, window.clone())?;
            return Ok(receiver);
        }
    } else {
        if let (Some(configuration), Some(network), Some(basis)) = (flux_configuration, options.coupled_circuit, flux_basis) {
            let mut currents = network.initial_external_current_a.clone();
            currents.push(initial.current_inventory().map_err(io::Error::other)?.net_a);
            let (fit, seed) = configuration.solve(&initial, &currents, basis, None,
                plan.exterior.map(|(_, provider)| provider), 1.)
                .map_err(invalid)?;
            if fit.as_ref() != handoff_fit {
                return Err(invalid("native tail equilibrium does not reproduce the declared handoff calibration"));
            }
            flux_seed = Some(seed);
        }
        persist(Phase::Tail, state.time_s, make_tail("tail", &state, &ledger, flux_seed.as_ref()))?;
    }

    let source = initial.handoff_noninductive_a_m2().map_err(invalid)?;
    let initial_voltage = initial.handoff_voltage_v().map_err(invalid)?;
    let current = initial.current_inventory().map_err(io::Error::other)?.net_a;
    let resistance = options.coupled_circuit.map(GraphTailNetwork::plasma_resistance_ohm)
        .or(options.series_circuit.map(|circuit| circuit.resistance_ohm));
    let initial_source_voltage = resistance.map_or(initial_voltage, |r| initial_voltage + r * current);
    let ramp_end = initial.time_s + plan.ramp_to_zero_s;
    if !ramp_end.is_finite() || ramp_end <= initial.time_s {
        return Err(invalid("unrepresentable graph tail ramp"));
    }
    let scale_at = |time: f64| ((ramp_end - time) / plan.ramp_to_zero_s).clamp(0., 1.);
    let thermal = if let Some(transport) = &transport {
        GraphTailThermal::Conductive(transport)
    } else if options.bremsstrahlung {
        GraphTailThermal::OhmicAndBremsstrahlung
    } else if plan.ohmic_heating {
        GraphTailThermal::Ohmic
    } else {
        GraphTailThermal::Frozen
    };
    let advance = |old: &GraphLowCurrentState, dt| {
        let factor = 0.5 * (scale_at(old.time_s) + scale_at(old.time_s + dt));
        let mean: Vec<_> = source.iter().map(|j| factor * j).collect();
        if let Some(network) = options.coupled_circuit {
            old.advance_resistive_with_network(dt, factor * initial_source_voltage, factor, &mean, thermal, network)
        } else if let Some(circuit) = options.series_circuit {
            old.advance_resistive_with_circuit(dt, factor * initial_source_voltage, &mean, thermal, circuit)
        } else if let Some(transport) = &transport {
            old.advance_resistive_with_heat_transport(dt, factor * initial_voltage, &mean, transport)
        } else if options.bremsstrahlung {
            old.advance_resistive_with_bremsstrahlung(dt, factor * initial_voltage, &mean)
        } else if plan.ohmic_heating {
            old.advance_resistive_with_ohmic_heating(dt, factor * initial_voltage, &mean)
        } else {
            old.advance_resistive_with_source(dt, factor * initial_voltage, &mean)
        }
    };
    if state.current_inventory().map_err(io::Error::other)?.absolute_a <= plan.cutoff_a {
        state.validate_restored_tail(&initial).map_err(invalid)?;
        return commit_terminal(receiver, &state, make_tail("terminal", &state, &ledger, flux_seed.as_ref()), persist);
    }
    while state.time_s < plan.tail_end_s {
        let cap = if state.time_s < ramp_end { ramp_end.min(plan.tail_end_s) } else { plan.tail_end_s };
        let dt = if resistance.is_some() {
            let origin = if state.time_s < ramp_end { initial.time_s } else { ramp_end };
            series_step_s(state.time_s, origin, cap, plan.tail_step_s)
        } else {
            plan.tail_step_s.min(cap - state.time_s)
        };
        let (mut next, mut work) = advance(&state, dt).map_err(invalid)?;
        let reached = next.current_inventory().map_err(io::Error::other)?.absolute_a <= plan.cutoff_a;
        let accepted_dt = if reached {
            let (located, upper_work) = state.locate_resistive_cutoff_with(dt, plan.cutoff_a,
                events::Options { absolute_time_tolerance: plan.graph.event_tol_s,
                    relative_time_tolerance: 0., maximum_evaluations: 48 }, advance)
                .map_err(|err| invalid(err.to_string()))?;
            next = located.after;
            work = upper_work;
            located.after_time - state.time_s
        } else {
            dt
        };
        if !reached {
            if let (Some(configuration), Some(basis), Some(seed), Some(currents)) = (
                flux_configuration, flux_basis, flux_seed.as_ref(), next.tail_network_currents_a(),
            ) {
                let active = state.tail_flux_calibration().or(handoff_fit);
                if configuration.needs_refresh(currents, active, seed) {
                    let update = configuration.solve(&next, currents, basis, Some(seed),
                        plan.exterior.map(|(_, provider)| provider),
                        0.5 * (scale_at(state.time_s) + scale_at(next.time_s)))
                        .and_then(|(fit, seed)| {
                            if let Some(fit) = fit {
                                next.refresh_tail_flux(fit, accepted_dt)?;
                            }
                            Ok(seed)
                        });
                    match update {
                        Ok(seed) => {
                            if configuration
                                .material_geometry
                                .as_ref()
                                .is_some_and(|mesh| mesh.install_accepted_geometry)
                            {
                                if let Some(transfer) = seed.material_transfer.clone() {
                                    let scale = 0.5 * (scale_at(state.time_s) + scale_at(next.time_s));
                                    let receipt = next
                                        .install_accepted_material_geometry(transfer, scale)
                                        .map_err(invalid)?;
                                    ledger[2] += receipt.mapped_energy_j - receipt.prior_energy_j;
                                    if ledger[0] == 0. {
                                        ledger[0] = receipt.prior_energy_j;
                                    }
                                }
                            }
                            flux_seed = Some(seed);
                        }
                        Err(error) => {
                            persist(Phase::Tail, state.time_s, make_tail("tail", &state, &ledger, flux_seed.as_ref()))?;
                            return Err(invalid(error));
                        }
                    }
                }
            }
        }
        let nodal = work.nodal;
        if ledger[0] == 0. {
            ledger[0] = nodal.poloidal_energy_j[0];
        }
        ledger[1] = nodal.poloidal_energy_j[1];
        ledger[2] += accepted_dt * (work.boundary_supply_w - nodal.backward_euler_loss_w
            - nodal.ohmic_w - nodal.noninductive_w - nodal.f_gradient_w
            - work.outer_cell_ohmic_w - work.outer_cell_noninductive_w - work.outer_cell_f_gradient_w);
        ledger[3] = ledger[3].max(work.relative_power_defect).max(nodal.relative_power_defect);
        ledger[4] = ledger[4].max(nodal.relative_row_defect);
        if !closed_tail_ledger(&ledger) {
            return Err(invalid("graph tail cumulative magnetic balance exceeded its gate"));
        }
        state = next;
        if reached {
            state.validate_restored_tail(&initial).map_err(invalid)?;
            return commit_terminal(receiver, &state, make_tail("terminal", &state, &ledger, flux_seed.as_ref()), persist);
        }
        cadence.accepted(started.elapsed(), || persist(
            Phase::Tail, state.time_s, make_tail("tail", &state, &ledger, flux_seed.as_ref()),
        ))?;
    }
    persist(Phase::Tail, state.time_s, make_tail("tail", &state, &ledger, flux_seed.as_ref()))?;
    Err(invalid("graph tail horizon reached before the declared material cutoff"))
}

fn series_step_s(current_s: f64, origin_s: f64, cap_s: f64, nominal_s: f64) -> f64 {
    // Rebuild the absolute time grid after a restart. Repeated addition can
    // leave a roundoff-sized step at the ramp knot, making L/dt singular to
    // working precision. The declared boundary time always takes precedence.
    let index = ((current_s - origin_s) / nominal_s).round() + 1.;
    let end = index.mul_add(nominal_s, origin_s).min(cap_s);
    if cap_s - end <= f64::EPSILON * cap_s.abs() {
        cap_s - current_s
    } else {
        end - current_s
    }
}

#[test]
fn series_ramp_grid_lands_without_a_roundoff_step() {
    let origin = 0.3021570718252218;
    let cap = origin + 0.01;
    let nominal = 0.000125;
    let mut time = origin;
    for _ in 0..80 {
        let dt = series_step_s(time, origin, cap, nominal);
        assert!((dt - nominal).abs() < 1e-15);
        time += dt;
    }
    assert_eq!(time, cap);
    // A separately declared endpoint is retained even if it nearly lies on
    // the nominal grid.
    let declared = cap + 5e-13;
    let previous = 79_f64.mul_add(nominal, origin);
    assert_eq!(previous + series_step_s(previous, origin, declared, nominal), cap);
    assert_eq!(time + series_step_s(time, origin, declared, nominal), declared);
}

fn closed_tail_ledger(ledger: &[f64; 5]) -> bool {
    ledger.iter().all(|v| v.is_finite()) && ledger[0] >= 0. && ledger[1] >= 0.
        && (0. ..1e-12).contains(&ledger[3]) && (0. ..1e-12).contains(&ledger[4])
        && (ledger[1] - ledger[0] - ledger[2]).abs() < 1e-12 * ledger[0].max(1.)
}

fn commit_terminal(
    mut receiver: GraphTerminalReceiver, state: &GraphLowCurrentState, mut window: Value,
    mut persist: impl FnMut(Phase, f64, Value) -> io::Result<()>,
) -> io::Result<GraphTerminalReceiver> {
    receiver.commit(state).map_err(invalid)?;
    window["receiver"] = json!(String::from_utf8(receiver.checkpoint_json().map_err(invalid)?)
        .map_err(io::Error::other)?);
    persist(Phase::Terminal, state.time_s, window)?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fy_kernel::case::{GraphExpansion, GraphExteriorHistory, InnerSolver, ProjectionKind};

    #[test]
    fn persists_and_resumes_the_whole_graph_through_terminal_credit() {
        let startup = BurnthroughConfig {
            r0: 3.,
            a: 1.,
            kappa: 1.7,
            b_tor: 4.5,
            b_stray: 1e-4,
            v_loop: 15.,
            p_prefill_pa: 1.5e-3,
            p_ec_assist_w: 1.5e6,
            impurity_fraction: 0.,
            t_end: 0.3,
            dt: 1e-4,
            ..Default::default()
        };
        let cfg = GraphTransportConfig {
            phase_current_feedback: true,
            n_cells: 16,
            t_start: 0.,
            t_stop: 0.305,
            dt_init: 0.000125,
            min_dt: 1e-8,
            max_dt: 0.001,
            time_rtol: 0.05,
            time_atol: 0.001,
            event_tol_s: 1e-9,
            solver: InnerSolver::Jfnk,
            projection: ProjectionKind::Algebraic,
            jfnk_krylov: 48,
            jfnk_tol: 1e-11,
            p_aux_low_w: 2e6,
            p_aux_high_w: 2e6,
            lh_te_threshold_ev: 14000.,
            hl_te_threshold_ev: 2000.,
            chi_core: 1.5,
            chi_barrier: 0.15,
            r0: startup.r0,
            amin: startup.a,
            lcfs_outline_m: None,
            edge_te: 1.,
            edge_ti: 1e-5,
            edge_ne: 1e17,
            v_pinch: 0.,
        };
        let exterior = |boundary: GraphExpansion| {
            let width = boundary.next_phi_lcfs_wb - boundary.prior_phi_lcfs_wb;
            let volume = 5. * width / boundary.prior_phi_lcfs_wb;
            let electrons = cfg.edge_ne * volume;
            Ok(GraphExteriorHistory {
                time_s: boundary.time_s,
                toroidal_flux_faces_wb: vec![boundary.prior_phi_lcfs_wb, boundary.next_phi_lcfs_wb],
                psi_wb: vec![boundary.prior_psi_edge_wb, boundary.prior_psi_edge_wb + 0.3 * width],
                volumes_m3: vec![volume],
                electrons: vec![electrons],
                electron_heat_j: vec![1.5 * 1.602_176_634e-19 * electrons * cfg.edge_te],
                ion_heat_j: vec![1.5 * 1.602_176_634e-19 * electrons * cfg.edge_ti],
                electrical: None,
            })
        };

        let plan = Plan {
            startup: &startup, graph: &cfg, heating_onset_s: 0.300125,
            shutdown: GraphCurrentShutdown {
                start_s: 0.301, full_voltage_s: 0.303, loop_voltage_v: -25., handoff_current_a: 250_000.,
            },
            exterior: Some(("frozen synthetic exterior v1", &exterior)),
            tail_step_s: 0.001, tail_end_s: 10., ramp_to_zero_s: 0.01, cutoff_a: 1000.,
            ohmic_heating: false,
            thermal_receiver: "thermal receiver", fast_receiver: Some("fast-energy receiver"),
        };
        let root = std::env::temp_dir().join(format!("fy-graph-lifecycle-{}", std::process::id()));
        let reference = root.join("reference");
        let resumed = root.join("resumed");
        fs::create_dir_all(&reference).unwrap();
        fs::create_dir_all(&resumed).unwrap();
        let hash = "b".repeat(64);
        let coarse = Duration::from_secs(1800);
        let end = run(&plan, &reference, &hash, coarse, None, |_, _| Ok(())).unwrap();
        let current = "pulse-snapshot.json";
        let previous = "pulse-snapshot.previous.json";
        let expected = fs::read(reference.join(current)).unwrap();
        let backup = fs::read(reference.join(previous)).unwrap();
        assert_ne!(expected, backup);

        let interrupted = run(&plan, &resumed, &hash, Duration::from_nanos(1), None, |phase, time| {
            if phase == Phase::Tail && time > 0.36 {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "test interruption"));
            }
            Ok(())
        });
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
        let identity = Identity::new(&plan.identity(TailOptions::default()).unwrap(), &hash).unwrap();
        let tail = identity.load(&resumed.join(current)).unwrap();
        assert_eq!(tail["phase"], "tail");
        assert!(tail["tail"]["time_s"].as_f64().unwrap() > 0.36);
        assert!(!tail["receiver"].is_string());
        let earlier = identity.load(&resumed.join(previous)).unwrap();
        assert_eq!(earlier["phase"], "tail");
        assert!(earlier["tail"]["time_s"].as_f64().unwrap() < tail["tail"]["time_s"].as_f64().unwrap());
        fs::write(resumed.join(current), b"interrupted publication").unwrap();
        let recovered = run(&plan, &resumed, &hash, coarse, Some(&resumed.join(previous)), |_, _| Ok(())).unwrap();
        assert_eq!(recovered.committed(), end.committed());
        assert_eq!(fs::read(resumed.join(current)).unwrap(), expected);

        let reused = run(&plan, &resumed, &hash, coarse, Some(&resumed.join(current)), |phase, _| {
            assert_eq!(phase, Phase::Terminal);
            Ok(())
        }).unwrap();
        assert_eq!(reused.committed(), end.committed());
        assert_eq!(fs::read(resumed.join(current)).unwrap(), expected);
        let changed = Plan { tail_step_s: 0.0005, ..plan };
        assert!(run(&changed, &resumed, &hash, coarse, Some(&resumed.join(current)), |_, _| Ok(()))
            .unwrap_err().to_string().contains("input plan SHA-256"));
        let done = identity.load(&resumed.join(current)).unwrap();
        println!("whole-pulse terminal s={}, inventory clock={:?}, terminal bytes={}, interrupted s={}, backup s={}",
            end.committed().unwrap().time_s, done["ledger"],
            expected.len(), tail["tail"]["time_s"], earlier["tail"]["time_s"]);
        fs::remove_dir_all(root).unwrap();
    }
}

//! In-process and cross-process zero-copy tight coupling over `sp_doc::coupling`
//! and the 4-segment `tree::Buffers` wire representation (`sp_doc::tree`).

pub mod shm_worker;

use crate::cli::workflow::engine::{OperatorExecutor, StepContext, StepResult};
use crate::node::Map;
use std::collections::BTreeMap;
use std::sync::Arc;

pub use sp_doc::coupling::{
    self, Candidate, EquationFailure, Equations, Error, Graph, Interval, JfnkCandidate,
    JfnkOptions, JfnkReport, Location, Node as CouplingNode, Options, Port, Report, Stage,
    StateProjection, Values, View,
};
pub use sp_doc::tree::{self, decode, encode, Buffers, Doc, Malformed, Val, TREE_FORMAT};

pub type HostSolveFn =
    dyn Fn(&View<'_>, Interval) -> Result<Values, Error> + Send + Sync;
pub type HostEquationsFn =
    dyn Fn(&View<'_>, Interval) -> Result<Equations, Error> + Send + Sync;
pub type HostBranchFn = dyn Fn() -> u64 + Send + Sync;

/// Rust in-process adapter implementing `fy_kernel::coupling::Node` over zero-copy `&View<'_>`.
pub struct HostClosureNode {
    name: String,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    stage: Stage,
    eliminate: bool,
    branch_fn: Arc<HostBranchFn>,
    solve_fn: Arc<HostSolveFn>,
    equations_fn: Arc<HostEquationsFn>,
}

impl HostClosureNode {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        inputs: Vec<Port>,
        outputs: Vec<Port>,
        stage: Stage,
        eliminate: bool,
        branch_fn: Arc<HostBranchFn>,
        solve_fn: Arc<HostSolveFn>,
        equations_fn: Arc<HostEquationsFn>,
    ) -> Self {
        Self {
            name: name.into(),
            inputs,
            outputs,
            stage,
            eliminate,
            branch_fn,
            solve_fn,
            equations_fn,
        }
    }
}

impl CouplingNode for HostClosureNode {
    fn name(&self) -> &str {
        &self.name
    }

    fn inputs(&self) -> &[Port] {
        &self.inputs
    }

    fn outputs(&self) -> &[Port] {
        &self.outputs
    }

    fn branch(&self) -> u64 {
        (self.branch_fn)()
    }

    fn stage(&self) -> Stage {
        self.stage
    }

    fn eliminate(&self) -> bool {
        self.eliminate
    }

    fn solve(&self, inputs: &View<'_>, time: Interval) -> Result<Values, Error> {
        (self.solve_fn)(inputs, time)
    }

    fn equations(&self, candidate: &View<'_>, time: Interval) -> Result<Equations, Error> {
        (self.equations_fn)(candidate, time)
    }
}

/// Callback signature for an in-memory workflow operator (`inputs`, `settings` -> `StepResult`).
pub type HostWorkflowCallable =
    Arc<dyn Fn(&Map, &Map) -> Result<StepResult, String> + Send + Sync>;

/// In-memory `OperatorExecutor` allowing hosts to bind Rust/Python callables to `spo:Workflow`
/// steps with zero disk serialization.
#[derive(Default)]
pub struct HostCallableExecutor {
    callables: BTreeMap<String, HostWorkflowCallable>,
}

impl HostCallableExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &mut self,
        operator: impl Into<String>,
        handler: HostWorkflowCallable,
    ) -> &mut Self {
        self.callables.insert(operator.into(), handler);
        self
    }

    pub fn supports_operator(&self, operator: &str) -> bool {
        self.callables.contains_key(operator.trim())
    }
}

impl OperatorExecutor for HostCallableExecutor {
    fn supports(&self, operator: &str) -> bool {
        self.callables.contains_key(operator.trim())
    }

    fn operator_digest(&self, operator: &str) -> Option<Option<String>> {
        // Host in-memory closures do not share on-disk fingerprints; never stale-cache them.
        self.supports(operator).then_some(None)
    }

    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
        let handler = self
            .callables
            .get(ctx.step.operator.trim())
            .ok_or_else(|| format!("HostCallableExecutor: unregistered `{}`", ctx.step.operator))?;
        handler(ctx.inputs, &ctx.step.settings)
    }
}

struct SolveProbeNode<'a>(&'a dyn CouplingNode);

impl<'a> CouplingNode for SolveProbeNode<'a> {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn inputs(&self) -> &[Port] {
        self.0.inputs()
    }

    fn outputs(&self) -> &[Port] {
        self.0.outputs()
    }

    fn branch(&self) -> u64 {
        self.0.branch()
    }

    fn stage(&self) -> Stage {
        self.0.stage()
    }

    fn eliminate(&self) -> bool {
        self.0.eliminate()
    }

    fn solve(&self, inputs: &View<'_>, time: Interval) -> Result<Values, Error> {
        self.0.solve(inputs, time)
    }

    fn equations(&self, _candidate: &View<'_>, _time: Interval) -> Result<Equations, Error> {
        // Standalone probe bypasses coupled multi-node residual assembly while still
        // executing `solve()` inside `Graph::solve` so `&View<'_>` is constructed safely.
        Ok(Equations {
            values: vec![0.0],
            scales: vec![1.0],
            budgets: vec![1.0],
        })
    }
}

/// Verify Fixed-Old-State & reentrancy contract on any `CouplingNode` outside/before coupling.
/// Ensures identical repeated evaluations and post-perturbation re-evaluations are IEEE-754 bit-exact.
pub fn verify_fixed_old_state_contract(
    node: &dyn CouplingNode,
    inputs: &Values,
    time: Interval,
    eps: f64,
) -> Result<(), Error> {
    if !eps.is_finite() || eps <= 0.0 {
        return Err(Error::Contract(format!(
            "verify_fixed_old_state_contract: eps must be positive and finite, got {eps}"
        )));
    }
    let probe = SolveProbeNode(node);
    let prescribed: Vec<Port> = probe.inputs().to_vec();
    let probe_graph = Graph::new(vec![&probe], prescribed)?;

    let branch0 = node.branch();
    let opts = Options {
        max_sweeps: 1,
        tolerance: 1e12,
        relaxation: 1.0,
    };

    // Call 1 at baseline inputs
    let mut seed = inputs.clone();
    for p in node.outputs() {
        seed.entry(p.name.clone())
            .or_insert_with(|| vec![0.0; p.width]);
    }
    let run_once = |vals: &Values| -> Result<Values, Error> {
        let cand = probe_graph.solve(vals, time, opts)?;
        let mut out = Values::new();
        for p in node.outputs() {
            let vec = cand
                .values
                .get(&p.name)
                .ok_or_else(|| Error::Contract(format!("missing output `{}`", p.name)))?;
            if vec.len() != p.width {
                return Err(Error::Contract(format!(
                    "output `{}` width mismatch: expected {}, got {}",
                    p.name,
                    p.width,
                    vec.len()
                )));
            }
            if vec.iter().any(|x| !x.is_finite()) {
                return Err(Error::NonFinite(p.name.clone()));
            }
            out.insert(p.name.clone(), vec.clone());
        }
        Ok(out)
    };

    let out1 = run_once(&seed)?;
    let out2 = run_once(&seed)?;
    assert_outputs_bit_exact(node.name(), &out1, &out2, "repeat call")?;

    // Trial perturbation (+eps) simulating JFNK directional derivative / line search backtrack
    let mut perturbed = seed.clone();
    for p in node.inputs() {
        if let Some(vec) = perturbed.get_mut(&p.name) {
            for x in vec.iter_mut() {
                *x += eps * p.scale;
            }
        }
    }
    let _trial = run_once(&perturbed);

    // Re-evaluate at original baseline inputs -> must be bit-exact with first call
    let out3 = run_once(&seed)?;
    assert_outputs_bit_exact(node.name(), &out1, &out3, "post-perturbation reentrancy")?;

    if node.branch() != branch0 {
        return Err(Error::BranchChanged(format!(
            "{}: branch changed during fixed-old-state reentrancy probe",
            node.name()
        )));
    }
    Ok(())
}

fn assert_outputs_bit_exact(
    node_name: &str,
    expected: &Values,
    actual: &Values,
    phase: &str,
) -> Result<(), Error> {
    for (port, exp_vec) in expected {
        let act_vec = actual.get(port).ok_or_else(|| {
            Error::Contract(format!("{node_name}: missing port `{port}` on {phase}"))
        })?;
        if exp_vec.len() != act_vec.len() {
            return Err(Error::Contract(format!(
                "{node_name}: port `{port}` length drifted on {phase}"
            )));
        }
        for (idx, (a, b)) in exp_vec.iter().zip(act_vec.iter()).enumerate() {
            if a.to_bits() != b.to_bits() {
                return Err(Error::Node {
                    node: node_name.to_string(),
                    reason: format!(
                        "fixed-old-state violation on port `{port}`[{idx}] during {phase}: {a} (0x{:016x}) != {b} (0x{:016x})",
                        a.to_bits(),
                        b.to_bits()
                    ),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_port(name: &str, width: usize) -> Port {
        Port {
            name: name.to_string(),
            units: "eV".to_string(),
            domain: "core_1d:rho_tor_norm:cocos17".to_string(),
            width,
            location: Location::Cell,
            scale: 100.0,
        }
    }

    #[test]
    fn host_closure_nodes_solve_coupled_jfnk_and_pass_reentrancy_contract() {
        let n = 4usize;
        let p_te = make_port("te", n);
        let p_chi = Port {
            name: "chi".to_string(),
            units: "m^2.s^-1".to_string(),
            domain: "core_1d:rho_tor_norm:cocos17".to_string(),
            width: n,
            location: Location::Cell,
            scale: 1.0,
        };
        let p_te_old = make_port("te_old", n);
        let time = Interval { start: 0.0, dt: 0.05 };

        // Node 1 (transport): te_i = (te_old_i + dt * 2000.0) / (1.0 + dt * chi_i)
        let transport_node = HostClosureNode::new(
            "transport",
            vec![p_te_old.clone(), p_chi.clone()],
            vec![p_te.clone()],
            Stage::Transport,
            false,
            Arc::new(|| 1),
            Arc::new(move |view, t| {
                let te_old = view.get("te_old")?;
                let chi = view.get("chi")?;
                let te: Vec<f64> = te_old
                    .iter()
                    .zip(chi.iter())
                    .map(|(&to, &c)| (to + t.dt * 2000.0) / (1.0 + t.dt * c))
                    .collect();
                let mut out = Values::new();
                out.insert("te".to_string(), te);
                Ok(out)
            }),
            Arc::new(move |cand, t| {
                let te_old = cand.get("te_old")?;
                let chi = cand.get("chi")?;
                let te = cand.get("te")?;
                let values: Vec<f64> = (0..n)
                    .map(|i| te[i] * (1.0 + t.dt * chi[i]) - (te_old[i] + t.dt * 2000.0))
                    .collect();
                Ok(Equations {
                    values,
                    scales: vec![100.0; n],
                    budgets: vec![1e-10; n],
                })
            }),
        );

        // Node 2 (closure): chi_i = 0.5 + 0.25 * (te_i / 100.0)^2
        let closure_node = HostClosureNode::new(
            "turbulence_closure",
            vec![p_te.clone()],
            vec![p_chi.clone()],
            Stage::Constitutive,
            false,
            Arc::new(|| 1),
            Arc::new(move |view, _t| {
                let te = view.get("te")?;
                let chi: Vec<f64> = te
                    .iter()
                    .map(|&v| 0.5 + 0.25 * (v / 100.0).powi(2))
                    .collect();
                let mut out = Values::new();
                out.insert("chi".to_string(), chi);
                Ok(out)
            }),
            Arc::new(move |cand, _t| {
                let te = cand.get("te")?;
                let chi = cand.get("chi")?;
                let values: Vec<f64> = (0..n)
                    .map(|i| chi[i] - (0.5 + 0.25 * (te[i] / 100.0).powi(2)))
                    .collect();
                Ok(Equations {
                    values,
                    scales: vec![1.0; n],
                    budgets: vec![1e-12; n],
                })
            }),
        );

        let mut probe_in = Values::new();
        probe_in.insert("te".to_string(), vec![100.0; n]);
        verify_fixed_old_state_contract(&closure_node, &probe_in, time, 1e-7)
            .expect("pure closure node passes reentrancy check");

        let graph = Graph::new(vec![&transport_node, &closure_node], vec![p_te_old]).unwrap();
        let mut initial = Values::new();
        initial.insert("te_old".to_string(), vec![80.0, 90.0, 100.0, 110.0]);
        initial.insert("te".to_string(), vec![100.0; n]);
        initial.insert("chi".to_string(), vec![1.0; n]);

        let solved = graph
            .solve_jfnk(&initial, time, &JfnkOptions::default())
            .expect("JFNK converges");
        assert!(solved.diagnostics.max_equation_budget_ratio <= 1.0);
        assert!(solved.candidate.report.interface_defect < 1e-8);
    }

    #[test]
    fn reentrancy_guard_detects_stateful_side_effect_node() {
        let p_in = make_port("te", 2);
        let p_out = Port {
            name: "chi".to_string(),
            units: "m^2.s^-1".to_string(),
            domain: "core_1d:rho_tor_norm:cocos17".to_string(),
            width: 2,
            location: Location::Cell,
            scale: 1.0,
        };
        let call_count = Arc::new(AtomicUsize::new(0));
        let counter_clone = Arc::clone(&call_count);
        let stateful = HostClosureNode::new(
            "buggy_stateful",
            vec![p_in],
            vec![p_out],
            Stage::Constitutive,
            false,
            Arc::new(|| 1),
            Arc::new(move |view, _t| {
                let n = counter_clone.fetch_add(1, Ordering::Relaxed) as f64;
                let te = view.get("te")?;
                let mut out = Values::new();
                out.insert("chi".to_string(), te.iter().map(|&v| v + 0.01 * n).collect());
                Ok(out)
            }),
            Arc::new(|_cand, _t| {
                Ok(Equations {
                    values: vec![0.0, 0.0],
                    scales: vec![1.0, 1.0],
                    budgets: vec![1e-10, 1e-10],
                })
            }),
        );
        let mut probe = Values::new();
        probe.insert("te".to_string(), vec![100.0, 120.0]);
        let err = verify_fixed_old_state_contract(
            &stateful,
            &probe,
            Interval { start: 0.0, dt: 0.05 },
            1e-7,
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Node { ref reason, .. } if reason.contains("fixed-old-state violation")),
            "expected fixed-old-state violation, got {err:?}"
        );
    }
}

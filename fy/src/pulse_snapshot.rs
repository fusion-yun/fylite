//! Host-owned persistence for accepted pulse windows.

mod ids;

use crate::checksum::sha256_hex;
use fy_kernel::coupling::{
    fast_pulse::{Model, Pulse, State, WindowError},
    universal_pulse::audit_burnthrough_limits,
    pulse_driver::{
        reached_horizon, PulseCheckpoint, PulseDriverError, PulseDriverOptions, PulseResult,
    },
};
use fy_kernel::coupling::pulse_output::Slice;
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{atomic::{AtomicU64, Ordering}, OnceLock};
use std::time::Duration;

const KERNEL_VV_RECEIPT_JSON: &str = include_str!("../meta/benchmark/kernel-vv-receipt.json");

pub(crate) fn benchmark_trust_metadata() -> &'static Value {
    static META: OnceLock<Value> = OnceLock::new();
    META.get_or_init(|| {
        let receipt: Value = serde_json::from_str(KERNEL_VV_RECEIPT_JSON).unwrap_or(Value::Null);
        let commit = receipt
            .get("commit")
            .and_then(Value::as_str)
            .map(str::to_string);
        let dirty = receipt
            .get("dirty")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let recorded = receipt
            .get("generated_at")
            .and_then(Value::as_str)
            .map(str::to_string);
        let counts = receipt.get("counts").cloned().unwrap_or(Value::Null);
        let count_of = |k: &str| -> u64 {
            counts.get(k).and_then(Value::as_u64).unwrap_or(0)
        };
        let pass_count = count_of("PASS");
        let non_pass_count = count_of("BLOCKED") + count_of("STALE") + count_of("OPEN_DEFECT");
        json!({
            "schema": receipt.get("schema").and_then(Value::as_str).unwrap_or("fy.vv-receipt/1"),
            "kernel_commit": commit,
            "kernel_dirty": dirty,
            "recorded": recorded,
            "counts": counts,
            // Legacy compatibility fields for existing CLI/SDK readers.
            "reference_kernel_commit": commit,
            "revalidation_commit": commit,
            "revalidation_dirty": dirty,
            "revalidation_recorded": recorded,
            "revalidation_pass": pass_count,
            "revalidation_unevaluated": non_pass_count,
        })
    })
}

struct TrustBadgeInput<'a> {
    tier: &'a str,
    conserved: bool,
    max_inventory_rel: f64,
    max_flux_rel: Option<f64>,
    max_em_rel: f64,
    surrogate_domain_policy: Option<Value>,
    eped_in_domain: Option<bool>,
    contract_extrapolation: bool,
    accepted_steps: usize,
    rejected_trials: usize,
    max_equation_budget_ratio: f64,
    max_interface_defect: f64,
    terminal_reason: Option<String>,
}

fn build_trust_badge(input: TrustBadgeInput<'_>) -> Value {
    let eped_ood = input.eped_in_domain == Some(false);
    let extrapolation_flag = input.contract_extrapolation || eped_ood;
    let in_validity_domain = !extrapolation_flag;
    let status = if !input.conserved {
        "degraded"
    } else if extrapolation_flag || input.terminal_reason.is_some() {
        "caution"
    } else {
        "verified"
    };
    json!({
        "schema": "fylite.trust-badge/1",
        "tier": input.tier,
        "status": status,
        "conservation": {
            "conserved": input.conserved,
            "max_inventory_rel": input.max_inventory_rel,
            "max_flux_rel": input.max_flux_rel,
            "max_em_rel": input.max_em_rel,
        },
        "domain": {
            "in_validity_domain": in_validity_domain,
            "extrapolation_flag": extrapolation_flag,
            "surrogate_domain_policy": input.surrogate_domain_policy,
            "eped_in_domain": input.eped_in_domain,
        },
        "solver": {
            "accepted_steps": input.accepted_steps,
            "rejected_trials": input.rejected_trials,
            "max_equation_budget_ratio": input.max_equation_budget_ratio,
            "max_interface_defect": input.max_interface_defect,
            "terminal_reason": input.terminal_reason,
        },
        "benchmark": benchmark_trust_metadata().clone(),
    })
}

/// Default wall-clock interval between accepted-window snapshots.
pub(crate) const DEFAULT_INTERVAL: Duration = Duration::from_secs(1800);

/// Wall-clock scheduling evaluated only when an accepted window is available.
pub(crate) struct Cadence {
    interval: Duration,
    last_saved: Duration,
}

impl Cadence {
    pub(crate) fn new(interval: Duration) -> io::Result<Self> {
        if interval.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "snapshot interval must be positive",
            ));
        }
        Ok(Self {
            interval,
            last_saved: Duration::ZERO,
        })
    }

    pub(crate) fn accepted(
        &mut self,
        elapsed: Duration,
        save: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        if elapsed.saturating_sub(self.last_saved) < self.interval {
            return Ok(false);
        }
        save()?;
        self.last_saved = elapsed;
        Ok(true)
    }
}

/// SHA-256 of the executable that implements the native pulse kernel.
pub(crate) fn executable_fingerprint(path: &Path) -> io::Result<String> {
    use ring::digest::{Context, SHA256};
    let mut file = File::open(path)?;
    let mut digest = Context::new(&SHA256);
    let mut buffer = [0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => digest.update(&buffer[..count]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(digest
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Identity of the fully resolved input plan and loaded kernel.
pub(crate) struct Identity {
    plan_sha256: String,
    kernel_sha256: String,
}

#[derive(serde::Serialize)]
struct SnapshotPayload<'a, W> {
    version: u8,
    plan_sha256: &'a str,
    kernel_sha256: &'a str,
    window: &'a W,
}

#[derive(serde::Serialize)]
struct SnapshotEnvelope<'a> {
    sha256: String,
    payload: &'a str,
}

#[derive(serde::Serialize)]
struct NormalSnapshotWindow<'a, S> {
    kind: &'static str,
    checkpoint: &'a PulseCheckpoint<S>,
    slices: &'a [Slice],
}

impl Identity {
    pub(crate) fn new(resolved_plan: &Value, kernel_sha256: &str) -> io::Result<Self> {
        if kernel_sha256.len() != 64 || !kernel_sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("missing or invalid kernel SHA-256"));
        }
        Ok(Self {
            plan_sha256: crate::plan_ops::digest(resolved_plan),
            kernel_sha256: kernel_sha256.to_ascii_lowercase(),
        })
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> io::Result<Value> {
        let envelope: Value = serde_json::from_slice(bytes).map_err(invalid_json)?;
        let payload = envelope["payload"]
            .as_str()
            .ok_or_else(|| invalid("missing snapshot payload"))?;
        if envelope["sha256"].as_str() != Some(sha256_hex(payload.as_bytes()).as_str()) {
            return Err(invalid("snapshot payload SHA-256 mismatch"));
        }
        let mut body: Value = serde_json::from_str(payload).map_err(invalid_json)?;
        if body["version"].as_u64() != Some(1) {
            return Err(invalid("unsupported snapshot version"));
        }
        if body["plan_sha256"].as_str() != Some(&self.plan_sha256) {
            return Err(invalid("snapshot input plan SHA-256 mismatch"));
        }
        if body["kernel_sha256"].as_str() != Some(&self.kernel_sha256) {
            return Err(invalid("snapshot kernel SHA-256 mismatch"));
        }
        body.as_object_mut()
            .and_then(|body| body.remove("window"))
            .filter(Value::is_object)
            .ok_or_else(|| invalid("missing accepted snapshot window"))
    }

    /// Read the explicitly selected generation and validate it before use.
    pub(crate) fn load(&self, path: &Path) -> io::Result<Value> {
        self.decode(&fs::read(path)?)
    }

    /// Load native physics histories together with their accepted IDS slices.
    #[cfg(test)]
    pub(crate) fn load_fast(
        &self,
        path: &Path,
    ) -> io::Result<(PulseCheckpoint<State>, Vec<Slice>)> {
        self.decode_fast(&fs::read(path)?)
    }

    fn decode_fast(&self, bytes: &[u8]) -> io::Result<(PulseCheckpoint<State>, Vec<Slice>)> {
        let mut window = self.decode(bytes)?;
        let fields = window
            .as_object_mut()
            .ok_or_else(|| invalid("invalid Fast snapshot body"))?;
        let checkpoint = serde_json::from_value(
            fields
                .remove("checkpoint")
                .ok_or_else(|| invalid("missing Fast checkpoint"))?,
        )
        .map_err(invalid_json)?;
        let slices: Vec<Slice> = serde_json::from_value(
            fields
                .remove("output_slices")
                .ok_or_else(|| invalid("missing Fast output history"))?,
        )
        .map_err(invalid_json)?;
        if !fields.is_empty() {
            return Err(invalid("unknown Fast snapshot field"));
        }
        check_output_history(&checkpoint, &slices)?;
        Ok((checkpoint, slices))
    }

    /// Persist native physical, adaptive and output histories atomically.
    #[cfg(test)]
    pub(crate) fn save_fast(
        &self,
        dir: &Path,
        checkpoint: &PulseCheckpoint<State>,
        slices: &[Slice],
    ) -> io::Result<()> {
        self.save_fast_after_resume(dir, checkpoint, slices, None)
    }

    fn save_fast_after_resume(
        &self,
        dir: &Path,
        checkpoint: &PulseCheckpoint<State>,
        slices: &[Slice],
        resumed_bytes: Option<&[u8]>,
    ) -> io::Result<()> {
        check_output_history(checkpoint, slices)?;
        let checkpoint = serde_json::to_value(checkpoint).map_err(invalid_json)?;
        let slices = serde_json::to_value(slices).map_err(invalid_json)?;
        self.save_with_baseline(
            dir,
            &json!({"checkpoint": checkpoint, "output_slices": slices}),
            resumed_bytes,
        )
    }

    /// Publish a window while retaining the preceding verified generation.
    /// A single pulse writer owns the snapshot directory for its run.
    #[cfg(test)]
    pub(crate) fn save(&self, dir: &Path, window: &Value) -> io::Result<()> {
        self.save_with_baseline(dir, window, None)
    }

    pub(crate) fn save_with_baseline(
        &self,
        dir: &Path,
        window: &Value,
        resumed: Option<&[u8]>,
    ) -> io::Result<()> {
        if !window.is_object() {
            return Err(invalid("accepted snapshot window must be an object"));
        }
        self.save_serialized_window(dir, window, resumed)
    }

    fn encode_window(&self, window: &impl serde::Serialize) -> io::Result<Vec<u8>> {
        let payload = serde_json::to_string(&SnapshotPayload {
            version: 1,
            plan_sha256: &self.plan_sha256,
            kernel_sha256: &self.kernel_sha256,
            window,
        })
        .map_err(io::Error::other)?;
        serde_json::to_vec(&SnapshotEnvelope {
            sha256: sha256_hex(payload.as_bytes()),
            payload: &payload,
        })
        .map_err(io::Error::other)
    }

    fn save_serialized_window(
        &self,
        dir: &Path,
        window: &impl serde::Serialize,
        resumed: Option<&[u8]>,
    ) -> io::Result<()> {
        let current = dir.join("pulse-snapshot.json");
        let backup = dir.join("pulse-snapshot.previous.json");
        let bytes = self.encode_window(window)?;

        let previous = fs::read(&current);
        if let Some(resumed) = resumed {
            self.decode(resumed)?;
            match previous {
                Ok(ref current_bytes) if current_bytes == resumed => {
                    if current_bytes == &bytes {
                        return Ok(());
                    }
                }
                Ok(_) => {
                    // Replace a damaged/newer current only when the selected
                    // continuation is a verified generation here.
                    let selected = fs::read(&backup)?;
                    if selected != resumed {
                        return Err(invalid(
                            "resume snapshot differs from record directory generations",
                        ));
                    }
                }
                Err(ref err) if err.kind() == io::ErrorKind::NotFound => {
                    if backup.try_exists()? && fs::read(&backup)? != resumed {
                        return Err(invalid(
                            "resume snapshot differs from record directory backup",
                        ));
                    }
                }
                Err(err) => return Err(err),
            }
            atomic_replace(&backup, resumed)?;
        } else {
            match previous {
                Ok(previous) if previous == bytes => return Ok(()),
                Ok(previous) => {
                    self.decode(&previous)?;
                    atomic_replace(&backup, &previous)?;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    if !backup.try_exists()? {
                        atomic_replace(&backup, &bytes)?;
                    } else {
                        self.load(&backup)?;
                    }
                }
                Err(err) => return Err(err),
            }
        }
        atomic_replace(&current, &bytes)
    }
}

/// Bind host persistence to the native accepted-window callback.
pub(crate) struct FastRunSnapshots<'a> {
    pub(crate) identity: &'a Identity,
    pub(crate) directory: &'a Path,
    pub(crate) resume: Option<&'a Path>,
    pub(crate) interval: Duration,
}

impl FastRunSnapshots<'_> {
    /// Run the fixed Miller model with its own same-clock IDS observations.
    pub(crate) fn run_miller(
        &self,
        pulse: &Pulse<'_, fy_kernel::coupling::fast_miller_model::Model<'_>>,
        options: PulseDriverOptions,
        initial: impl FnOnce() -> Result<State, WindowError>,
        record_id: &str,
    ) -> Result<(PulseResult<State>, Value), PulseDriverError<WindowError>> {
        let (result, slices) = self.run(pulse, options, initial, |state| {
            pulse
                .model
                .output_slice(state, pulse.schedule)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, format!("{err:?}")))
        })?;
        let outputs =
            fy_kernel::coupling::pulse_output::assemble(record_id, slices).map_err(|err| {
                PulseDriverError::Checkpoint(io::Error::new(io::ErrorKind::InvalidData, err))
            })?;
        Ok((result, outputs))
    }

    pub(crate) fn run<M: Model>(
        &self,
        pulse: &Pulse<'_, M>,
        options: PulseDriverOptions,
        initial: impl FnOnce() -> Result<State, WindowError>,
        mut observe: impl FnMut(&State) -> io::Result<Slice>,
    ) -> Result<(PulseResult<State>, Vec<Slice>), PulseDriverError<WindowError>> {
        let mut cadence = Cadence::new(self.interval).map_err(PulseDriverError::Checkpoint)?;
        let snapshot_error = |path: &Path, err: io::Error| {
            PulseDriverError::Checkpoint(io::Error::new(
                err.kind(),
                format!("--resume {}: {err}", path.display()),
            ))
        };
        let mut resumed_bytes = self
            .resume
            .map(|path| fs::read(path).map_err(|err| snapshot_error(path, err)))
            .transpose()?;
        let (checkpoint, mut slices) = match self.resume.zip(resumed_bytes.as_deref()) {
            Some((path, bytes)) => self
                .identity
                .decode_fast(bytes)
                .map_err(|err| snapshot_error(path, err))?,
            None => {
                let state = initial().map_err(PulseDriverError::Acceptance)?;
                let slice = observe(&state).map_err(PulseDriverError::Checkpoint)?;
                let checkpoint = PulseCheckpoint::initial(state, &options);
                check_output_history(&checkpoint, std::slice::from_ref(&slice))
                    .map_err(PulseDriverError::Checkpoint)?;
                (checkpoint, vec![slice])
            }
        };
        fs::create_dir_all(self.directory).map_err(PulseDriverError::Checkpoint)?;
        let started = std::time::Instant::now();
        let end_s = options.t_end;
        let restored_steps = checkpoint.accepted.steps.len();
        if resumed_bytes.is_some() {
            report_snapshot_boundary("restored", checkpoint.time_s, restored_steps);
        }
        let result = pulse.run(options, checkpoint, |accepted| {
            let slice = observe(&accepted.accepted.final_state)?;
            if slice.time_s.to_bits() != accepted.time_s.to_bits() {
                return Err(invalid("output slice clock differs from accepted window"));
            }
            slices.push(slice);
            let final_window = pulse.model.is_terminal(&accepted.accepted.final_state)
                || reached_horizon(accepted.time_s, end_s);
            let mut save = || {
                self.identity.save_fast_after_resume(
                    self.directory,
                    accepted,
                    &slices,
                    resumed_bytes.as_deref(),
                )?;
                report_snapshot_boundary("saved", accepted.time_s, accepted.accepted.steps.len());
                resumed_bytes = None;
                Ok(())
            };
            if final_window {
                save()
            } else {
                cadence.accepted(started.elapsed(), save)?;
                Ok(())
            }
        })?;
        if result.steps.len() == restored_steps {
            if let Some(bytes) = resumed_bytes.as_deref() {
                let window = self.identity.decode(bytes).map_err(PulseDriverError::Checkpoint)?;
                self.identity
                    .save_with_baseline(self.directory, &window, Some(bytes))
                    .map_err(PulseDriverError::Checkpoint)?;
                report_snapshot_boundary("saved", result.final_state.time_s, restored_steps);
            }
        }
        Ok((result, slices))
    }
}

fn report_snapshot_boundary(action: &str, time_s: f64, windows: usize) {
    let _ = writeln!(
        io::stderr().lock(),
        "Fast pulse snapshot {action}: time_s={time_s}, accepted_windows={windows}"
    );
}

fn check_output_history(checkpoint: &PulseCheckpoint<State>, slices: &[Slice]) -> io::Result<()> {
    use fy_kernel::coupling::fast_miller_model::{H_TO_L, L_TO_H};
    let last_switch = checkpoint
        .accepted
        .events
        .iter()
        .rfind(|event| matches!(event.event_name.as_str(), L_TO_H | H_TO_L))
        .map(|event| event.after_time_s);
    if last_switch != checkpoint.accepted.final_state.last_confinement_switch_s
        || last_switch.is_some_and(|time| !time.is_finite() || time > checkpoint.time_s)
    {
        return Err(invalid("snapshot confinement switch clock differs from event history"));
    }
    let steps = &checkpoint.accepted.steps;
    let ledger = &checkpoint.accepted.ledger;
    let mut computed = fy_kernel::coupling::pulse_driver::ErrorBudgetLedger::default();
    let add = |total: &mut usize, count: usize| -> io::Result<()> {
        *total = total.checked_add(count).ok_or_else(|| invalid("snapshot budget count overflow"))?;
        Ok(())
    };
    for (index, step) in steps.iter().enumerate() {
        if step.step_idx != index
            || !(step.t_start_s.is_finite() && step.t_end_s > step.t_start_s)
            || index > 0 && step.t_start_s != steps[index - 1].t_end_s
        {
            return Err(invalid("snapshot accepted window clocks are discontinuous"));
        }
        let budget = &step.budget;
        computed.max_inventory_conservation_rel = computed.max_inventory_conservation_rel
            .max(budget.inventory_conservation_rel);
        computed.max_equation_budget_ratio = computed.max_equation_budget_ratio
            .max(budget.max_equation_budget_ratio);
        computed.max_interface_defect = computed.max_interface_defect.max(budget.interface_defect);
        computed.max_time_error_ratio = computed.max_time_error_ratio.max(step.time_error_ratio);
        if let Some(value) = budget.flux_conservation_rel {
            computed.max_flux_conservation_rel =
                Some(computed.max_flux_conservation_rel.map_or(value, |maximum| maximum.max(value)));
        }
        add(&mut computed.total_rejected_trials, step.rejected_trials)?;
        add(&mut computed.total_jvp_evaluations, budget.jvp_evaluations)?;
        add(&mut computed.total_gmres_iterations, budget.gmres_iterations)?;
    }
    computed.total_accepted_steps = steps.len();
    let mut unmatched_steps = steps.iter();
    for event in &checkpoint.accepted.events {
        let matching_step = unmatched_steps.find(|step| step.t_end_s >= event.after_time_s);
        if !matching_step.is_some_and(|step| {
            step.t_end_s == event.after_time_s
                && step.t_start_s <= event.before_time_s
                && event.before_time_s <= event.after_time_s
                && event.bracket_width_s == event.after_time_s - event.before_time_s
                && step.mode_id == event.mode_after
        }) {
            return Err(invalid("snapshot event bracket differs from accepted window"));
        }
        computed.max_event_bracket_s = computed.max_event_bracket_s.max(event.bracket_width_s);
        add(&mut computed.total_event_evaluations, event.evaluations)?;
    }
    if ledger != &computed {
        return Err(invalid("snapshot budget ledger differs from accepted windows"));
    }
    let initial = steps
        .first()
        .map_or(checkpoint.time_s, |step| step.t_start_s);
    if slices.len().checked_sub(1) != Some(steps.len())
        || slices.first().map(|slice| slice.time_s.to_bits()) != Some(initial.to_bits())
        || slices.last().map(|slice| slice.time_s.to_bits()) != Some(checkpoint.time_s.to_bits())
        || slices
            .iter()
            .skip(1)
            .zip(steps)
            .any(|(slice, step)| slice.time_s.to_bits() != step.t_end_s.to_bits())
    {
        return Err(invalid(
            "snapshot output history differs from accepted window clocks",
        ));
    }
    let mut previous = None;
    for slice in slices {
        slice
            .validate_substep_clock(previous)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        previous = Some(slice.time_s);
    }
    Ok(())
}

fn invalid_json(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn atomic_replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let directory = path
        .parent()
        .ok_or_else(|| invalid("snapshot has no directory"))?;
    let (temporary, mut file) = loop {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(
            ".pulse-snapshot-{}-{sequence}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };

    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        File::open(directory)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_pulse_history_keeps_one_handoff_and_refuses_mismatched_clocks() {
        use fy_kernel::burnthrough::{simulate_burnthrough, BurnthroughConfig};
        let startup = simulate_burnthrough(&BurnthroughConfig {
            t_end: 2e-4,
            dt: 1e-4,
            ..Default::default()
        })
        .unwrap();
        let end = *startup.t.last().unwrap();
        let summary = json!({
            "time": [end, end + 0.1],
            "global_quantities": {
                "ip": {"value": [123., 456.]},
                "energy_thermal": {"value": [789., 987.]}
            }
        });
        let combined = whole_pulse_history(&startup, &summary).unwrap();
        let times = combined["time_s"].as_array().unwrap();
        let current = combined["ip_a"].as_array().unwrap();
        let energy = combined["energy_thermal_j"].as_array().unwrap();
        assert_eq!(times.len(), startup.t.len() + 1);
        assert_eq!(times[0], 0.);
        assert_eq!(times.iter().filter(|v| v.as_f64() == Some(end)).count(), 1);
        assert_eq!(current[0], startup.ip[0]);
        assert_eq!(energy[0], startup.w_e[0] + startup.w_i[0]);
        assert_eq!(current[current.len() - 2], 123.);
        assert_eq!(energy[energy.len() - 1], 987.);
        let mut shifted = summary;
        shifted["time"][0] = json!(end + 1e-5);
        assert!(whole_pulse_history(&startup, &shifted).is_err());
    }

    #[test]
    fn streams_the_same_fingerprint_across_read_boundaries() {
        let dir =
            std::env::temp_dir().join(format!("fylite-pulse-fingerprint-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("kernel-image");
        let data: Vec<_> = (0..=255).cycle().take(2 * 65536 + 11).collect();
        fs::write(&file, &data).unwrap();
        assert_eq!(executable_fingerprint(&file).unwrap(), sha256_hex(&data));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn typed_normal_window_preserves_snapshot_encoding() {
        use fy_kernel::coupling::pulse_driver::{ErrorBudgetLedger, PulseResult};

        let identity = Identity::new(&json!({"device": "a"}), &"b".repeat(64)).unwrap();
        let checkpoint = PulseCheckpoint {
            time_s: 0.2,
            next_dt_s: 0.001,
            accepted: PulseResult {
                final_state: [-0.0, 1e-14, 1e20],
                steps: Vec::new(),
                events: Vec::new(),
                ledger: ErrorBudgetLedger::default(),
            },
        };
        let slices = [Slice {
            time_s: 0.2,
            summary: Default::default(),
            equilibrium: json!({"z": 1.0, "a": -0.0}),
            core_profiles: Default::default(),
            core_sources: Default::default(),
            core_transport: Default::default(),
            coil_currents_a: Default::default(),
        }];
        let payload = serde_json::to_string(&json!({
            "version": 1,
            "plan_sha256": identity.plan_sha256,
            "kernel_sha256": identity.kernel_sha256,
            "window": {"kind": "universal_normal", "checkpoint": &checkpoint, "slices": &slices},
        })).unwrap();
        let legacy = serde_json::to_vec(&json!({
            "sha256": sha256_hex(payload.as_bytes()),
            "payload": payload,
        })).unwrap();
        let encoded = identity.encode_window(&NormalSnapshotWindow {
            kind: "universal_normal",
            checkpoint: &checkpoint,
            slices: &slices,
        }).unwrap();
        assert_eq!(encoded, legacy);
    }

    #[test]
    fn cadence_only_advances_after_a_successful_window_write() {
        let mut cadence = Cadence::new(DEFAULT_INTERVAL).unwrap();
        let elapsed = Duration::from_secs;
        assert!(!cadence
            .accepted(elapsed(1799), || panic!("early snapshot"))
            .unwrap());
        assert!(cadence
            .accepted(elapsed(1807), || Err(io::ErrorKind::WriteZero.into()))
            .is_err());
        assert!(cadence.accepted(elapsed(1808), || Ok(())).unwrap());
        assert!(!cadence
            .accepted(elapsed(3607), || panic!("early snapshot"))
            .unwrap());
        assert!(cadence.accepted(elapsed(3608), || Ok(())).unwrap());
    }

    #[test]
    fn fast_native_payload_round_trips_state_and_adaptive_history() {
        use fy_kernel::coupling::pulse_driver::{
            ErrorBudgetLedger, PulseEventRecord, PulseStepRecord, StepBudgetMetrics,
        };
        use fy_kernel::transport::{owned_burning, reduced_response::CandidateState};

        let dir = std::env::temp_dir().join(format!("fylite-fast-snapshot-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let state = State {
            geometry_scale: 1.,
            geometry_shape: None,
            compression_power_w: [0.; 2],
            itb_applied_fraction: None,
            thermal_confinement_time_s: None,
            thermal_confinement_loss_w: None,
            time_s: 1.0,
            mode: 2,
            last_confinement_switch_s: None,
            confinement_switch_power: None,
            startup: Some(fy_kernel::coupling::fast_pulse::StartupReceipt {
                burnthrough_time_s: 0.5,
                handoff_time_s: 0.75,
                energy_closure_relative: 1e-14,
                handoff_defect_relative: 3e-15,
                flux_consumed_wb: 0.1,
            }),
            startup_trace: None,
            startup_material: None,
            coordinates: CandidateState {
                nuclei: [1.0, 1.0, 0.0],
                temperature_excess: [3.0, 4.0],
                fast_particles: vec![0.0; 3],
                fast_energy: vec![0.0; 3],
            },
            nuclei: owned_burning::State {
                deuterium: vec![1.0; 3],
                tritium: vec![1.0; 3],
                helium: vec![0.0; 3],
                fast_helium: vec![0.0; 3],
                fast_energy: vec![0.0; 3],
            },
            electron_temperature: vec![3.0, 2.0, 1.0],
            ion_temperature: vec![4.0, 2.0, 1.0],
            electron_density: vec![2.0; 3],
            ohmic_density_w_m3: Some(vec![1.; 3]),
            external_heating_w_m3: Some([vec![2.; 3], vec![3.; 3]]),
            impurities: Default::default(),
            gas_inventory: fy_kernel::coupling::fast_pulse::GasInventory {
                requested: [2.5e18, 5e18],
                delivered: [1.25e18, 2.5e18],
            },
            gas_delivery: Some(fy_kernel::coupling::fast_pulse::GasDelivery {
                t_start_s: 0.75,
                t_end_s: 1.0,
                dt_s: 0.25,
                requested_per_s: [1e19, 2e19],
                delivered_per_s: [5e18, 1e19],
            }),
            source_accounts: vec![],
            beam_fast: Default::default(),
            source_energy_j: Default::default(),
            power_balance: Some(fy_kernel::coupling::fast_pulse::PowerBalance {
                external_w: [2., 3.],
                alpha_w: [5., 7.],
                ohmic_w: 11.,
                radiation_w: 13.,
                thermal_storage_w: 15.,
                confinement_loss_w: 17.,
            }),
            stocks: vec![1.0, 1.0, 0.0, 1.0000000000000002, 2.0],
            psi: vec![-1.0, -0.5, -0.0],
            q: vec![1.0, 1.5, 2.0],
            psi_edge: -0.0,
            edge_rate: 0.1,
            inventory_defect: 0.0,
            flux_defect: 0.0,
            circuit: None,
            pellet_penetration_rho: None,
            wall_reservoir: None,
        };
        let initial = PulseCheckpoint {
            time_s: state.time_s,
            next_dt_s: 0.10000000000000002,
            accepted: PulseResult {
                final_state: state,
                steps: vec![PulseStepRecord {
                    step_idx: 0,
                    t_start_s: 0.75,
                    t_end_s: 1.0,
                    dt_s: 0.25,
                    time_error_ratio: 0.0000000000000003,
                    trials_count: 2,
                    rejected_trials: 1,
                    mode_id: 2,
                    budget: StepBudgetMetrics {
                        max_equation_budget_ratio: 0.3,
                        interface_defect: 0.0,
                        inventory_conservation_rel: 3e-13,
                        flux_conservation_rel: None,
                        jvp_evaluations: 0,
                        gmres_iterations: 0,
                    },
                }],
                events: vec![PulseEventRecord {
                    event_name: "L to H".into(),
                    before_time_s: 0.9999999999999999,
                    after_time_s: 1.0,
                    bracket_width_s: f64::EPSILON * 0.5,
                    evaluations: 20,
                    mode_before: 1,
                    mode_after: 2,
                }],
                ledger: ErrorBudgetLedger {
                    max_equation_budget_ratio: 0.3,
                    max_time_error_ratio: 3e-16,
                    max_event_bracket_s: f64::EPSILON * 0.5,
                    max_inventory_conservation_rel: 3e-13,
                    total_accepted_steps: 1,
                    total_rejected_trials: 1,
                    total_event_evaluations: 20,
                    ..ErrorBudgetLedger::default()
                },
            },
        };
        let identity = Identity::new(&json!({}), &"ab".repeat(32)).unwrap();
        let slice = |time_s| Slice {
            time_s,
            summary: Default::default(),
            equilibrium: json!({"global_quantities": {"ip": 1e6}}),
            core_profiles: json!({"electrons": {"temperature": [3., 2., 1.]}}),
            core_sources: Default::default(),
            core_transport: Default::default(),
            coil_currents_a: Default::default(),
        };
        let slices = [slice(0.75), slice(1.0)];
        identity.save_fast(&dir, &initial, &slices).unwrap();
        let (restored, mut restored_slices) = identity
            .load_fast(&dir.join("pulse-snapshot.json"))
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&restored_slices).unwrap(),
            serde_json::to_vec(&slices).unwrap()
        );
        assert!(identity
            .save_fast(&dir, &initial, &[slice(0.75), slice(0.99)])
            .is_err());
        // Encode a fresh checksum around a contradictory aggregate.
        let mut drifted = serde_json::to_value(&restored).unwrap();
        drifted["accepted"]["ledger"]["max_inventory_conservation_rel"] = json!(0.);
        let forged_dir = dir.join("forged");
        fs::create_dir(&forged_dir).unwrap();
        identity.save(&forged_dir, &json!({"checkpoint": drifted, "output_slices": slices})).unwrap();
        let error = identity.load_fast(&forged_dir.join("pulse-snapshot.json")).err().unwrap();
        assert!(error.to_string().contains("budget ledger differs"));
        let mut drifted = serde_json::to_value(&restored).unwrap();
        drifted["accepted"]["events"][0]["mode_after"] = json!(0);
        identity.save(&forged_dir, &json!({"checkpoint": drifted, "output_slices": slices})).unwrap();
        let error = identity.load_fast(&forged_dir.join("pulse-snapshot.json")).err().unwrap();
        assert!(error.to_string().contains("event bracket differs"));
        restored_slices.push(slice(1.2));
        use fy_kernel::coupling::pulse_output::assemble;
        let resumed_output = assemble("pulse/test", restored_slices).unwrap();
        let continuous_output =
            assemble("pulse/test", [slice(0.75), slice(1.), slice(1.2)]).unwrap();
        assert_eq!(
            serde_json::to_vec(&resumed_output).unwrap(),
            serde_json::to_vec(&continuous_output).unwrap()
        );
        assert_eq!(
            restored.accepted.final_state.psi_edge.to_bits(),
            (-0.0_f64).to_bits()
        );
        assert_eq!(restored.next_dt_s.to_bits(), initial.next_dt_s.to_bits());
        assert_eq!(
            serde_json::to_vec(&restored).unwrap(),
            serde_json::to_vec(&initial).unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_previous_window_and_rejects_corruption_and_drift() {
        let dir =
            std::env::temp_dir().join(format!("fylite-pulse-snapshot-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let current = dir.join("pulse-snapshot.json");
        let previous = dir.join("pulse-snapshot.previous.json");
        let kernel = "ab".repeat(32);
        let plan = json!({"inputs": {"device": "synthetic"}});
        let identity = Identity::new(&plan, &kernel).unwrap();
        let first = json!({"step": 1, "w_e": 1.0000000000000002});
        let second = json!({"step": 2, "w_e": 1.2345678901234567});
        identity.save(&dir, &first).unwrap();
        assert_eq!(identity.load(&previous).unwrap(), first);
        identity.save(&dir, &second).unwrap();
        let restored = identity.load(&current).unwrap();
        assert_eq!(restored["step"], second["step"]);
        assert_eq!(
            restored["w_e"].as_f64().unwrap().to_bits(),
            second["w_e"].as_f64().unwrap().to_bits()
        );
        assert_eq!(identity.load(&previous).unwrap(), first);

        let original_backup = fs::read(&previous).unwrap();
        identity.save(&dir, &second).unwrap();
        assert_eq!(fs::read(&previous).unwrap(), original_backup);

        // Force the backup rename to fail before current can be replaced.
        let held_backup = dir.join("held-backup.json");
        let original_current = fs::read(&current).unwrap();
        fs::rename(&previous, &held_backup).unwrap();
        fs::create_dir(&previous).unwrap();
        let third = json!({"step": 3});
        assert!(identity.save(&dir, &third).is_err());
        assert_eq!(fs::read(&current).unwrap(), original_current);
        assert_eq!(identity.load(&held_backup).unwrap(), first);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir(&previous).unwrap();
        fs::rename(&held_backup, &previous).unwrap();
        assert_eq!(fs::read(&previous).unwrap(), original_backup);

        let changed_plan = Identity::new(&json!({}), &kernel).unwrap();
        let changed_kernel = Identity::new(&plan, &"cd".repeat(32)).unwrap();
        assert!(changed_plan
            .load(&current)
            .unwrap_err()
            .to_string()
            .contains("input plan"));
        assert!(changed_kernel
            .load(&current)
            .unwrap_err()
            .to_string()
            .contains("kernel"));

        let mut bytes = fs::read(&current).unwrap();
        let mut envelope: Value = serde_json::from_slice(&bytes).unwrap();
        envelope["payload"] = Value::String("{}".into());
        bytes = serde_json::to_vec(&envelope).unwrap();
        fs::write(&current, bytes).unwrap();
        assert!(identity
            .load(&current)
            .unwrap_err()
            .to_string()
            .contains("payload SHA-256"));
        assert!(identity.save(&dir, &second).is_err());
        assert_eq!(identity.load(&previous).unwrap(), first);
        let verified = fs::read(&previous).unwrap();
        identity
            .save_with_baseline(&dir, &second, Some(&verified))
            .unwrap();
        assert_eq!(identity.load(&current).unwrap(), second);
        assert_eq!(fs::read(&previous).unwrap(), verified);

        fs::remove_dir_all(dir).unwrap();
    }
}

fn whole_pulse_history(
    startup: &fy_kernel::burnthrough::BurnthroughResult,
    summary: &Value,
) -> io::Result<Value> {
    let read = |path: &str| {
        summary
            .pointer(path)
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("transport summary is missing a whole-pulse history column"))
    };
    let transport_time = read("/time")?;
    let transport_ip = read("/global_quantities/ip/value")?;
    let transport_energy = read("/global_quantities/energy_thermal/value")?;
    let Some(prefix) = startup.t.len().checked_sub(1) else {
        return Err(invalid("burnthrough history has no endpoint"));
    };
    let cols = [&startup.ip, &startup.w_e, &startup.w_i];
    if cols.iter().any(|col| col.len() != startup.t.len())
        || transport_time.len() != transport_ip.len()
        || transport_time.len() != transport_energy.len()
        || transport_time
            .first()
            .and_then(Value::as_f64)
            .is_none_or(|t| (startup.t[prefix] - t).abs() > 4. * f64::EPSILON * t.abs().max(1.))
    {
        return Err(invalid("burnthrough and transport pulse clocks do not join"));
    }
    let mut time = Vec::with_capacity(prefix + transport_time.len());
    let mut ip = Vec::with_capacity(time.capacity());
    let mut energy = Vec::with_capacity(time.capacity());
    time.extend(startup.t[..prefix].iter().map(|&value| json!(value)));
    ip.extend(startup.ip[..prefix].iter().map(|&value| json!(value)));
    energy.extend(
        startup.w_e[..prefix]
            .iter()
            .zip(&startup.w_i[..prefix])
            .map(|(&we, &wi)| json!(we + wi)),
    );
    time.extend_from_slice(transport_time);
    ip.extend_from_slice(transport_ip);
    energy.extend_from_slice(transport_energy);
    if time
        .iter()
        .chain(&ip)
        .chain(&energy)
        .any(|value| value.as_f64().is_none_or(|number| !number.is_finite()))
        || time
            .windows(2)
            .any(|window| window[0].as_f64() >= window[1].as_f64())
    {
        return Err(invalid(
            "whole-pulse history must have finite rows and increasing clocks",
        ));
    }
    Ok(json!({"time_s": time, "ip_a": ip, "energy_thermal_j": energy}))
}

fn publish_startup_prefix(
    documents: &mut Value,
    history: &Value,
    prefix_len: usize,
) -> io::Result<()> {
    use fy_kernel::coupling::pulse::{validate_outputs, OUTPUT_IDS};

    let clock = history["time_s"]
        .as_array()
        .ok_or_else(|| invalid("missing whole-pulse clock"))?;
    let prefix = clock
        .get(..prefix_len)
        .ok_or_else(|| invalid("startup exceeds the whole-pulse clock"))?;
    let current = history["ip_a"]
        .as_array()
        .ok_or_else(|| invalid("missing whole-pulse current"))?;
    let energy = history["energy_thermal_j"]
        .as_array()
        .ok_or_else(|| invalid("missing whole-pulse energy"))?;
    for ids in OUTPUT_IDS {
        documents[ids]["time"] = json!(clock);
    }
    let quantities = documents["summary"]["global_quantities"]
        .as_object_mut()
        .ok_or_else(|| invalid("missing assembled summary quantities"))?;
    for (name, series) in quantities {
        let Some(values) = series.get_mut("value").and_then(Value::as_array_mut) else {
            continue;
        };
        match name.as_str() {
            "ip" => *values = current.clone(),
            "energy_thermal" => *values = energy.clone(),
            _ => {
                values.splice(..0, std::iter::repeat_n(Value::Null, prefix_len));
            }
        }
    }

    // Burnthrough solves only global quantities. Keep the common time index
    // while leaving radial, transport and actuator fields absent until handoff.
    let equilibrium = documents["equilibrium"]["time_slice"]
        .as_array_mut()
        .ok_or_else(|| invalid("missing assembled equilibrium slices"))?;
    equilibrium.splice(
        ..0,
        prefix.iter().zip(current).map(|(time, ip)| {
            json!({"time": time, "global_quantities": {"ip": ip}})
        }),
    );
    let prepend_times = |rows: &mut Value| -> io::Result<()> {
        rows.as_array_mut()
            .ok_or_else(|| invalid("missing assembled radial profiles"))?
            .splice(..0, prefix.iter().map(|time| json!({"time": time})));
        Ok(())
    };
    prepend_times(&mut documents["core_profiles"]["profiles_1d"])?;
    for (ids, key) in [("core_sources", "source"), ("core_transport", "model")] {
        let models = documents[ids][key]
            .as_array_mut()
            .ok_or_else(|| invalid("missing assembled source or transport models"))?;
        for model in models {
            prepend_times(&mut model["profiles_1d"])?;
        }
    }
    validate_outputs(documents).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok(())
}

/// Execute a fully resolved Fast Miller plan through the native host.
/// Persist the graph solver's accepted state using the same atomic window format as Fast.
pub(crate) fn run_bound_graph(
    tree: &crate::document::Node,
    directory: &Path,
    executable_sha256: &str,
    interval: Duration,
    resume: Option<&Path>,
) -> Result<(crate::case::Outcome, crate::kernel::RawOutcome), crate::kernel::KernelError> {
    use fy_kernel::case::GraphPulseCheckpoint;
    let fail = |message| crate::kernel::KernelError { code: -3, message };
    let resolved: Value = serde_json::from_str(&crate::json::to_string(tree, false))
        .map_err(|err| fail(err.to_string()))?;
    let identity = Identity::new(&resolved, executable_sha256).map_err(|err| fail(err.to_string()))?;
    let mut cadence = Cadence::new(interval).map_err(|err| fail(err.to_string()))?;
    let end_s = resolved["settings"]["t_stop"].as_f64().unwrap_or(2.0);
    let mut resumed_bytes = resume.map(fs::read).transpose()
        .map_err(|err| fail(format!("--resume: {err}")))?;
    let checkpoint: Option<GraphPulseCheckpoint> = resumed_bytes.as_deref().map(|bytes| {
        let mut window = identity.decode(bytes)?;
        if window.as_object().is_none_or(|obj| obj.len() != 2)
            || window["kind"].as_str() != Some("graph_transport_full")
        {
            return Err(invalid("invalid graph pulse snapshot window"));
        }
        serde_json::from_value(window["checkpoint"].take()).map_err(invalid_json)
    }).transpose().map_err(|err| fail(format!("--resume: {err}")))?;
    let restored_terminal = checkpoint.as_ref()
        .is_some_and(|state| reached_horizon(state.time_s, end_s));
    let start = std::time::Instant::now();
    let report = |action: &str, time_s: f64, windows: usize| {
        let _ = writeln!(io::stderr().lock(),
            "Graph pulse snapshot {action}: time_s={time_s}, accepted_windows={windows}");
    };
    if let Some(state) = &checkpoint {
        report("restored", state.time_s, state.accepted.steps.len());
    }
    let record = fy_kernel::case::run_graph_pulse_document(tree, checkpoint, |state| {
        let mut save = || {
            identity.save_with_baseline(
                directory,
                &json!({"kind": "graph_transport_full", "checkpoint": state}),
                resumed_bytes.as_deref(),
            )?;
            resumed_bytes = None;
            report("saved", state.time_s, state.accepted.steps.len());
            Ok(())
        };
        if reached_horizon(state.time_s, end_s) {
            save()
        } else {
            cadence.accepted(start.elapsed(), save).map(|_| ())
        }
    }).map_err(|err| crate::kernel::KernelError { code: i64::from(err.code), message: err.message })?;
    if restored_terminal {
        if let Some(bytes) = resumed_bytes.as_deref() {
            let window = identity.decode(bytes).map_err(|err| fail(err.to_string()))?;
            identity.save_with_baseline(directory, &window, Some(bytes))
                .map_err(|err| fail(err.to_string()))?;
        }
    }
    crate::case::outcome_from_record(&record).map_err(|err| fail(err.0))
}

fn pulse_subject(discharge: &Value, device_id: &str) -> Result<Value, &'static str> {
    let device = json!({"@id": device_id});
    let Some(number) = discharge.get("pulse_number") else {
        return Ok(device);
    };
    let shot = number
        .as_i64()
        .filter(|&shot| shot > 0)
        .ok_or("about_discharge/pulse_number must be a positive integer")?;
    if let Some(machine) = discharge.get("performed_on") {
        let machine_id = machine
            .as_str()
            .or_else(|| machine["@id"].as_str())
            .or_else(|| machine["id"].as_str());
        if machine_id != Some(device_id) {
            return Err("about_discharge/performed_on must identify the bound inputs/device");
        }
    }
    let mut subject = json!({
        "@type": "fyo:Discharge",
        "pulse_number": shot,
        "performed_on": device
    });
    if let Some(id) = discharge["@id"]
        .as_str()
        .or_else(|| discharge["id"].as_str())
        .filter(|id| !id.trim().is_empty())
    {
        subject["@id"] = json!(id);
    }
    Ok(subject)
}

pub(crate) fn run_bound_miller(
    tree: &crate::document::Node,
    record_dir: &Path,
    record_id: &str,
    executable_sha256: &str,
    interval: Duration,
    resume: Option<&Path>,
) -> Result<(crate::case::Outcome, crate::kernel::RawOutcome), crate::kernel::KernelError> {
    use fy_kernel::coupling::fast_miller_model::{Integration, Launch};
    let fail = |message| crate::kernel::KernelError { code: -3, message };
    let mut tree: Value = serde_json::from_str(&crate::json::to_string(tree, false))
        .map_err(|err| fail(err.to_string()))?;
    if tree["settings"]
        .as_object()
        .is_some_and(|settings| !settings.is_empty())
    {
        return Err(fail(
            "fast_pulse takes its settings from the bound launch and integration documents".into(),
        ));
    }
    let device = &tree["inputs"]["device"];
    let device_id = ["@id", "id"]
        .into_iter()
        .filter_map(|key| device[key].as_str())
        .find(|id| !id.trim().is_empty())
        .ok_or_else(|| fail("inputs/device requires a nonempty @id or id".into()))?;
    let subject = pulse_subject(&tree["about_discharge"], device_id)
        .map_err(|message| fail(message.into()))?;
    if subject.get("pulse_number").is_some() {
        tree["about_discharge"] = subject.clone();
    } else if let Some(plan) = tree.as_object_mut() {
        plan.remove("about_discharge");
    }
    let inputs = &tree["inputs"];
    let payload = |name: &str| {
        let mut document = inputs[name].clone();
        if let Some(map) = document.as_object_mut() {
            for metadata in ["@context", "@id", "@type"] {
                map.remove(metadata);
            }
        }
        document
    };
    let schedule_input = payload("pulse_schedule");
    let schedule = fy_kernel::coupling::pulse::PulseInputs::parse(
        &inputs["device"],
        &schedule_input,
    )
    .map_err(|err| fail(err.to_string()))?;
    let mut launch_input = payload("fast_launch");
    let startup_geometry = [
        ("r0", launch_input["shape"]["r0_m"].clone()),
        ("a", launch_input["shape"]["a_m"].clone()),
        ("kappa", launch_input["shape"]["elongation"].clone()),
        ("b_tor", launch_input["reference_field_t"].clone()),
    ];
    let mut inherited_startup_geometry = serde_json::Map::new();
    if let Some(startup) = launch_input
        .get_mut("burnthrough_startup")
        .and_then(Value::as_object_mut)
    {
        for (key, value) in startup_geometry {
            if let serde_json::map::Entry::Vacant(field) = startup.entry(key) {
                inherited_startup_geometry.insert(key.into(), value.clone());
                field.insert(value);
            }
        }
    }
    let launch: Launch = serde_json::from_value(launch_input)
        .map_err(|err| fail(format!("inputs/fast_launch: {err}")))?;
    let integration: Integration = serde_json::from_value(payload("fast_integration"))
        .map_err(|err| fail(format!("inputs/fast_integration: {err}")))?;
    let prepared = launch.prepare().map_err(|err| fail(format!("{err:?}")))?;
    integration
        .validate(&prepared)
        .map_err(|err| fail(format!("inputs/fast_integration: {err:?}")))?;
    let model = launch.model(&prepared);
    model
        .validate_schedule(&schedule)
        .map_err(|err| fail(format!("{err:?}")))?;
    let pulse = Pulse {
        model: &model,
        reference_grid_id: "fixed-miller",
        schedule: &schedule,
    };
    let identity = Identity::new(&tree, executable_sha256).map_err(|err| fail(err.to_string()))?;
    let fast_start_s = launch
        .fast_start_s(&schedule)
        .map_err(|err| fail(format!("{err:?}")))?;
    let mut options = integration.driver_options_with_impurities(&schedule, &prepared);
    options.t_start = fast_start_s;
    let (result, mut documents) = FastRunSnapshots {
        identity: &identity,
        directory: record_dir,
        resume,
        interval,
    }
    .run_miller(
        &pulse,
        options,
        || {
            let state = launch.initial_state(&model, fast_start_s)?;
            if let (Some(trace), Some(config)) = (
                state.startup_trace.as_deref(),
                launch.burnthrough_startup.as_ref(),
            ) {
                audit_burnthrough_limits(&schedule, fast_start_s, trace, config)?;
            }
            Ok(state)
        },
        record_id,
    )
    .map_err(|err| fail(format!("{err:?}")))?;

    for document in documents.as_object_mut().expect("assembled pulse IDS map").values_mut() {
        document["is_about"] = subject.clone();
    }

    let mut outcome = crate::case::Outcome {
        code: "code/fast_pulse".into(),
        entry: "fast_pulse".into(),
        ..Default::default()
    };
    outcome
        .facts
        .push(("t_end".into(), "s".into(), result.final_state.time_s));
    let accepted = u32::try_from(result.ledger.total_accepted_steps)
        .map_err(|_| fail("accepted window count exceeds record precision".into()))?;
    outcome.facts.extend([
        ("accepted_windows".into(), "1".into(), f64::from(accepted)),
        (
            "max_time_error_ratio".into(),
            "1".into(),
            result.ledger.max_time_error_ratio,
        ),
        (
            "max_equation_budget_ratio".into(),
            "1".into(),
            result.ledger.max_equation_budget_ratio,
        ),
        (
            "max_inventory_relative_defect".into(),
            "1".into(),
            result.ledger.max_inventory_conservation_rel,
        ),
    ]);
    let gas_inventory = result.final_state.gas_inventory;
    outcome.facts.extend([
        (
            "n_d_gas_requested".into(),
            "1".into(),
            gas_inventory.requested[0],
        ),
        (
            "n_t_gas_requested".into(),
            "1".into(),
            gas_inventory.requested[1],
        ),
        (
            "n_d_gas_delivered".into(),
            "1".into(),
            gas_inventory.delivered[0],
        ),
        (
            "n_t_gas_delivered".into(),
            "1".into(),
            gas_inventory.delivered[1],
        ),
    ]);
    if let Some(gas) = result.final_state.gas_delivery {
        outcome.facts.extend([
            ("t_gas_delivery_start".into(), "s".into(), gas.t_start_s),
            ("t_gas_delivery_end".into(), "s".into(), gas.t_end_s),
            (
                "d_gas_requested".into(),
                "s^-1".into(),
                gas.requested_per_s[0],
            ),
            (
                "t_gas_requested".into(),
                "s^-1".into(),
                gas.requested_per_s[1],
            ),
            (
                "d_gas_delivered".into(),
                "s^-1".into(),
                gas.delivered_per_s[0],
            ),
            (
                "t_gas_delivered".into(),
                "s^-1".into(),
                gas.delivered_per_s[1],
            ),
        ]);
    }
    if let Some(startup) = result.final_state.startup {
        outcome.facts.extend([
            (
                "t_burnthrough".into(),
                "s".into(),
                startup.burnthrough_time_s,
            ),
            ("t_fast_handoff".into(), "s".into(), startup.handoff_time_s),
            (
                "burnthrough_energy_relative_defect".into(),
                "1".into(),
                startup.energy_closure_relative,
            ),
            (
                "burnthrough_handoff_relative_defect".into(),
                "1".into(),
                startup.handoff_defect_relative,
            ),
            (
                "burnthrough_flux_consumed".into(),
                "Wb".into(),
                startup.flux_consumed_wb,
            ),
        ]);
    }
    let initial_edge_flux = documents["equilibrium"]["time_slice"][0]["profiles_1d"]["psi"]
        .as_array()
        .and_then(|profile| profile.last())
        .and_then(Value::as_f64)
        .ok_or_else(|| fail("missing initial Fast boundary flux".into()))?;
    let mut structured = serde_json::Map::new();
    if let Some(trace) = result.final_state.startup_trace.as_deref() {
        let startup = serde_json::to_value(trace).map_err(|err| fail(err.to_string()))?;
        let history = whole_pulse_history(trace, &documents["summary"])
            .map_err(|err| fail(err.to_string()))?;
        publish_startup_prefix(&mut documents, &history, trace.t.len() - 1)
            .map_err(|err| fail(err.to_string()))?;
        structured.insert("fylite:burnthrough".into(), startup);
        structured.insert("fylite:pulse_history".into(), history);
    }
    let quantities = documents["summary"]["global_quantities"]
        .as_object_mut()
        .expect("assembled pulse summary quantities");
    let extension_keys: Vec<_> = quantities.keys()
        .filter(|key| key.starts_with("fylite:"))
        .cloned()
        .collect();
    let summary_extensions = extension_keys.into_iter()
        .filter_map(|key| quantities.remove(&key).map(|value| (key, value)))
        .collect();
    structured.insert("fylite:pulse_summary_extensions".into(), Value::Object(summary_extensions));
    let profiles = documents["core_profiles"]["profiles_1d"]
        .as_array_mut()
        .ok_or_else(|| fail("missing assembled core profiles".into()))?;
    let mut fast_ions = Vec::new();
    for profile in profiles {
        let fields = profile
            .as_object_mut()
            .ok_or_else(|| fail("invalid assembled core profile".into()))?;
        if let Some(channels) = fields.remove("fylite:nbi_fast_ions") {
            fast_ions.push(json!({"time": fields["time"], "channels": channels}));
        }
    }
    if !fast_ions.is_empty() {
        structured.insert("fylite:nbi_fast_ions".into(), json!(fast_ions));
    }
    let models = documents["core_transport"]["model"]
        .as_array_mut()
        .expect("assembled pulse transport models");
    let transport_extensions: Vec<_> = models.iter_mut().map(|model| {
        let rows = model["profiles_1d"].as_array_mut().expect("assembled transport profiles");
        let diagnostics: Vec<_> = rows.iter_mut().map(|profile| {
            let values = profile.as_object_mut().expect("assembled transport profile");
            let mut diagnostic = serde_json::Map::new();
            diagnostic.insert("time".into(), values["time"].clone());
            for key in ["grid", "fylite:thermal_confinement_time", "fylite:thermal_confinement_loss"] {
                if let Some(value) = values.remove(key) {
                    diagnostic.insert(key.into(), value);
                }
            }
            Value::Object(diagnostic)
        }).collect();
        json!({"identifier": model["identifier"], "profiles_1d": diagnostics})
    }).collect();
    structured.insert("fylite:pulse_transport_diagnostics".into(), json!(transport_extensions));


    let mut shape_control = serde_json::Map::new();
    for (kind, channel) in [
        ("deformation", launch.deforming_shape_channel.as_deref()),
        ("scale", launch.homothetic_shape_channel.as_deref()),
        ("translation", launch.vertical_shape_channel.as_deref()),
        ("edge_isoflux", launch.edge_isoflux_channel.as_deref()),
    ] {
        if let Some(channel) = channel {
            shape_control.insert(kind.into(), json!(channel));
        }
    }
    if !shape_control.is_empty() {
        structured.insert("fylite:shape_control".into(), Value::Object(shape_control));
    }
    let mut completion = json!({
        "reason": "schedule_end",
        "scheduled_end_s": schedule.end_s,
        "accepted_end_s": result.final_state.time_s,
    });
    if model.is_terminal(&result.final_state) {
        let event = result.events.last()
            .ok_or_else(|| fail("terminal Fast state has no closing event".into()))?;
        completion["reason"] = json!("terminal_event");
        completion["event_name"] = json!(event.event_name);
    }
    structured.insert("fylite:pulse_completion".into(), completion);
    let mut accepted_steps = result.steps.iter().map(|step| step.dt_s);
    let accepted_range = accepted_steps.next().map(|first| {
        accepted_steps.fold([first; 2], |[min, max], step| [min.min(step), max.max(step)])
    });
    structured.insert("fylite:pulse_time_control".into(), json!({
        "minimum_dt_s": integration.minimum_dt_s,
        "maximum_dt_s": integration.maximum_dt_s,
        "event_tolerance_s": integration.event_tolerance_s,
        "accepted_dt_range_s": accepted_range,
    }));
    if !schedule.channels.is_empty() {
        let channels = schedule.channels.iter().map(|(name, channel)| {
            let mut binding = json!({
                "kind": schedule_input["channels"][name]["kind"],
                "actuator": channel.actuator,
            });
            if let Some(species) = &channel.species {
                binding["species"] = json!(species);
            }
            (name.clone(), binding)
        }).collect();
        structured.insert("fylite:pulse_channels".into(), Value::Object(channels));
    }
    let final_edge_flux = result.final_state.psi_edge;
    let mut boundary_flux = json!({
        "fast_start_s": fast_start_s,
        "fast_end_s": result.final_state.time_s,
        "initial_edge_psi_wb": initial_edge_flux,
        "final_edge_psi_wb": final_edge_flux,
        "edge_psi_change_wb": final_edge_flux - initial_edge_flux,
    });
    if let Some(startup) = result.final_state.startup {
        boundary_flux["burnthrough_flux_consumed_wb"] = json!(startup.flux_consumed_wb);
    }
    structured.insert("fylite:boundary_flux".into(), boundary_flux);
    if !inherited_startup_geometry.is_empty() {
        structured.insert(
            "fylite:burnthrough_inherited_geometry".into(),
            Value::Object(inherited_startup_geometry),
        );
    }
    structured.insert(
        "fylite:pulse_budget".into(),
        serde_json::to_value(&result.ledger).map_err(|err| fail(err.to_string()))?,
    );
    if !result.final_state.source_accounts.is_empty() {
        let accounts = serde_json::to_value(&result.final_state.source_accounts)
            .map_err(|err| fail(err.to_string()))?;
        structured.insert("fylite:hcd_accounts".into(), accounts);
        let energy = serde_json::to_value(&result.final_state.source_energy_j)
            .map_err(|err| fail(err.to_string()))?;
        structured.insert("fylite:hcd_energy".into(), energy);
    }
    let beams = model
        .beam_particle_accounts(&schedule, fast_start_s, &result.final_state)
        .map_err(|err| fail(format!("{err:?}")))?;
    if !beams.is_empty() {
        structured.insert(
            "fylite:nbi_particles".into(),
            serde_json::to_value(beams).map_err(|err| fail(err.to_string()))?,
        );
    }
    let pellets = model
        .pellet_accounts(&schedule, fast_start_s, result.final_state.time_s)
        .map_err(|err| fail(format!("{err:?}")))?;
    if !pellets.is_empty() {
        structured.insert(
            "fylite:pellet_accounts".into(),
            serde_json::to_value(pellets).map_err(|err| fail(err.to_string()))?,
        );
    }
    if !result.final_state.impurities.is_empty() {
        structured.insert(
            "fylite:impurity_inventory".into(),
            serde_json::to_value(&result.final_state.impurities)
                .map_err(|err| fail(err.to_string()))?,
        );
    }
    if !result.events.is_empty() {
        structured.insert(
            "fylite:pulse_events".into(),
            serde_json::to_value(&result.events).map_err(|err| fail(err.to_string()))?,
        );
    }
    outcome.record = Some(
        crate::json::parse(&Value::Object(structured).to_string())
            .map_err(|err| fail(err.to_string()))?,
    );
    let geometry = if launch.deforming_shape_channel.is_some()
        || launch.homothetic_shape_channel.is_some()
        || launch.vertical_shape_channel.is_some()
    {
        "Prescribed time-dependent Miller geometry"
    } else {
        "Fixed Miller geometry"
    };
    outcome.notes.push(format!(
        "{geometry} with prescribed edge flux. The core source history contains solved Ohmic heating and configured RF and NBI deposition."
    ));
    if launch.nbi_heating.values().any(|beam| beam.slowing_time_s.is_some()) {
        outcome.notes.push(
            "NBI components with a declared slowing time retain fast ions and deposit heat as they thermalize.".into()
        );
    }
    if launch.nbi_heating.values().any(|beam| beam.slowing_time_s.is_none()) {
        outcome.notes.push(
            "NBI components with no declared slowing time thermalize promptly.".into()
        );
    }
    for event in &result.events {
        outcome.notes.push(format!(
            "{} at {:.12} s, bracket {:.3e} s",
            event.event_name, event.after_time_s, event.bracket_width_s
        ));
    }
    for ids in fy_kernel::coupling::pulse::OUTPUT_IDS {
        let doc =
            crate::json::parse(&documents[ids].to_string()).map_err(|err| fail(err.to_string()))?;
        let fields = doc
            .as_map()
            .ok_or_else(|| fail(format!("missing output document {ids}")))?;
        for (key, field) in fields.iter().filter(|(key, _)| !key.starts_with('@')) {
            outcome
                .document_fields
                .push((ids.to_owned(), key.to_owned(), field.clone()));
        }
    }
    Ok((
        outcome,
        crate::kernel::RawOutcome {
            manifest: String::new(),
            data: Vec::new(),
        },
    ))
}

fn strip_jsonld_meta(value: &Value) -> Value {
    let mut doc = value.clone();
    if let Some(map) = doc.as_object_mut() {
        for metadata in ["@context", "@id", "@type"] {
            map.remove(metadata);
        }
    }
    doc
}

fn inherit_startup_geometry(launch: &mut Value) -> serde_json::Map<String, Value> {
    let startup_geometry = [
        ("r0", launch["shape"]["r0_m"].clone()),
        ("a", launch["shape"]["a_m"].clone()),
        ("kappa", launch["shape"]["elongation"].clone()),
        ("b_tor", launch["reference_field_t"].clone()),
    ];
    let mut inherited = serde_json::Map::new();
    if let Some(startup) = launch
        .get_mut("burnthrough_startup")
        .and_then(Value::as_object_mut)
    {
        for (key, value) in startup_geometry {
            if let serde_json::map::Entry::Vacant(field) = startup.entry(key) {
                inherited.insert(key.into(), value.clone());
                field.insert(value);
            }
        }
    }
    inherited
}

fn report_universal_snapshot(action: &str, time_s: f64, windows: usize) {
    let _ = writeln!(
        io::stderr().lock(),
        "Universal pulse snapshot {action}: time_s={time_s}, accepted_windows={windows}"
    );
}

fn facts_summary_map(facts: &[(String, String, f64)]) -> Value {
    let mut map = serde_json::Map::new();
    for (k, _, v) in facts {
        map.insert(k.clone(), json!(v));
    }
    Value::Object(map)
}

fn push_ids_fields(
    outcome: &mut crate::case::Outcome,
    documents: &mut Value,
    subject: &Value,
    fail: &dyn Fn(String) -> crate::kernel::KernelError,
) -> Result<(), crate::kernel::KernelError> {
    for document in documents
        .as_object_mut()
        .expect("assembled pulse IDS map")
        .values_mut()
    {
        document["is_about"] = subject.clone();
    }
    for ids in fy_kernel::coupling::pulse::OUTPUT_IDS {
        let doc =
            crate::json::parse(&documents[ids].to_string()).map_err(|err| fail(err.to_string()))?;
        let fields = doc
            .as_map()
            .ok_or_else(|| fail(format!("missing output document {ids}")))?;
        for (key, field) in fields.iter().filter(|(key, _)| !key.starts_with('@')) {
            outcome
                .document_fields
                .push((ids.to_owned(), key.to_owned(), field.clone()));
        }
    }
    Ok(())
}

/// Execute `code/universal_pulse` (`tier = "fast" | "normal"` + per-channel fidelity overrides)
/// with 30-minute atomic dual-generation snapshots and bit-identical `--resume`.
pub(crate) fn run_bound_universal(
    tree: &crate::document::Node,
    record_dir: &Path,
    record_id: &str,
    executable_sha256: &str,
    interval: Duration,
    resume: Option<&Path>,
) -> Result<(crate::case::Outcome, crate::kernel::RawOutcome), crate::kernel::KernelError> {
    use fy_kernel::coupling::normal_pulse::{
        ChannelFidelityMatrix, NormalPulseIntegration, NormalPulseLaunch, NormalPulseState,
    };
    use fy_kernel::coupling::universal_pulse::{FastPolicies, FastRun, NormalRun};

    let fail = |message: String| crate::kernel::KernelError { code: -3, message };
    let mut tree: Value = serde_json::from_str(&crate::json::to_string(tree, false))
        .map_err(|err| fail(err.to_string()))?;
    if tree["settings"]
        .as_object()
        .is_some_and(|settings| !settings.is_empty())
    {
        return Err(fail(
            "universal_pulse takes its settings from the bound launch and integration documents".into(),
        ));
    }
    let device = tree["inputs"]["device"].clone();
    let device_id = ["@id", "id"]
        .into_iter()
        .filter_map(|key| device[key].as_str())
        .find(|id| !id.trim().is_empty())
        .ok_or_else(|| fail("inputs/device requires a nonempty @id or id".into()))?
        .to_string();
    let wall_material = device["wall_material"]
        .as_str()
        .or_else(|| device["wall"]["material"].as_str())
        .unwrap_or("W")
        .to_string();
    let subject = pulse_subject(&tree["about_discharge"], &device_id)
        .map_err(|message| fail(message.into()))?;
    if subject.get("pulse_number").is_some() {
        tree["about_discharge"] = subject.clone();
    } else if let Some(plan) = tree.as_object_mut() {
        plan.remove("about_discharge");
    }

    let identity = Identity::new(&tree, executable_sha256).map_err(|err| fail(err.to_string()))?;
    let inputs = &tree["inputs"];
    let schedule_input = strip_jsonld_meta(&inputs["pulse_schedule"]);
    let schedule = fy_kernel::coupling::pulse::PulseInputs::parse(&device, &schedule_input)
        .map_err(|err| fail(err.to_string()))?;
    let scenario_assumptions = (!inputs["scenario_assumptions"].is_null())
        .then(|| strip_jsonld_meta(&inputs["scenario_assumptions"]));

    let has_univ_launch = !inputs["universal_launch"].is_null();
    let has_fast_launch = !inputs["fast_launch"].is_null();
    let mut raw_launch = if has_univ_launch {
        strip_jsonld_meta(&inputs["universal_launch"])
    } else if has_fast_launch {
        strip_jsonld_meta(&inputs["fast_launch"])
    } else {
        return Err(fail(
            "code/universal_pulse requires inputs/universal_launch or inputs/fast_launch".into(),
        ));
    };
    let explicit_tier = raw_launch
        .as_object_mut()
        .and_then(|map| map.remove("tier"))
        .and_then(|v| v.as_str().map(|s| s.to_ascii_lowercase()));
    let tier = match explicit_tier.as_deref() {
        Some("fast") => "fast",
        Some("normal") => "normal",
        Some(other) => {
            return Err(fail(format!(
                "unsupported universal_pulse tier `{other}`; expected `fast` or `normal`"
            )));
        }
        None => {
            if !has_univ_launch && has_fast_launch {
                "fast"
            } else {
                "normal"
            }
        }
    };
    for (input_name, launch_name, scale) in [
        ("max_ip_ramp_ma_s", "max_ip_ramp_a_s", 1e6),
        ("pf_v_max_v", "pf_v_max_v", 1.),
        ("pf_dv_dt_max_v_s", "pf_dv_dt_max_v_s", 1.),
    ] {
        let Some(input) = scenario_assumptions.as_ref().and_then(|assumptions| assumptions.get(input_name)) else {
            continue;
        };
        let cap = input.as_f64().map(|v| v * scale)
            .filter(|v| v.is_finite() && *v > 0.)
            .ok_or_else(|| fail(format!("inputs/scenario_assumptions/{input_name} must be finite and positive")))?;
        if tier != "normal" {
            return Err(fail(format!("scenario {input_name} requires the Normal circuit")));
        }
        let map = raw_launch.as_object_mut()
            .ok_or_else(|| fail("inputs/universal_launch must be an object".into()))?;
        if map.get(launch_name).is_some_and(|value| value.as_f64() != Some(cap)) {
            return Err(fail(format!("scenario and launch {launch_name} disagree")));
        }
        map.insert(launch_name.into(), json!(cap));
    }
    let raw_integration = if !inputs["universal_integration"].is_null() {
        strip_jsonld_meta(&inputs["universal_integration"])
    } else if !inputs["fast_integration"].is_null() {
        strip_jsonld_meta(&inputs["fast_integration"])
    } else {
        return Err(fail(
            "code/universal_pulse requires inputs/universal_integration or inputs/fast_integration"
                .into(),
        ));
    };

    let inherited = inherit_startup_geometry(&mut raw_launch);
    // Accept both the native Fast schema and the translated Normal launch.
    if tier == "fast" {
        let run = if raw_launch.get("n_cells").is_some() {
            let policies: FastPolicies = raw_launch.as_object_mut()
                .and_then(|launch| launch.remove("fast_policies"))
                .map(serde_json::from_value)
                .transpose()
                .map_err(|err| fail(format!("inputs/universal_launch/fast_policies: {err}")))?
                .unwrap_or_default();
            let launch: NormalPulseLaunch = serde_json::from_value(raw_launch)
                .map_err(|err| fail(format!("inputs/universal_launch: {err}")))?;
            let integration: NormalPulseIntegration = serde_json::from_value(raw_integration)
                .map_err(|err| fail(format!("inputs/universal_integration: {err}")))?;
            FastRun::from_normal(&launch, &integration, &schedule, policies)
        } else {
            let launch = serde_json::from_value(raw_launch)
                .map_err(|err| fail(format!("inputs/universal_launch: {err}")))?;
            let integration = serde_json::from_value(raw_integration)
                .map_err(|err| fail(format!("inputs/universal_integration: {err}")))?;
            FastRun::bind(launch, integration, &schedule)
        }.map_err(|err| fail(err.to_string()))?;
        let model = run.model();
        let pulse = Pulse {
            model: &model,
            reference_grid_id: "fixed-miller",
            schedule: &schedule,
        };
        let (result, mut documents) = FastRunSnapshots {
            identity: &identity,
            directory: record_dir,
            resume,
            interval,
        }
        .run_miller(&pulse, run.options(), || run.initial_state(), record_id)
        .map_err(|err| fail(format!("{err:?}")))?;

        let em_rel = result
            .final_state
            .circuit
            .as_ref()
            .map(|c| c.max_em_energy_closure_rel)
            .unwrap_or(0.0);
        let conserved = result.ledger.max_inventory_conservation_rel < 1e-12 && em_rel < 1e-12;
        let fidelity = ChannelFidelityMatrix::fast();
        let contract = fy_kernel::case::universal_pulse::universal_scaling_contract_json(
            &device_id,
            &wall_material,
            "fast",
            &serde_json::to_value(&fidelity).map_err(|err| fail(err.to_string()))?,
            conserved,
        )
        .map_err(fail)?;
        let mut outcome = crate::case::Outcome {
            code: "code/universal_pulse".into(),
            entry: "universal_pulse".into(),
            ..Default::default()
        };
        let accepted = u32::try_from(result.ledger.total_accepted_steps)
            .map_err(|_| fail("accepted window count exceeds record precision".into()))?;
        outcome.facts.extend([
            ("t_end".into(), "s".into(), result.final_state.time_s),
            ("accepted_windows".into(), "1".into(), f64::from(accepted)),
            (
                "max_inventory_relative_defect".into(),
                "1".into(),
                result.ledger.max_inventory_conservation_rel,
            ),
            (
                "max_flux_relative_defect".into(),
                "1".into(),
                result.ledger.max_flux_conservation_rel.unwrap_or(0.0),
            ),
            ("max_em_relative_defect".into(), "1".into(), em_rel),
            ("gs_recompute_count".into(), "1".into(), 0.0),
        ]);
        if let Some(rho_p) = result.final_state.pellet_penetration_rho {
            outcome
                .facts
                .push(("pellet_penetration_rho".into(), "1".into(), rho_p));
        }
        let mut structured = serde_json::Map::new();
        structured.insert("fylite:scaling_closure_contract".into(), contract);
        structured.insert(
            "fylite:universal_summary".into(),
            facts_summary_map(&outcome.facts),
        );
        structured.insert(
            "fylite:channel_fidelity".into(),
            serde_json::to_value(&fidelity).map_err(|err| fail(err.to_string()))?,
        );
        structured.insert(
            "fylite:pulse_budget".into(),
            serde_json::to_value(&result.ledger).map_err(|err| fail(err.to_string()))?,
        );
        structured.insert(
            "fylite:pulse_events".into(),
            serde_json::to_value(&result.events).map_err(|err| fail(err.to_string()))?,
        );
        if let Some(material) = &result.final_state.startup_material {
            structured.insert(
                "fylite:startup_material".into(),
                serde_json::to_value(material).map_err(|err| fail(err.to_string()))?,
            );
        }
        if let Some(trace) = &result.final_state.startup_trace {
            if schedule.start_s == 0.0 {
                let history = whole_pulse_history(trace, &documents["summary"])
                    .map_err(|err| fail(err.to_string()))?;
                publish_startup_prefix(&mut documents, &history, trace.t.len() - 1)
                    .map_err(|err| fail(err.to_string()))?;
                structured.insert("fylite:pulse_history".into(), history);
            }
        }
        if let Some(startup) = result.final_state.startup {
            structured.insert(
                "fylite:startup_receipt".into(),
                serde_json::to_value(startup).map_err(|err| fail(err.to_string()))?,
            );
        }
        if !inherited.is_empty() {
            structured.insert(
                "fylite:burnthrough_inherited_geometry".into(),
                Value::Object(inherited),
            );
        }
        if let Some(assumptions) = &scenario_assumptions {
            structured.insert("fylite:scenario_assumptions".into(), assumptions.clone());
        }
        let fast_terminal_reason = if model.is_terminal(&result.final_state) {
            Some("terminal_event".to_string())
        } else {
            None
        };
        structured.insert(
            "fylite:trust_badge".into(),
            build_trust_badge(TrustBadgeInput {
                tier: "fast",
                conserved,
                max_inventory_rel: result.ledger.max_inventory_conservation_rel,
                max_flux_rel: None,
                max_em_rel: em_rel,
                surrogate_domain_policy: None,
                eped_in_domain: None,
                contract_extrapolation: false,
                accepted_steps: result.ledger.total_accepted_steps,
                rejected_trials: result.ledger.total_rejected_trials,
                max_equation_budget_ratio: result.ledger.max_equation_budget_ratio,
                max_interface_defect: result.ledger.max_interface_defect,
                terminal_reason: fast_terminal_reason,
            }),
        );
        structured.insert(
            "fylite:pulse_completion".into(),
            json!({
                "tier": "fast",
                "reason": if model.is_terminal(&result.final_state) { "terminal_event" } else { "schedule_end" },
                "scheduled_end_s": schedule.end_s,
                "accepted_end_s": result.final_state.time_s,
            }),
        );
        ids::prepare(&mut documents, &mut structured).map_err(|error| fail(error.into()))?;
        outcome.record = Some(
            crate::json::parse(&Value::Object(structured).to_string())
                .map_err(|err| fail(err.to_string()))?,
        );
        push_ids_fields(&mut outcome, &mut documents, &subject, &fail)?;
        return Ok((
            outcome,
            crate::kernel::RawOutcome {
                manifest: String::new(),
                data: Vec::new(),
            },
        ));
    }

    let launch: NormalPulseLaunch = serde_json::from_value(raw_launch)
        .map_err(|err| fail(format!("inputs/universal_launch: {err}")))?;
    let integration: NormalPulseIntegration = serde_json::from_value(raw_integration)
        .map_err(|err| fail(format!("inputs/universal_integration: {err}")))?;
    let run = NormalRun::bind(&launch, &integration, &schedule)
        .map_err(|err| fail(err.to_string()))?;

    let mut cadence = Cadence::new(interval).map_err(|err| fail(err.to_string()))?;
    let snapshot_error = |path: &Path, err: io::Error| {
        fail(format!("--resume {}: {err}", path.display()))
    };
    let mut resumed_bytes = resume
        .map(|path| fs::read(path).map_err(|err| snapshot_error(path, err)))
        .transpose()?;

    let (checkpoint, mut slices): (PulseCheckpoint<NormalPulseState>, Vec<Slice>) =
        match resume.zip(resumed_bytes.as_deref()) {
        Some((path, bytes)) => {
            let mut window = identity
                .decode(bytes)
                .map_err(|err| snapshot_error(path, err))?;
            let obj = window
                .as_object_mut()
                .ok_or_else(|| snapshot_error(path, invalid("invalid universal pulse snapshot")))?;
            if obj.get("kind").and_then(Value::as_str) != Some("universal_normal") {
                return Err(snapshot_error(
                    path,
                    invalid("unexpected universal snapshot kind"),
                ));
            }
            let ckpt: PulseCheckpoint<NormalPulseState> = serde_json::from_value(
                obj.remove("checkpoint")
                    .ok_or_else(|| snapshot_error(path, invalid("missing checkpoint")))?,
            )
            .map_err(|err| snapshot_error(path, invalid_json(err)))?;
            let sl: Vec<Slice> = serde_json::from_value(
                obj.remove("slices")
                    .ok_or_else(|| snapshot_error(path, invalid("missing slices")))?,
            )
            .map_err(|err| snapshot_error(path, invalid_json(err)))?;
            if sl.len().checked_sub(1) != Some(ckpt.accepted.steps.len()) {
                return Err(snapshot_error(
                    path,
                    invalid("snapshot slice count disagrees with accepted steps"),
                ));
            }
            (ckpt, sl)
        }
        None => {
            let checkpoint = run.initial_checkpoint();
            let slice = run.observe_slice(&checkpoint.accepted.final_state);
            (checkpoint, vec![slice])
        }
    };

    fs::create_dir_all(record_dir).map_err(|err| fail(err.to_string()))?;
    let started = std::time::Instant::now();
    let end_s = schedule.end_s;
    let restored_steps = checkpoint.accepted.steps.len();
    if resumed_bytes.is_some() {
        report_universal_snapshot("restored", checkpoint.time_s, restored_steps);
    }

    let result = run.run(Some(checkpoint), |accepted| {
        let slice = run.observe_slice(&accepted.accepted.final_state);
        if slice.time_s.to_bits() != accepted.time_s.to_bits() {
            return Err(invalid("output slice clock differs from accepted window"));
        }
        slices.push(slice);
        let final_window = accepted.accepted.final_state.terminal_reason.is_some()
            || reached_horizon(accepted.time_s, end_s);
        let mut save = || {
            let window = NormalSnapshotWindow {
                kind: "universal_normal",
                checkpoint: accepted,
                slices: &slices,
            };
            identity.save_serialized_window(record_dir, &window, resumed_bytes.as_deref())?;
            report_universal_snapshot("saved", accepted.time_s, accepted.accepted.steps.len());
            resumed_bytes = None;
            Ok(())
        };
        if final_window {
            save()
        } else {
            cadence.accepted(started.elapsed(), save)?;
            Ok(())
        }
    })
    .map_err(|err| fail(format!("{err:?}")))?;

    if result.steps.len() == restored_steps {
        if let Some(bytes) = resumed_bytes.as_deref() {
            let window = identity.decode(bytes).map_err(|err| fail(err.to_string()))?;
            identity
                .save_with_baseline(record_dir, &window, Some(bytes))
                .map_err(|err| fail(err.to_string()))?;
            report_universal_snapshot("saved", result.final_state.time_s, restored_steps);
        }
    }

    let mut documents = fy_kernel::coupling::pulse_output::assemble(record_id, slices)
        .map_err(|err| fail(err.to_string()))?;
    let conserved = result.final_state.cumulative_max_inventory_rel < 1e-12
        && result.final_state.cumulative_max_flux_rel < 1e-12
        && result.final_state.cumulative_max_em_rel < 1e-12;
    let contract = fy_kernel::case::universal_pulse::universal_scaling_contract_json(
        &device_id,
        &wall_material,
        tier,
        &serde_json::to_value(&launch.fidelity).map_err(|err| fail(err.to_string()))?,
        conserved,
    )
    .map_err(fail)?;

    let mut outcome = crate::case::Outcome {
        code: "code/universal_pulse".into(),
        entry: "universal_pulse".into(),
        ..Default::default()
    };
    let accepted = u32::try_from(result.ledger.total_accepted_steps)
        .map_err(|_| fail("accepted window count exceeds record precision".into()))?;
    outcome.facts.extend([
        ("t_end".into(), "s".into(), result.final_state.time_s),
        ("accepted_windows".into(), "1".into(), f64::from(accepted)),
        (
            "max_inventory_relative_defect".into(),
            "1".into(),
            result.final_state.cumulative_max_inventory_rel,
        ),
        (
            "max_flux_relative_defect".into(),
            "1".into(),
            result.final_state.cumulative_max_flux_rel,
        ),
        (
            "max_em_relative_defect".into(),
            "1".into(),
            result.final_state.cumulative_max_em_rel,
        ),
        (
            "gs_recompute_count".into(),
            "1".into(),
            result.final_state.cached_eq.gs_recompute_count as f64,
        ),
        ("sawtooth_count".into(), "1".into(), result.final_state.sawtooth_count as f64),
        ("elm_count".into(), "1".into(), result.final_state.elm_count as f64),
        (
            "pellet_penetration_rho".into(),
            "1".into(),
            result.final_state.pellet_penetration_rho,
        ),
        (
            "synchrotron_w".into(),
            "W".into(),
            result.final_state.synchrotron_w,
        ),
        ("radiated_w".into(), "W".into(), result.final_state.radiated_w),
    ]);

    let mut structured = serde_json::Map::new();
    structured.insert("fylite:scaling_closure_contract".into(), contract);
    structured.insert(
        "fylite:universal_summary".into(),
        facts_summary_map(&outcome.facts),
    );
    structured.insert(
        "fylite:channel_fidelity".into(),
        serde_json::to_value(&launch.fidelity).map_err(|err| fail(err.to_string()))?,
    );
    structured.insert(
        "fylite:pulse_budget".into(),
        serde_json::to_value(&result.ledger).map_err(|err| fail(err.to_string()))?,
    );
    structured.insert(
        "fylite:pulse_events".into(),
        serde_json::to_value(&result.events).map_err(|err| fail(err.to_string()))?,
    );
    if !inherited.is_empty() {
        structured.insert(
            "fylite:burnthrough_inherited_geometry".into(),
            Value::Object(inherited),
        );
    }
    if let Some(assumptions) = &scenario_assumptions {
        structured.insert("fylite:scenario_assumptions".into(), assumptions.clone());
    }
    if let Some(startup) = &result.final_state.startup_receipt {
        if schedule.start_s == 0.0 {
            let history = whole_pulse_history(startup, &documents["summary"])
                .map_err(|err| fail(err.to_string()))?;
            publish_startup_prefix(&mut documents, &history, startup.t.len() - 1)
                .map_err(|err| fail(err.to_string()))?;
            structured.insert("fylite:pulse_history".into(), history);
        }
        structured.insert(
            "fylite:startup_receipt".into(),
            json!({
                "burnthrough_ok": startup.burnthrough_ok,
                "t_burnthrough_s": startup.t_burnthrough_s,
                "ip_seed_a": startup.ip_seed_a,
                "te_seed_ev": startup.te_seed_ev,
                "ne_seed_m3": startup.ne_seed_m3,
                "electron_energy_j": startup.electron_energy_j,
                "ion_energy_j": startup.ion_energy_j,
                "flux_consumed_wb": startup.flux_consumed_wb,
                "energy_closure_rel": startup.energy_closure_rel,
                "peak_abs_current_rate_a_s": startup.peak_abs_current_rate_a_s,
                "final_loop_voltage_v": startup.final_loop_voltage_v,
            }),
        );
    }
    if let Some(ale) = &result.final_state.material_ale {
        structured.insert(
            "fylite:material_ale".into(),
            serde_json::to_value(ale).map_err(|err| fail(err.to_string()))?,
        );
    }
    if !result.final_state.sawtooth_heat.is_empty() {
        structured.insert(
            "fylite:sawtooth_heat".into(),
            serde_json::to_value(&result.final_state.sawtooth_heat)
                .map_err(|err| fail(err.to_string()))?,
        );
    }
    if let Some(terminal) = &result.final_state.terminal_transfer {
        structured.insert(
            "fylite:terminal_transfer".into(),
            serde_json::to_value(terminal).map_err(|err| fail(err.to_string()))?,
        );
    }
    if let Some(terminal) = &result.final_state.vde_transfer {
        structured.insert(
            "fylite:vde_transfer".into(),
            serde_json::to_value(terminal).map_err(|err| fail(err.to_string()))?,
        );
    }
    if let Some(terminal) = &result.final_state.radiative_collapse_transfer {
        structured.insert(
            "fylite:radiative_collapse_transfer".into(),
            serde_json::to_value(terminal).map_err(|err| fail(err.to_string()))?,
        );
    }
    if !result.final_state.impurity_peaking_factor.is_empty() {
        structured.insert(
            "fylite:impurity_peaking_factor".into(),
            serde_json::to_value(&result.final_state.impurity_peaking_factor)
                .map_err(|err| fail(err.to_string()))?,
        );
    }
    if let Some(sol) = &result.final_state.sol_receipt {
        structured.insert(
            "fylite:sol_receipt".into(),
            serde_json::to_value(sol).map_err(|err| fail(err.to_string()))?,
        );
    }
    if let (Some(p_ped_pa), Some(width_psin)) = (
        result.final_state.eped_p_ped_pa,
        result.final_state.eped_width_psin,
    ) {
        structured.insert(
            "fylite:eped_pedestal".into(),
            json!({
                "p_ped_pa": p_ped_pa,
                "width_psin": width_psin,
                "in_domain": result.final_state.eped_in_domain,
            }),
        );
    }
    if let Some(quench) = &result.final_state.quench_receipt {
        structured.insert(
            "fylite:quench_receipt".into(),
            serde_json::to_value(quench).map_err(|err| fail(err.to_string()))?,
        );
    }
    structured.insert(
        "fylite:trust_badge".into(),
        build_trust_badge(TrustBadgeInput {
            tier,
            conserved,
            max_inventory_rel: result.final_state.cumulative_max_inventory_rel,
            max_flux_rel: Some(result.final_state.cumulative_max_flux_rel),
            max_em_rel: result.final_state.cumulative_max_em_rel,
            surrogate_domain_policy: Some(
                serde_json::to_value(launch.surrogate_domain_policy)
                    .map_err(|err| fail(err.to_string()))?,
            ),
            eped_in_domain: result.final_state.eped_in_domain,
            contract_extrapolation: false,
            accepted_steps: result.ledger.total_accepted_steps,
            rejected_trials: result.ledger.total_rejected_trials,
            max_equation_budget_ratio: result.ledger.max_equation_budget_ratio,
            max_interface_defect: result.ledger.max_interface_defect,
            terminal_reason: result.final_state.terminal_reason.clone(),
        }),
    );
    structured.insert(
        "fylite:pulse_completion".into(),
        json!({
            "tier": tier,
            "reason": result.final_state.terminal_reason.as_deref().unwrap_or("schedule_end"),
            "scheduled_end_s": schedule.end_s,
            "accepted_end_s": result.final_state.time_s,
            "topology": result.final_state.topology,
            "confinement": result.final_state.confinement,
            "mhd_mode": result.final_state.mhd_mode,
        }),
    );
    ids::prepare(&mut documents, &mut structured).map_err(|error| fail(error.into()))?;
    outcome.record = Some(
        crate::json::parse(&Value::Object(structured).to_string())
            .map_err(|err| fail(err.to_string()))?,
    );
    push_ids_fields(&mut outcome, &mut documents, &subject, &fail)?;
    Ok((
        outcome,
        crate::kernel::RawOutcome {
            manifest: String::new(),
            data: Vec::new(),
        },
    ))
}

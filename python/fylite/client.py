"""Python 3.14 SDK over in-process `fylite._native` (PyO3/FYO) with `fy` CLI fallback."""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
from typing import Any, Literal

from .result import FyError, FyResult, extract_scalars

_py_list = list
_STAGE_RE = re.compile(r"\[([a-zA-Z0-9_-]+)\]\s*(.+)")

RETIRED_API: dict[str, str] = {
    "design_0d": "use run('0d-design', device=..., ...)",
    "evolve_15d": "use run('1.5d-evolve', device=..., ...)",
    "reconstruct": "use run('reconstruct', device=..., ...)",
    "run_config": "use run(config_path, ...)",
    "eq_solovev": "use run('eq/solovev', ...)",
    "eq_reconstruct": "use run('eq/reconstruct', config_or_bundle, ...)",
    "eq_inspect": "use run('eq/inspect', record_dir, ...)",
    "assimilate": "use run('diag/assimilate', request_or_path, ...) or run('diag/<subcommand>', ...)",
    "uq": "use run('diag/uq', request_or_path, ...)",
    "list_devices": "use list('devices')",
    "list_scenarios": "use list('scenarios')",
    "load_toml_config": "use data('toml', path)",
    "load_record": "use data('load', record_dir)",
}

HELP_TOPICS: dict[str, str] = {
    "run": (
        "run(target, *args, device=None, record_dir=None, dry_run=False, **overrides)\n"
        "  Single calculation execution entrypoint.\n"
        "  Targets: '0d-design', '1.5d-evolve', 'reconstruct', 'fixed-boundary',\n"
        "  L1/L2 config path (.toml/.yaml/.jsonld), 'eq/solovev', 'eq/reconstruct',\n"
        "  'eq/inspect', 'diag/assimilate', 'diag/uq', 'diag/<subcommand>'."
    ),
    "data": (
        "data(action, *args, **kwargs)\n"
        "  Single data & device-asset entrypoint.\n"
        "  Actions: 'load' (load saved record_dir -> FyResult), 'toml' (parse L1 TOML),\n"
        "  'info', 'tables', 'fingerprint', 'verify-record', 'restore-record', 'facts'."
    ),
    "list": (
        "list(kind='devices')\n"
        "  Read-only resource discovery.\n"
        "  Kinds: 'devices', 'scenarios', 'presets', 'builtins', 'ops', 'facts', 'kernel', 'platform'."
    ),
    "validate": (
        "validate(*, device=None, plan=None, observations=None, cert=None, require_circuit=False, require_magnetics=False)\n"
        "  Static pre-flight validation."
    ),
    "doctor": (
        "doctor()\n"
        "  Runtime environment, native backend, and built-in device health check."
    ),
    "serve": (
        "serve(transport='stdio')\n"
        "  Persistent bridge / service entrypoint.\n"
        "  'stdio' opens/reuses the persistent `fy serve stdio` JSON-lines session."
    ),
    "help": (
        "help(topic=None)\n"
        "  Show overview or detailed usage for one of: "
        "run, data, list, validate, doctor, serve, help."
    ),
}

try:
    from . import _native as _NATIVE
except ImportError:  # pragma: no cover - pure-stdlib CLI fallback
    _NATIVE = None


def has_native_backend() -> bool:
    """Return True if the compiled in-process ``fylite._native`` PyO3 module is available."""
    return _NATIVE is not None


def resolve_fy_binary(fy_bin: str | os.PathLike[str] | None = None) -> Path:
    """Locate the native `fy` executable using explicit path, `$FY_BIN`, repo targets, or `$PATH`."""
    if fy_bin is not None:
        candidate = Path(fy_bin).expanduser().resolve()
        if candidate.is_file():
            return candidate
        raise FileNotFoundError(f"Explicit fy binary does not exist: {candidate}")

    env_bin = os.environ.get("FY_BIN", "").strip()
    if env_bin:
        candidate = Path(env_bin).expanduser().resolve()
        if candidate.is_file():
            return candidate
        raise FileNotFoundError(f"FY_BIN points to missing executable: {candidate}")

    repo_root = Path(__file__).resolve().parents[2]
    for rel in ("target/release/fy", "target/debug/fy"):
        candidate = repo_root / rel
        if candidate.is_file():
            return candidate

    found = shutil.which("fy")
    if found:
        return Path(found).resolve()

    raise FileNotFoundError(
        "Could not locate `fy` executable (checked explicit path, $FY_BIN, "
        f"{repo_root}/target/{{release,debug}}/fy, and $PATH)"
    )


def _format_cli_override(key: str, value: Any) -> list[str]:
    flag = key if key.startswith("--") else f"--{key}"
    if isinstance(value, bool):
        return [flag, "true" if value else "false"]
    if isinstance(value, (list, tuple)):
        return [flag, json.dumps(value, separators=(",", ":"))]
    return [flag, str(value)]


def _parse_stage(stderr: str) -> tuple[str | None, str]:
    for line in reversed(stderr.splitlines()):
        stripped = line.strip()
        if stripped.startswith("fy "):
            m = _STAGE_RE.search(stripped)
            if m:
                return m.group(1), m.group(2)
            return None, stripped
    for line in reversed(stderr.splitlines()):
        if line.strip():
            return None, line.strip()
    return None, "fy command failed"


def _load_record_dir(out_dir: Path, mode: str, stdout: str, stderr: str) -> FyResult:
    return FyResult.from_record_dir(out_dir, mode=mode, stdout=stdout, stderr=stderr)


def _result_from_native_payload(
    data: dict[str, Any],
    mode: str,
    record_dir: Path | None,
) -> FyResult:
    plan = data.get("plan") or {}
    record = data.get("record") or {}
    outputs = data.get("outputs") or {}
    run_state = str(data.get("run_state") or record.get("run_state") or "unknown")
    return FyResult(
        mode=mode,
        record_dir=record_dir,
        plan=plan,
        record=record,
        outputs=outputs,
        scalars=extract_scalars(record, outputs),
        run_state=run_state,
        stdout="",
        stderr="",
    )


class FyClient:
    """Thin client over in-process ``fylite._native`` (FYO/JSON-LD) or native ``fy`` CLI."""

    def __init__(
        self,
        fy_bin: str | os.PathLike[str] | None = None,
        *,
        backend: Literal["auto", "native", "cli"] | None = None,
        facts: list[str] | None = None,
        kernel: str | os.PathLike[str] | None = None,
        workdir: str | os.PathLike[str] | None = None,
    ) -> None:
        chosen = backend or os.environ.get("FYLITE_BACKEND", "").strip().lower() or "auto"
        if chosen not in ("auto", "native", "cli"):
            raise ValueError(f"Unsupported backend {chosen!r}; expected 'auto', 'native', or 'cli'")
        if chosen == "native" and _NATIVE is None:
            raise FyError(
                "fylite._native extension is unavailable; build it via `cargo build --release -p fy-py`",
                returncode=1,
            )

        self._requested_backend = chosen
        self._explicit_fy_bin = fy_bin
        self._resolved_fy_bin: Path | None = (
            resolve_fy_binary(fy_bin) if fy_bin is not None else None
        )
        self.facts = list(facts or [])
        self.kernel = str(kernel) if kernel is not None else None
        self.workdir = Path(workdir) if workdir is not None else None
        self._host_proc: subprocess.Popen[str] | None = None

    @property
    def backend(self) -> str:
        """Active backend name: ``'native'`` or ``'cli'``."""
        return "native" if self._use_native() else "cli"

    @property
    def fy_bin(self) -> Path:
        """Lazily resolved path to the ``fy`` CLI binary."""
        if self._resolved_fy_bin is None:
            self._resolved_fy_bin = resolve_fy_binary(self._explicit_fy_bin)
        return self._resolved_fy_bin

    def _use_native(self) -> bool:
        if self._requested_backend == "cli":
            return False
        if self._requested_backend == "native":
            return True
        # Auto mode prefers in-process PyO3 when compiled & no custom CLI/kernel override is requested.
        return _NATIVE is not None and self._explicit_fy_bin is None and self.kernel is None

    def _env(self) -> dict[str, str]:
        env = dict(os.environ)
        env["FY_NO_BANNER"] = "1"
        return env

    def _facts_flags(self) -> list[str]:
        flags: list[str] = []
        for f in self.facts:
            flags.extend(["--facts", f])
        return flags

    def _kernel_flags(self) -> list[str]:
        return ["--kernel", self.kernel] if self.kernel is not None else []

    def _run_cli(
        self, argv: list[str], *, check: bool = True
    ) -> subprocess.CompletedProcess[str]:
        cmd = [str(self.fy_bin), "--nobanner", *argv]
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            env=self._env(),
            cwd=self.workdir,
            check=False,
        )
        if check and proc.returncode != 0:
            stage, msg = _parse_stage(proc.stderr or proc.stdout)
            raise FyError(
                f"fy command exited with code {proc.returncode}: {msg}",
                returncode=proc.returncode,
                command=cmd,
                stage=stage,
                stderr=proc.stderr,
                stdout=proc.stdout,
            )
        return proc

    def _run_json(self, argv: list[str]) -> Any:
        proc = self._run_cli(argv, check=True)
        try:
            return json.loads(proc.stdout)
        except json.JSONDecodeError as exc:
            raise FyError(
                f"Expected JSON on stdout from `fy {' '.join(argv[:2])}`: {exc}",
                returncode=proc.returncode,
                command=[str(self.fy_bin), "--nobanner", *argv],
                stderr=proc.stderr,
                stdout=proc.stdout,
            ) from exc

    # ── Persistent `fy serve stdio` / in-process FYO dispatch bridge ─────────

    def open_host(self) -> FyClient:
        """Start (or reuse) a persistent `fy serve stdio` JSON-lines subprocess (no-op on native)."""
        if self._use_native():
            return self
        if self._host_proc is not None and self._host_proc.poll() is None:
            return self
        cmd = [str(self.fy_bin), "--nobanner", "serve", "stdio"]
        self._host_proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            bufsize=1,
            env=self._env(),
            cwd=self.workdir,
        )
        return self

    def close(self) -> None:
        """Close the persistent `fy serve stdio` subprocess if running."""
        proc = self._host_proc
        self._host_proc = None
        if proc is None:
            return
        try:
            if proc.stdin and not proc.stdin.closed:
                proc.stdin.close()
            try:
                proc.wait(timeout=5.0)
            except subprocess.TimeoutExpired:
                proc.terminate()
                proc.wait(timeout=2.0)
        finally:
            for stream in (proc.stdin, proc.stdout, proc.stderr):
                if stream is not None and not stream.closed:
                    try:
                        stream.close()
                    except OSError:
                        pass

    def __enter__(self) -> FyClient:
        return self.open_host()

    def __exit__(self, *_exc: object) -> None:
        self.close()

    def host_call(self, operation: str, **payload: Any) -> Any:
        """Dispatch one FYO operation (in-process via ``_native`` or over ``fy serve stdio``)."""
        req = {"operation": operation, **payload}
        if self._use_native():
            assert _NATIVE is not None
            try:
                raw = _NATIVE.dispatch(json.dumps(req, separators=(",", ":")))
            except Exception as exc:
                raise FyError(
                    f"fylite._native rejected `{operation}`: {exc}",
                    returncode=1,
                    command=["fylite._native.dispatch", operation],
                    stage="host",
                    stderr=str(exc),
                ) from exc
            return json.loads(raw)

        proc = self.open_host()._host_proc
        if proc is None or proc.stdin is None or proc.stdout is None:
            raise FyError("Failed to attach stdin/stdout pipes to `fy serve stdio`")

        proc.stdin.write(json.dumps(req, separators=(",", ":")) + "\n")
        proc.stdin.flush()

        line = proc.stdout.readline()
        if not line:
            stderr = proc.stderr.read() if proc.stderr else ""
            rc = proc.poll() if proc.poll() is not None else 1
            raise FyError(
                f"`fy serve stdio` closed unexpectedly during `{operation}`: {stderr.strip()}",
                returncode=rc,
                command=[str(self.fy_bin), "--nobanner", "serve", "stdio"],
                stderr=stderr,
            )

        reply = json.loads(line)
        if not reply.get("ok"):
            raise FyError(
                f"`fy serve stdio` rejected `{operation}`: {reply.get('error', 'unknown error')}",
                returncode=1,
                command=[str(self.fy_bin), "--nobanner", "serve", "stdio"],
                stage="host",
                stderr=str(reply.get("error", "")),
                stdout=line,
            )
        return reply.get("result")

    def identity(self) -> dict[str, Any]:
        """Query kernel/interface identity and digests."""
        result = self.host_call("identity")
        if not isinstance(result, dict):
            raise FyError("Unexpected non-object response from `identity`")
        return result

    # ── Discovery & Pre-flight Validation ────────────────────────────────

    def version(self) -> str:
        """Return version metadata string."""
        if self._use_native():
            caps = self.doctor()
            return f"fy_py {caps.get('version', '0.0.1')} ({caps.get('spdata_identity', '')})"
        return self._run_cli(["--version"]).stdout.strip()

    def doctor(self) -> dict[str, Any]:
        """Run pre-flight environment/capability checks."""
        if self._use_native():
            assert _NATIVE is not None
            try:
                return json.loads(_NATIVE.capabilities())
            except Exception as exc:
                raise FyError(f"fylite._native.capabilities failed: {exc}", returncode=1) from exc
        return self._run_json(["doctor", *self._facts_flags(), *self._kernel_flags(), "--json"])

    def validate(
        self,
        *,
        device: str | dict[str, Any] | None = None,
        plan: str | os.PathLike[str] | dict[str, Any] | None = None,
        observations: str | os.PathLike[str] | dict[str, Any] | None = None,
        cert: str | os.PathLike[str] | dict[str, Any] | None = None,
        require_circuit: bool = False,
        require_magnetics: bool = False,
    ) -> dict[str, Any]:
        """Validate device/plan/observations/certificate and return a structured report."""
        if self._use_native():
            assert _NATIVE is not None
            checks: list[tuple[str, str]] = []
            if device is not None:
                payload = json.dumps(device) if isinstance(device, dict) else str(device)
                checks.append(("device", payload))
            if plan is not None:
                payload = json.dumps(plan) if isinstance(plan, dict) else str(plan)
                checks.append(("plan", payload))
            if observations is not None:
                payload = json.dumps(observations) if isinstance(observations, dict) else str(observations)
                checks.append(("observations", payload))
            if cert is not None:
                payload = json.dumps(cert) if isinstance(cert, dict) else str(cert)
                checks.append(("cert", payload))
            if not checks:
                raise FyError("validate requires at least one of device, plan, observations, or cert")

            opts = {
                "require_circuit": require_circuit,
                "require_magnetics": require_magnetics,
            }
            if self.facts:
                opts["facts"] = self.facts
            opts_json = json.dumps(opts, separators=(",", ":"))

            merged_errors: list[str] = []
            merged_warnings: list[str] = []
            merged_details: dict[str, Any] = {}
            all_ok = True
            for kind, payload in checks:
                try:
                    rep = json.loads(_NATIVE.validate(kind, payload, opts_json))
                except Exception as exc:
                    raise FyError(
                        f"fylite._native.validate({kind!r}) failed: {exc}",
                        returncode=1,
                        stage="validate",
                    ) from exc
                all_ok = all_ok and bool(rep.get("ok"))
                merged_errors.extend(rep.get("errors") or [])
                merged_warnings.extend(rep.get("warnings") or [])
                if isinstance(rep.get("details"), dict):
                    merged_details.update(rep["details"])
            return {
                "ok": all_ok,
                "errors": merged_errors,
                "warnings": merged_warnings,
                "details": merged_details,
            }

        argv = ["validate", *self._facts_flags(), "--json"]
        if device is not None:
            argv.extend(["--device", str(device)])
        if plan is not None:
            argv.extend(["--plan", str(plan)])
        if observations is not None:
            argv.extend(["--observations", str(observations)])
        if cert is not None:
            argv.extend(["--cert", str(cert)])
        if require_circuit:
            argv.append("--require-circuit")
        if require_magnetics:
            argv.append("--require-magnetics")

        proc = self._run_cli(argv, check=False)
        if proc.stdout.strip():
            try:
                return json.loads(proc.stdout)
            except json.JSONDecodeError:
                pass
        stage, msg = _parse_stage(proc.stderr or proc.stdout)
        raise FyError(
            f"fy validate exited with code {proc.returncode}: {msg}",
            returncode=proc.returncode,
            command=[str(self.fy_bin), "--nobanner", *argv],
            stage=stage,
            stderr=proc.stderr,
            stdout=proc.stdout,
        )

    def list(self, kind: str = "devices") -> Any:
        """Discover read-only resources (`fy list <kind> --json`)."""
        if kind == "devices":
            if self._use_native():
                caps = self.doctor()
                return [
                    {"id": slug, "description": slug, "card": True, "manifest": False}
                    for slug in caps.get("builtin_devices", [])
                ]
            return self._run_json(["list", "devices", *self._facts_flags(), "--json"])
        return self._run_json(["list", kind, "--json"])

    def data(self, action: str, *args: Any, **kwargs: Any) -> Any:
        """Data, record-loading, and device-asset entrypoint (`fy data`)."""
        if action == "load":
            target = args[0] if args else kwargs.pop("record_dir", None)
            if target is None:
                raise TypeError("data('load', record_dir) requires a record directory path")
            mode = str(kwargs.pop("mode", "loaded"))
            if kwargs:
                raise TypeError(f"Unexpected keyword arguments for data('load'): {', '.join(kwargs)}")
            return FyResult.from_record_dir(target, mode=mode)

        if action == "toml":
            target = args[0] if args else kwargs.pop("path", None)
            if target is None:
                raise TypeError("data('toml', path) requires a TOML file path")
            if kwargs:
                raise TypeError(f"Unexpected keyword arguments for data('toml'): {', '.join(kwargs)}")
            return tomllib.loads(Path(target).read_text(encoding="utf-8"))

        argv = ["data", action, *(str(a) for a in args)]
        for key, value in kwargs.items():
            if isinstance(value, bool):
                if value:
                    argv.append(f"--{key.replace('_', '-')}")
            elif value is not None:
                argv.extend([f"--{key.replace('_', '-')}", str(value)])
        proc = self._run_cli(argv, check=True)
        txt = proc.stdout.strip()
        if txt.startswith(("{", "[")):
            try:
                return json.loads(txt)
            except json.JSONDecodeError:
                pass
        return proc.stdout

    def serve(self, transport: str = "stdio") -> FyClient:
        """Open a persistent service session (`fy serve <transport>`)."""
        if transport == "stdio":
            return self.open_host()
        raise ValueError(
            f"Unsupported serve transport {transport!r} in Python SDK; expected 'stdio'"
        )

    def help(self, topic: str | None = None) -> str:
        """Return six-verbs + help usage documentation."""
        if topic is not None:
            clean = topic.strip().lower()
            if clean in HELP_TOPICS:
                return HELP_TOPICS[clean]
            if clean in RETIRED_API:
                return f"{clean!r} was retired: {RETIRED_API[clean]}"
            raise KeyError(
                f"Unknown help topic {topic!r}; expected one of {', '.join(HELP_TOPICS)}"
            )
        lines = [
            "FyLite Python SDK (six verbs + help):",
            *[f"  {HELP_TOPICS[k].splitlines()[0]}" for k in ("run", "data", "list", "validate", "doctor", "serve", "help")],
        ]
        return "\n".join(lines)

    # ── Simulation & Reconstruction Modes ────────────────────────────────

    def _compile_or_load_plan_native(
        self,
        target: str,
        *,
        device: str | None,
        overrides: dict[str, Any] | None,
    ) -> tuple[str, Path | None] | None:
        assert _NATIVE is not None
        ov = dict(overrides or {})
        if self.facts:
            ov["facts"] = self.facts
        ov_json = json.dumps(ov, separators=(",", ":")) if ov else None

        if target in ("0d-design", "1.5d-evolve", "fixed-boundary", "reconstruct"):
            plan_json = _NATIVE.compile_l1(target, "mode", device, ov_json)
            return plan_json, self.workdir

        path = Path(target)
        if path.is_file():
            ext = path.suffix.lower()
            text = path.read_text(encoding="utf-8")
            if ext == ".toml":
                return _NATIVE.compile_l1(text, "toml", device, ov_json), path.parent
            if ext in (".yaml", ".yml") and not ("prescribes_code" in text or "@type" in text):
                return _NATIVE.compile_l1(text, "yaml", device, ov_json), path.parent
            if ext in (".jsonld", ".json") and not overrides and device is None:
                return text, path.parent

        return None

    def _execute_run(
        self,
        target: str,
        *,
        mode_label: str,
        device: str | None = None,
        record_dir: str | os.PathLike[str] | None = None,
        dry_run: bool = False,
        snapshot_every: float | None = None,
        resume: str | os.PathLike[str] | None = None,
        extra_flags: list[str] | None = None,
        overrides: dict[str, Any] | None = None,
    ) -> FyResult:
        can_native = (
            self._use_native()
            and snapshot_every is None
            and resume is None
            and not extra_flags
        )
        if can_native:
            try:
                compiled = self._compile_or_load_plan_native(
                    target, device=device, overrides=overrides
                )
            except Exception as exc:
                raise FyError(
                    f"fylite._native compile failed for `{target}`: {exc}",
                    returncode=1,
                    command=["fylite._native.compile_l1", target],
                    stage="compose",
                    stderr=str(exc),
                ) from exc

            if compiled is not None:
                plan_jsonld, base_dir = compiled
                plan_obj = json.loads(plan_jsonld)
                if dry_run:
                    return FyResult(
                        mode=mode_label,
                        record_dir=None,
                        plan=plan_obj,
                        record={},
                        outputs={},
                        scalars={},
                        run_state="dry-run",
                        stdout="",
                        stderr="",
                    )

                assert _NATIVE is not None
                out_dir_str = str(Path(record_dir)) if record_dir is not None else None
                base_dir_str = str(base_dir) if base_dir is not None else None
                try:
                    raw = _NATIVE.run_plan(plan_jsonld, out_dir_str, base_dir_str)
                except Exception as exc:
                    raise FyError(
                        f"fylite._native.run_plan failed: {exc}",
                        returncode=1,
                        command=["fylite._native.run_plan", target],
                        stage="kernel",
                        stderr=str(exc),
                    ) from exc

                payload = json.loads(raw)
                rec_path = Path(record_dir) if record_dir is not None else None
                if payload.get("refused") or payload.get("run_state") != "succeeded":
                    raise FyError(
                        f"native execution `{mode_label}` refused: {payload.get('error')}",
                        returncode=1,
                        command=["fylite._native.run_plan", target],
                        stage="kernel",
                        stderr=str(payload.get("error") or ""),
                        record=payload.get("record"),
                    )
                return _result_from_native_payload(payload, mode_label, rec_path)

        # CLI fallback (or snapshot/resume/legacy flags)
        argv = ["run", target, *self._facts_flags(), *self._kernel_flags()]
        if device is not None:
            argv.extend(["--device", device])
        if snapshot_every is not None:
            argv.extend(["--snapshot-every", str(snapshot_every)])
        if resume is not None:
            argv.extend(["--resume", str(resume)])
        if extra_flags:
            argv.extend(extra_flags)
        if overrides:
            for key, value in overrides.items():
                argv.extend(_format_cli_override(key, value))

        if dry_run:
            argv.extend(["--dry-run", "--json"])
            proc = self._run_cli(argv, check=True)
            plan = json.loads(proc.stdout)
            return FyResult(
                mode=mode_label,
                record_dir=None,
                plan=plan,
                record={},
                outputs={},
                scalars={},
                run_state="dry-run",
                stdout=proc.stdout,
                stderr=proc.stderr,
            )

        out_dir = (
            Path(record_dir)
            if record_dir is not None
            else Path(tempfile.mkdtemp(prefix=f"fy-{mode_label}-"))
        )
        out_dir.mkdir(parents=True, exist_ok=True)
        argv.extend(["--quiet", "--record", str(out_dir)])
        proc = self._run_cli(argv, check=True)
        return _load_record_dir(out_dir, mode_label, proc.stdout, proc.stderr)

    def run(
        self,
        target: str | os.PathLike[str],
        *args: Any,
        device: str | None = None,
        record_dir: str | os.PathLike[str] | None = None,
        dry_run: bool = False,
        snapshot_every: float | None = None,
        resume: str | os.PathLike[str] | None = None,
        observations: str | os.PathLike[str] | None = None,
        shot: int | None = None,
        time: float | str | None = None,
        **overrides: Any,
    ) -> FyResult | dict[str, Any]:
        """Single calculation execution entrypoint (`fy run <target>`)."""
        target_str = str(target).strip()
        if target_str.startswith("eq "):
            target_str = f"eq/{target_str[3:].strip()}"
        elif target_str.startswith("diag "):
            target_str = f"diag/{target_str[5:].strip()}"
        elif target_str in ("design/0d", "design 0d"):
            target_str = "0d-design"
        elif target_str in ("pulse/1.5d", "pulse 1.5d"):
            target_str = "1.5d-evolve"

        if target_str == "eq/solovev":
            if args:
                raise TypeError("run('eq/solovev', ...) takes no positional arguments")
            nr = int(overrides.pop("nr", 65))
            method = str(overrides.pop("method", "uniform_fdm"))
            stop_after = overrides.pop("stop_after", None)
            resume_from = overrides.pop("resume_from", None)
            if overrides:
                raise TypeError(f"Unexpected overrides for 'eq/solovev': {', '.join(overrides)}")
            manifest, out_dir = self._run_eq_solovev(
                nr=nr,
                method=method,
                record_dir=record_dir,
                stop_after=stop_after,
                resume_from=resume_from,
            )
            return self._wrap_eq_result(out_dir, "eq/solovev", manifest)

        if target_str == "eq/reconstruct":
            cfg = args[0] if args else overrides.pop("config", overrides.pop("bundle", None))
            if cfg is None:
                raise TypeError("run('eq/reconstruct', config_or_bundle, ...) requires a config or bundle")
            if len(args) > 1:
                raise TypeError("run('eq/reconstruct', ...) takes at most one positional argument")
            stop_after = overrides.pop("stop_after", None)
            resume_from = overrides.pop("resume_from", None)
            if overrides:
                raise TypeError(f"Unexpected overrides for 'eq/reconstruct': {', '.join(overrides)}")
            manifest, out_dir = self._run_eq_reconstruct(
                cfg,
                device=device,
                record_dir=record_dir,
                stop_after=stop_after,
                resume_from=resume_from,
            )
            return self._wrap_eq_result(out_dir, "eq/reconstruct", manifest)

        if target_str in ("eq/inspect", "inspect"):
            rec = args[0] if args else record_dir
            if rec is None:
                raise TypeError("run('eq/inspect', record_dir, ...) requires a record_dir")
            if len(args) > 1:
                raise TypeError("run('eq/inspect', ...) takes at most one positional argument")
            stage = overrides.pop("stage", None)
            channel = overrides.pop("channel", None)
            compare = overrides.pop("compare", None)
            if overrides:
                raise TypeError(f"Unexpected overrides for 'eq/inspect': {', '.join(overrides)}")
            return self._run_eq_inspect(rec, stage=stage, channel=channel, compare=compare)

        if target_str.startswith("diag/"):
            subcommand = target_str.removeprefix("diag/")
            req = args[0] if args else overrides.pop("request", None)
            if req is None:
                raise TypeError(f"run({target_str!r}, request_or_path, ...) requires a request")
            if len(args) > 1:
                raise TypeError(f"run({target_str!r}, ...) takes at most one positional argument")
            if overrides:
                raise TypeError(f"Unexpected overrides for {target_str!r}: {', '.join(overrides)}")
            return self._run_diag(subcommand, req, record_dir=record_dir)

        if args:
            raise TypeError(f"run({target_str!r}, ...) takes no extra positional arguments")

        extra_flags: _py_list[str] = []
        if observations is not None:
            extra_flags.extend(["--input", str(observations)])
        if shot is not None:
            extra_flags.extend(["--shot", str(shot)])
        if time is not None:
            extra_flags.extend(["--time", str(time)])

        path = Path(target_str)
        mode_label = (
            path.stem
            if target_str not in ("0d-design", "1.5d-evolve", "fixed-boundary", "reconstruct")
            and path.is_file()
            else target_str
        )
        return self._execute_run(
            target_str,
            mode_label=mode_label,
            device=device,
            record_dir=record_dir,
            dry_run=dry_run,
            snapshot_every=snapshot_every,
            resume=resume,
            extra_flags=extra_flags or None,
            overrides=overrides,
        )

    def _wrap_eq_result(
        self, out_dir: Path, mode: str, manifest: dict[str, Any]
    ) -> FyResult:
        res = FyResult.from_record_dir(out_dir, mode=mode)
        res.record["eq_manifest"] = manifest
        if isinstance(manifest.get("trust_badge"), dict):
            res.record.setdefault("fylite:trust_badge", manifest["trust_badge"])
        if manifest.get("run_state"):
            res.run_state = str(manifest["run_state"])
        return res

    # ── Native FYO Equilibrium Workflows (`fy run eq`) ───────────────────

    def _run_eq_solovev(
        self,
        *,
        nr: int = 65,
        method: str = "uniform_fdm",
        record_dir: str | os.PathLike[str] | None = None,
        stop_after: str | None = None,
        resume_from: str | os.PathLike[str] | None = None,
    ) -> tuple[dict[str, Any], Path]:
        """Run analytic Solov'ev fixed-boundary equilibrium (`fy run eq solovev`)."""
        out_dir = Path(record_dir) if record_dir is not None else Path(tempfile.mkdtemp(prefix="fy-eq-solovev-"))
        out_dir.mkdir(parents=True, exist_ok=True)
        if self._use_native():
            assert _NATIVE is not None
            req = {
                "nr": nr,
                "method": method,
                "stop_after": stop_after,
                "resume_from": str(resume_from) if resume_from is not None else None,
            }
            if self.facts:
                req["facts"] = self.facts
            try:
                return json.loads(_NATIVE.run_eq("solovev", json.dumps(req), str(out_dir))), out_dir
            except Exception as exc:
                raise FyError(f"eq/solovev failed: {exc}", returncode=1, stage="eq") from exc

        argv = ["run", "eq", "solovev", "--nr", str(nr), "--method", method, "--record", str(out_dir), "--json"]
        if stop_after is not None:
            argv.extend(["--stop-after", stop_after])
        if resume_from is not None:
            argv.extend(["--resume-from", str(resume_from)])
        return self._run_json(argv), out_dir

    def _run_eq_reconstruct(
        self,
        config_or_bundle: str | os.PathLike[str] | dict[str, Any],
        *,
        device: str | None = None,
        record_dir: str | os.PathLike[str] | None = None,
        stop_after: str | None = None,
        resume_from: str | os.PathLike[str] | None = None,
    ) -> tuple[dict[str, Any], Path]:
        """Run staged FYO equilibrium reconstruction (`fy run eq reconstruct`)."""
        out_dir = Path(record_dir) if record_dir is not None else Path(tempfile.mkdtemp(prefix="fy-eq-recon-"))
        out_dir.mkdir(parents=True, exist_ok=True)
        if self._use_native():
            assert _NATIVE is not None
            req: dict[str, Any] = {
                "device": device,
                "stop_after": stop_after,
                "resume_from": str(resume_from) if resume_from is not None else None,
            }
            if isinstance(config_or_bundle, dict):
                req["bundle"] = config_or_bundle
            else:
                req["config_path"] = str(config_or_bundle)
            if self.facts:
                req["facts"] = self.facts
            try:
                return json.loads(_NATIVE.run_eq("reconstruct", json.dumps(req), str(out_dir))), out_dir
            except Exception as exc:
                raise FyError(f"eq/reconstruct failed: {exc}", returncode=1, stage="eq") from exc

        tmp_cfg: Path | None = None
        if isinstance(config_or_bundle, dict):
            fd, raw = tempfile.mkstemp(prefix="fy-eq-bundle-", suffix=".json")
            os.close(fd)
            tmp_cfg = Path(raw)
            tmp_cfg.write_text(json.dumps(config_or_bundle), encoding="utf-8")
            cfg_path = str(tmp_cfg)
        else:
            cfg_path = str(config_or_bundle)
        try:
            argv = ["run", "eq", "reconstruct", "--config", cfg_path, "--record", str(out_dir), "--json"]
            if device is not None:
                argv.extend(["--device", device])
            if stop_after is not None:
                argv.extend(["--stop-after", stop_after])
            if resume_from is not None:
                argv.extend(["--resume-from", str(resume_from)])
            return self._run_json(argv), out_dir
        finally:
            if tmp_cfg is not None and tmp_cfg.exists():
                tmp_cfg.unlink()

    def _run_eq_inspect(
        self,
        record_dir: str | os.PathLike[str],
        *,
        stage: str | None = None,
        channel: str | None = None,
        compare: str | os.PathLike[str] | None = None,
    ) -> dict[str, Any]:
        """Inspect verified stages, channel audits, or diff two EQ runs (`fy run eq inspect`)."""
        if self._use_native():
            assert _NATIVE is not None
            req = {
                "stage": stage,
                "channel": channel,
                "compare": str(compare) if compare is not None else None,
            }
            try:
                return json.loads(_NATIVE.run_eq("inspect", json.dumps(req), str(record_dir)))
            except Exception as exc:
                raise FyError(f"eq/inspect failed: {exc}", returncode=1, stage="eq") from exc

        argv = ["run", "eq", "inspect", "--record", str(record_dir), "--json"]
        if stage is not None:
            argv.extend(["--stage", stage])
        if channel is not None:
            argv.extend(["--channel", channel])
        if compare is not None:
            argv.extend(["--compare", str(compare)])
        return self._run_json(argv)

    # ── Diagnostics / Assimilation / UQ (`fy run diag`) ──────────────────

    def _run_diag(
        self,
        subcommand: str,
        request_or_path: dict[str, Any] | str | os.PathLike[str],
        *,
        record_dir: str | os.PathLike[str] | None = None,
    ) -> FyResult | dict[str, Any]:
        # If caller passes an L2 spo:ComputationPlan directly, execute via _native.run_plan.
        if self._use_native() and subcommand in ("assimilate", "uq"):
            plan_obj: dict[str, Any] | None = None
            base_dir: Path | None = None
            if isinstance(request_or_path, dict) and request_or_path.get("@type") == "spo:ComputationPlan":
                plan_obj = request_or_path
                base_dir = self.workdir
            elif isinstance(request_or_path, (str, os.PathLike)) and Path(request_or_path).is_file():
                p = Path(request_or_path)
                try:
                    loaded = json.loads(p.read_text(encoding="utf-8"))
                    if isinstance(loaded, dict) and loaded.get("@type") == "spo:ComputationPlan":
                        plan_obj = loaded
                        base_dir = p.parent
                except Exception:
                    pass
            if plan_obj is not None:
                assert _NATIVE is not None
                out_dir_str = str(Path(record_dir)) if record_dir is not None else None
                raw = _NATIVE.run_plan(
                    json.dumps(plan_obj),
                    out_dir_str,
                    str(base_dir) if base_dir is not None else None,
                )
                payload = json.loads(raw)
                return _result_from_native_payload(
                    payload,
                    f"diag-{subcommand}",
                    Path(record_dir) if record_dir is not None else None,
                )

        tmp_file: Path | None = None
        if isinstance(request_or_path, dict):
            fd, raw = tempfile.mkstemp(prefix=f"fy-diag-{subcommand}-", suffix=".json")
            os.close(fd)
            tmp_file = Path(raw)
            tmp_file.write_text(json.dumps(request_or_path), encoding="utf-8")
            req_path = tmp_file
        else:
            req_path = Path(request_or_path)

        try:
            if subcommand in ("assimilate", "uq", "reconstruct"):
                out_dir = (
                    Path(record_dir)
                    if record_dir is not None
                    else Path(tempfile.mkdtemp(prefix=f"fy-diag-{subcommand}-"))
                )
                out_dir.mkdir(parents=True, exist_ok=True)
                proc = self._run_cli(
                    ["run", "diag", subcommand, str(req_path), "--out", str(out_dir)],
                    check=True,
                )
                return _load_record_dir(out_dir, f"diag-{subcommand}", proc.stdout, proc.stderr)
            proc = self._run_cli(["run", "diag", subcommand, str(req_path)], check=True)
            return json.loads(proc.stdout)
        finally:
            if tmp_file is not None and tmp_file.exists():
                tmp_file.unlink()

    def __getattr__(self, name: str) -> Any:
        if name in RETIRED_API:
            raise AttributeError(
                f"FyClient.{name} was retired (six verbs + help); "
                f"{RETIRED_API[name]}"
            )
        raise AttributeError(f"{type(self).__name__!r} object has no attribute {name!r}")

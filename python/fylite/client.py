"""Stdlib-only Python 3.14 client wrapping the native `fy` CLI and `fy host` JSON-lines bridge."""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
from typing import Any

from .result import FyError, FyResult, extract_scalars

_STAGE_RE = re.compile(r"\[([a-zA-Z0-9_-]+)\]\s*(.+)")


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
    plan_path = out_dir / "plan.jsonld"
    rec_path = out_dir / "record.jsonld"
    plan = json.loads(plan_path.read_text(encoding="utf-8")) if plan_path.is_file() else {}
    record = json.loads(rec_path.read_text(encoding="utf-8")) if rec_path.is_file() else {}

    outputs: dict[str, dict[str, Any]] = {}
    for file in sorted(out_dir.glob("*.fyo.jsonld")):
        stem = file.name.removesuffix(".fyo.jsonld")
        outputs[stem] = json.loads(file.read_text(encoding="utf-8"))

    run_state = str(record.get("run_state") or "unknown")
    return FyResult(
        mode=mode,
        record_dir=out_dir,
        plan=plan,
        record=record,
        outputs=outputs,
        scalars=extract_scalars(record, outputs),
        run_state=run_state,
        stdout=stdout,
        stderr=stderr,
    )


class FyClient:
    """Thin client over the native Rust `fy` binary and `fy host` JSON-lines transport."""

    def __init__(
        self,
        fy_bin: str | os.PathLike[str] | None = None,
        *,
        facts: list[str] | None = None,
        kernel: str | os.PathLike[str] | None = None,
        workdir: str | os.PathLike[str] | None = None,
    ) -> None:
        self.fy_bin = resolve_fy_binary(fy_bin)
        self.facts = list(facts or [])
        self.kernel = str(kernel) if kernel is not None else None
        self.workdir = Path(workdir) if workdir is not None else None
        self._host_proc: subprocess.Popen[str] | None = None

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

    # ── Persistent `fy host` JSON-lines transport ────────────────────────

    def open_host(self) -> FyClient:
        """Start (or reuse) a persistent `fy host` JSON-lines subprocess."""
        if self._host_proc is not None and self._host_proc.poll() is None:
            return self
        cmd = [str(self.fy_bin), "--nobanner", "host"]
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
        """Close the persistent `fy host` subprocess if running."""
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
        """Send one JSON-line request to `fy host` and return `result` (or raise `FyError`)."""
        proc = self.open_host()._host_proc
        if proc is None or proc.stdin is None or proc.stdout is None:
            raise FyError("Failed to attach stdin/stdout pipes to `fy host`")

        req = {"operation": operation, **payload}
        proc.stdin.write(json.dumps(req, separators=(",", ":")) + "\n")
        proc.stdin.flush()

        line = proc.stdout.readline()
        if not line:
            stderr = proc.stderr.read() if proc.stderr else ""
            rc = proc.poll() if proc.poll() is not None else 1
            raise FyError(
                f"`fy host` closed unexpectedly during `{operation}`: {stderr.strip()}",
                returncode=rc,
                command=[str(self.fy_bin), "--nobanner", "host"],
                stderr=stderr,
            )

        reply = json.loads(line)
        if not reply.get("ok"):
            raise FyError(
                f"`fy host` rejected `{operation}`: {reply.get('error', 'unknown error')}",
                returncode=1,
                command=[str(self.fy_bin), "--nobanner", "host"],
                stage="host",
                stderr=str(reply.get("error", "")),
                stdout=line,
            )
        return reply.get("result")

    def identity(self) -> dict[str, Any]:
        """Query kernel/interface identity and digests over `fy host`."""
        result = self.host_call("identity")
        if not isinstance(result, dict):
            raise FyError("Unexpected non-object response from `fy host` identity")
        return result

    # ── Discovery & Pre-flight Validation ────────────────────────────────

    def version(self) -> str:
        """Return `fy --version` string."""
        return self._run_cli(["--version"]).stdout.strip()

    def doctor(self) -> dict[str, Any]:
        """Run `fy doctor --json` pre-flight environment checks."""
        return self._run_json(["doctor", *self._facts_flags(), *self._kernel_flags(), "--json"])

    def validate(
        self,
        *,
        device: str | None = None,
        plan: str | os.PathLike[str] | None = None,
        observations: str | os.PathLike[str] | None = None,
        require_circuit: bool = False,
        require_magnetics: bool = False,
    ) -> dict[str, Any]:
        """Run `fy validate --json` and return its structured validation report."""
        argv = ["validate", *self._facts_flags(), "--json"]
        if device is not None:
            argv.extend(["--device", device])
        if plan is not None:
            argv.extend(["--plan", str(plan)])
        if observations is not None:
            argv.extend(["--observations", str(observations)])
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

    def list_devices(self) -> list[dict[str, Any]]:
        """List discoverable built-in and facts devices via `fy list devices --json`."""
        return self._run_json(["list", "devices", *self._facts_flags(), "--json"])

    def list_scenarios(self) -> list[dict[str, Any]]:
        """List legacy scenario templates via `fy list scenarios --json`."""
        return self._run_json(["list", "scenarios", "--json"])

    def load_toml_config(self, path: str | os.PathLike[str]) -> dict[str, Any]:
        """Parse an L1 TOML configuration file using Python 3.14 stdlib `tomllib`."""
        p = Path(path)
        return tomllib.loads(p.read_text(encoding="utf-8"))

    # ── Simulation & Reconstruction Modes ────────────────────────────────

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

    def design_0d(
        self,
        device: str = "generic-d",
        *,
        record_dir: str | os.PathLike[str] | None = None,
        dry_run: bool = False,
        snapshot_every: float | None = None,
        resume: str | os.PathLike[str] | None = None,
        **overrides: Any,
    ) -> FyResult:
        """Run `0d-design` (`code/universal_pulse`, tier=`fast`) with SI-unit overrides."""
        return self._execute_run(
            "0d-design",
            mode_label="0d-design",
            device=device,
            record_dir=record_dir,
            dry_run=dry_run,
            snapshot_every=snapshot_every,
            resume=resume,
            overrides=overrides,
        )

    def evolve_15d(
        self,
        device: str = "generic-d",
        *,
        record_dir: str | os.PathLike[str] | None = None,
        dry_run: bool = False,
        snapshot_every: float | None = None,
        resume: str | os.PathLike[str] | None = None,
        **overrides: Any,
    ) -> FyResult:
        """Run `1.5d-evolve` (`code/universal_pulse`, tier=`normal`) with SI-unit overrides."""
        return self._execute_run(
            "1.5d-evolve",
            mode_label="1.5d-evolve",
            device=device,
            record_dir=record_dir,
            dry_run=dry_run,
            snapshot_every=snapshot_every,
            resume=resume,
            overrides=overrides,
        )

    def reconstruct(
        self,
        device: str = "generic-d",
        *,
        observations: str | os.PathLike[str] | None = None,
        shot: int | None = None,
        time: float | str | None = None,
        record_dir: str | os.PathLike[str] | None = None,
        dry_run: bool = False,
        **overrides: Any,
    ) -> FyResult:
        """Run `reconstruct` (`code/reconstruction`) for equilibrium fitting."""
        extra: list[str] = []
        if observations is not None:
            extra.extend(["--input", str(observations)])
        if shot is not None:
            extra.extend(["--shot", str(shot)])
        if time is not None:
            extra.extend(["--time", str(time)])
        return self._execute_run(
            "reconstruct",
            mode_label="reconstruct",
            device=device,
            record_dir=record_dir,
            dry_run=dry_run,
            extra_flags=extra,
            overrides=overrides,
        )

    def run_config(
        self,
        config_path: str | os.PathLike[str],
        *,
        device: str | None = None,
        record_dir: str | os.PathLike[str] | None = None,
        dry_run: bool = False,
        snapshot_every: float | None = None,
        resume: str | os.PathLike[str] | None = None,
        **overrides: Any,
    ) -> FyResult:
        """Run an L1 `.toml`/`.yaml` config or L2 `.jsonld` plan document."""
        path = Path(config_path)
        return self._execute_run(
            str(path),
            mode_label=path.stem,
            device=device,
            record_dir=record_dir,
            dry_run=dry_run,
            snapshot_every=snapshot_every,
            resume=resume,
            overrides=overrides,
        )

    # ── Diagnostics / Assimilation / UQ (`fy diag`) ──────────────────────

    def _run_diag(
        self,
        subcommand: str,
        request_or_path: dict[str, Any] | str | os.PathLike[str],
        *,
        record_dir: str | os.PathLike[str] | None = None,
    ) -> FyResult | dict[str, Any]:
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
                    ["diag", subcommand, str(req_path), "--out", str(out_dir)],
                    check=True,
                )
                return _load_record_dir(out_dir, f"diag-{subcommand}", proc.stdout, proc.stderr)
            proc = self._run_cli(["diag", subcommand, str(req_path)], check=True)
            return json.loads(proc.stdout)
        finally:
            if tmp_file is not None and tmp_file.exists():
                tmp_file.unlink()

    def assimilate(
        self,
        request_or_path: dict[str, Any] | str | os.PathLike[str],
        *,
        record_dir: str | os.PathLike[str] | None = None,
        subcommand: str = "assimilate",
    ) -> FyResult | dict[str, Any]:
        """Run `fy diag assimilate` (or `reconstruct-temporal` / `fit-magnetic`)."""
        return self._run_diag(subcommand, request_or_path, record_dir=record_dir)

    def uq(
        self,
        request_or_path: dict[str, Any] | str | os.PathLike[str],
        *,
        record_dir: str | os.PathLike[str] | None = None,
        subcommand: str = "uq",
    ) -> FyResult | dict[str, Any]:
        """Run `fy diag uq` uncertainty quantification."""
        return self._run_diag(subcommand, request_or_path, record_dir=record_dir)

"""Pure-stdlib Python helper for implementing `fyo/spo`-compliant external physics operators."""
from __future__ import annotations

import argparse
from collections.abc import Callable
from dataclasses import dataclass
import json
import mmap
import os
from pathlib import Path
import re
import socket
import struct
from typing import Any

FYO_NS = "https://fusion-yun.github.io/fyo/latest/"
SPO_NS = "https://fusion-yun.github.io/spo/latest/"

_SAFE_NAME_RE = re.compile(r"[^A-Za-z0-9_-]+")


class ExternalRefusal(Exception):
    """Raised by an external operator handler to emit `run_state='rejected'`."""


@dataclass(slots=True)
class ExternalPlan:
    """Decoded `spo:ComputationPlan` passed to an external operator CLI."""

    plan_id: str
    code_id: str
    parameters: dict[str, Any]
    inputs: dict[str, Any]
    raw: dict[str, Any]
    plan_dir: Path


def _safe_filename(name: str) -> str:
    cleaned = _SAFE_NAME_RE.sub("_", name).strip("_")
    return cleaned or "port"


def _default_context() -> dict[str, str]:
    return {
        "@vocab": FYO_NS,
        "fyo": FYO_NS,
        "spo": SPO_NS,
    }


def _extract_param_key(sets_param: Any) -> str:
    if isinstance(sets_param, dict):
        raw = str(sets_param.get("id") or sets_param.get("@id") or "")
    else:
        raw = str(sets_param or "")
    return raw.rsplit("#", 1)[-1].strip()


def load_plan(plan_path: str | Path) -> ExternalPlan:
    """Load a `spo:ComputationPlan` JSON-LD file and hydrate materialized input ports."""
    path = Path(plan_path).resolve()
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError(f"Expected JSON object in plan file: {path}")

    plan_dir = path.parent
    plan_id = str(raw.get("id") or raw.get("@id") or "")
    prescribes = raw.get("prescribes_code") or raw.get("spo:prescribes_code") or {}
    code_id = (
        str(prescribes.get("id") or prescribes.get("@id") or "")
        if isinstance(prescribes, dict)
        else str(prescribes)
    )

    parameters: dict[str, Any] = {}
    raw_params = raw.get("parameters") or raw.get("has_parameter_setting") or []
    if isinstance(raw_params, list):
        for entry in raw_params:
            if not isinstance(entry, dict):
                continue
            key = _extract_param_key(entry.get("sets_parameter"))
            if not key:
                continue
            if "literal_value" in entry:
                parameters[key] = entry["literal_value"]
            elif isinstance(entry.get("has_quantity_value"), dict):
                qv = entry["has_quantity_value"]
                parameters[key] = qv.get("numeric_value")

    inputs: dict[str, Any] = {}
    raw_bindings = raw.get("inputs") or raw.get("has_port_binding") or []
    if isinstance(raw_bindings, list):
        for binding in raw_bindings:
            if not isinstance(binding, dict):
                continue
            port_node = binding.get("binds_port") or binding.get("spo:binds_port") or {}
            if not isinstance(port_node, dict):
                continue
            direction = str(port_node.get("port_direction") or "input")
            if direction == "output":
                continue
            port_name = str(port_node.get("port_name") or "").strip()
            if not port_name:
                continue

            conc = binding.get("bound_concretization")
            if isinstance(conc, dict) and isinstance(conc.get("storage_uri"), str):
                uri = conc["storage_uri"]
                target = Path(uri) if Path(uri).is_absolute() else (plan_dir / uri)
                if target.is_file():
                    try:
                        inputs[port_name] = json.loads(target.read_text(encoding="utf-8"))
                    except json.JSONDecodeError:
                        inputs[port_name] = str(target)
                else:
                    inputs[port_name] = uri
            elif "bound_to" in binding:
                inputs[port_name] = binding["bound_to"]

    return ExternalPlan(
        plan_id=plan_id,
        code_id=code_id,
        parameters=parameters,
        inputs=inputs,
        raw=raw,
        plan_dir=plan_dir,
    )


def write_record(
    out_dir: str | Path,
    code_meta: dict[str, Any],
    outputs: dict[str, Any],
    *,
    run_state: str = "succeeded",
    comments: list[str] | None = None,
) -> Path:
    """Materialize output ports and write a `spo:ComputationRecord` (`record.jsonld`)."""
    out_path = Path(out_dir)
    out_path.mkdir(parents=True, exist_ok=True)

    bindings: list[dict[str, Any]] = []
    for port_name, payload in outputs.items():
        binding: dict[str, Any] = {
            "type": "spo:PortBinding",
            "binds_port": {
                "port_name": port_name,
                "port_direction": "output",
            },
        }
        if isinstance(payload, dict):
            filename = f"{_safe_filename(port_name)}.fyo.jsonld"
            artifact_path = out_path / filename
            artifact_path.write_text(
                json.dumps(payload, indent=2, sort_keys=False) + "\n",
                encoding="utf-8",
            )
            binding["bound_concretization"] = {
                "type": "spo:Concretization",
                "storage_uri": filename,
            }
        else:
            binding["bound_to"] = payload
        bindings.append(binding)

    executed_code: dict[str, Any] = {"type": "spo:Code"}
    executed_code.update(code_meta)

    record: dict[str, Any] = {
        "@context": _default_context(),
        "type": "spo:ComputationRecord",
        "executed_code": executed_code,
        "run_state": run_state,
        "inputs": bindings,
    }
    if comments:
        record["comment"] = list(comments)

    record_path = out_path / "record.jsonld"
    record_path.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    return record_path


def run_cli(
    handler: Callable[[ExternalPlan], dict[str, Any]],
    code_meta: dict[str, Any],
    argv: list[str] | None = None,
) -> int:
    """Standard `--plan <file> --out-dir <dir>` CLI entrypoint for external Python operators."""
    parser = argparse.ArgumentParser(description="FyLite fyo/spo external operator runner")
    parser.add_argument("--plan", required=True, help="Input spo:ComputationPlan path")
    parser.add_argument("--out-dir", required=True, help="Output directory for record.jsonld")
    ns = parser.parse_args(argv)

    try:
        plan = load_plan(ns.plan)
        outputs = handler(plan)
        if not isinstance(outputs, dict):
            raise TypeError("External operator handler must return a dict of output ports")
        write_record(ns.out_dir, code_meta, outputs, run_state="succeeded")
        return 0
    except ExternalRefusal as exc:
        msg = str(exc).strip() or "rejected by external operator"
        if not msg.startswith("refused:"):
            msg = f"refused: {msg}"
        write_record(ns.out_dir, code_meta, {}, run_state="rejected", comments=[msg])
        return 1
    except Exception as exc:  # noqa: BLE001 - report clean failure record
        write_record(ns.out_dir, code_meta, {}, run_state="failed", comments=[str(exc)])
        return 1


_FT_NONE = 0xFFFFFFFF
(
    _FT_NULL,
    _FT_BOOL,
    _FT_INT,
    _FT_F64,
    _FT_STR,
    _FT_F64S,
    _FT_I64S,
    _FT_STRS,
    _FT_LIST,
    _FT_MAP,
) = range(10)

_OP_EVAL_FLAT_TREE = 3
_OP_SHUTDOWN = 99
_STATUS_OK = 0
_STATUS_INTERNAL_ERROR = 5


def _align8(value: int) -> int:
    return (value + 7) & ~7


def decode_flat_tree(
    nodes_bytes: bytes | memoryview,
    names_bytes: bytes | memoryview,
    f64s: Any,
    ints: Any,
) -> Any:
    """Decode 4-segment `sp_doc::tree::Buffers` Flat Tree payload into Python values."""
    count = len(nodes_bytes) // 32
    recs = [struct.unpack_from("=8I", nodes_bytes, idx * 32) for idx in range(count)]
    names_mv = memoryview(names_bytes)

    def _decode_node(idx: int) -> Any:
        kind, _no, _nl, child, _nxt, po, pl, _shape = recs[idx]
        if kind == _FT_NULL:
            return None
        if kind == _FT_BOOL:
            return bool(ints[po])
        if kind == _FT_INT:
            return int(ints[po])
        if kind == _FT_F64:
            return float(f64s[po])
        if kind == _FT_STR:
            return bytes(names_mv[po : po + pl]).decode("utf-8")
        if kind == _FT_F64S:
            return [float(f64s[po + k]) for k in range(pl)]
        if kind == _FT_I64S:
            return [int(ints[po + k]) for k in range(pl)]
        if kind == _FT_STRS:
            return [
                bytes(names_mv[ints[po + 2 * k] : ints[po + 2 * k] + ints[po + 2 * k + 1]]).decode("utf-8")
                for k in range(pl)
            ]
        if kind == _FT_LIST:
            out: list[Any] = []
            cur = child
            while cur != _FT_NONE:
                out.append(_decode_node(cur))
                cur = recs[cur][4]
            return out
        if kind == _FT_MAP:
            out_map: dict[str, Any] = {}
            cur = child
            while cur != _FT_NONE:
                cname = bytes(names_mv[recs[cur][1] : recs[cur][1] + recs[cur][2]]).decode("utf-8")
                out_map[cname] = _decode_node(cur)
                cur = recs[cur][4]
            return out_map
        raise ValueError(f"unsupported Flat Tree node kind {kind}")

    return _decode_node(0)


def encode_flat_tree(root: Any) -> tuple[bytes, bytes, list[float], list[int]]:
    """Encode a JSON-compatible Python structure into 4-segment `sp_doc::tree::Buffers`."""
    nodes: list[list[int]] = []
    names = bytearray()
    f64s: list[float] = []
    ints: list[int] = []

    def _emit_bytes(text: str) -> tuple[int, int]:
        encoded = text.encode("utf-8")
        off = len(names)
        names.extend(encoded)
        return off, len(encoded)

    def _emit(val: Any, key: str | None = None) -> int:
        idx = len(nodes)
        nodes.append([0, 0, 0, _FT_NONE, _FT_NONE, 0, 0, _FT_NONE])
        if key is not None:
            nodes[idx][1], nodes[idx][2] = _emit_bytes(key)
        if val is None:
            nodes[idx][0] = _FT_NULL
        elif isinstance(val, bool):
            nodes[idx][0] = _FT_BOOL
            nodes[idx][5], nodes[idx][6] = len(ints), 1
            ints.append(1 if val else 0)
        elif isinstance(val, int):
            nodes[idx][0] = _FT_INT
            nodes[idx][5], nodes[idx][6] = len(ints), 1
            ints.append(int(val))
        elif isinstance(val, float):
            nodes[idx][0] = _FT_F64
            nodes[idx][5], nodes[idx][6] = len(f64s), 1
            f64s.append(float(val))
        elif isinstance(val, str):
            nodes[idx][0] = _FT_STR
            nodes[idx][5], nodes[idx][6] = _emit_bytes(val)
        elif isinstance(val, (list, tuple)):
            seq = list(val)
            if seq and all(isinstance(x, (int, float)) and not isinstance(x, bool) for x in seq):
                nodes[idx][0] = _FT_F64S
                po = len(f64s)
                f64s.extend(float(x) for x in seq)
                so = len(ints)
                ints.extend([1, len(seq)])
                nodes[idx][5], nodes[idx][6], nodes[idx][7] = po, len(seq), so
            else:
                nodes[idx][0] = _FT_LIST
                prev: int | None = None
                for pos, item in enumerate(seq):
                    child_idx = _emit(item)
                    if pos == 0:
                        nodes[idx][3] = child_idx
                    if prev is not None:
                        nodes[prev][4] = child_idx
                    prev = child_idx
        elif isinstance(val, dict):
            nodes[idx][0] = _FT_MAP
            prev = None
            for pos, (k, v) in enumerate(sorted(val.items(), key=lambda kv: str(kv[0]))):
                child_idx = _emit(v, str(k))
                if pos == 0:
                    nodes[idx][3] = child_idx
                if prev is not None:
                    nodes[prev][4] = child_idx
                prev = child_idx
        else:
            raise TypeError(f"unsupported value type for Flat Tree: {type(val).__name__}")
        return idx

    _emit(root)
    return (
        b"".join(struct.pack("=8I", *rec) for rec in nodes),
        bytes(names),
        f64s,
        ints,
    )


def _write_slot_error(mm: mmap.mmap, slot_base: int, message: str) -> int:
    err_offset, err_capacity = struct.unpack_from("=QI", mm, 72)
    encoded = message.encode("utf-8")[:err_capacity]
    if err_capacity > 0 and encoded:
        mm[slot_base + err_offset : slot_base + err_offset + len(encoded)] = encoded
    return len(encoded)


def _recv_exact(sock: socket.socket, size: int) -> bytes:
    chunks = bytearray()
    while len(chunks) < size:
        piece = sock.recv(size - len(chunks))
        if not piece:
            break
        chunks.extend(piece)
    return bytes(chunks)


def run_shm_worker(
    handler: Callable[[dict[str, Any]], dict[str, Any]],
    code_meta: dict[str, Any],
) -> int:
    """Resident `shm-worker` server speaking 32-byte UDS frames and Flat Tree shared memory."""
    sock_fd_raw = os.environ.get("FY_TIGHT_SOCK_FD")
    if not sock_fd_raw:
        raise RuntimeError("FY_TIGHT_SOCK_FD is required for execution.transport='shm-worker'")

    sock = socket.socket(fileno=int(sock_fd_raw))
    mm: mmap.mmap | None = None
    try:
        frame_bytes, ancdata, _flags, _addr = sock.recvmsg(32, socket.CMSG_SPACE(4))
        if len(frame_bytes) < 32:
            raise RuntimeError("incomplete INIT control frame from host")
        eid, op, _st, sidx, _pb, region_bytes = struct.unpack("=QIiIIQ", frame_bytes)
        shm_fds = [
            struct.unpack("i", cdata[:4])[0]
            for lvl, ctype, cdata in ancdata
            if lvl == socket.SOL_SOCKET and ctype == socket.SCM_RIGHTS
        ]
        if not shm_fds:
            raise RuntimeError("host INIT frame did not deliver shared-memory FD")
        shm_fd = shm_fds[0]
        try:
            mm = mmap.mmap(shm_fd, region_bytes, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
        finally:
            os.close(shm_fd)

        slot_stride = struct.unpack_from("=Q", mm, 24)[0]
        sock.sendall(struct.pack("=QIiIIQ", eid, op, _STATUS_OK, sidx, 0, 1))

        while True:
            frame = _recv_exact(sock, 32)
            if len(frame) < 32:
                break
            eid, op, _st, sidx, _pb, _aux = struct.unpack("=QIiIIQ", frame)
            if op == _OP_SHUTDOWN:
                sock.sendall(struct.pack("=QIiIIQ", eid, op, _STATUS_OK, sidx, 0, 0))
                break
            if op != _OP_EVAL_FLAT_TREE:
                sock.sendall(struct.pack("=QIiIIQ", eid, op, _STATUS_OK, sidx, 0, 0))
                continue

            slot_base = 128 + sidx * slot_stride
            try:
                (
                    n_off,
                    nm_off,
                    f_off,
                    i_off,
                    n_len,
                    nm_len,
                    f_len,
                    i_len,
                    roff,
                    rmax,
                ) = struct.unpack_from("=QQQQIIIIQQ", mm, slot_base)
                fvals = struct.unpack_from(f"={f_len}d", mm, slot_base + f_off) if f_len else ()
                ivals = struct.unpack_from(f"={i_len}q", mm, slot_base + i_off) if i_len else ()
                req = decode_flat_tree(
                    mm[slot_base + n_off : slot_base + n_off + n_len * 4],
                    mm[slot_base + nm_off : slot_base + nm_off + nm_len],
                    fvals,
                    ivals,
                )
                try:
                    outputs = handler(req)
                    if not isinstance(outputs, dict):
                        raise TypeError("shm-worker handler must return a dict of output ports")
                    executed_code = {"type": "spo:Code", **code_meta}
                    reply: dict[str, Any] = {
                        "outputs": outputs,
                        "refused": False,
                        "record": {
                            "type": "spo:ComputationRecord",
                            "step_id": str(req.get("step_id", "")),
                            "transport": "shm-worker",
                            "executed_code": executed_code,
                            "run_state": "succeeded",
                        },
                    }
                except ExternalRefusal as exc:
                    msg = str(exc).strip() or "rejected by external operator"
                    if not msg.startswith("refused:"):
                        msg = f"refused: {msg}"
                    executed_code = {"type": "spo:Code", **code_meta}
                    reply = {
                        "outputs": {},
                        "refused": True,
                        "record": {
                            "type": "spo:ComputationRecord",
                            "step_id": str(req.get("step_id", "")),
                            "transport": "shm-worker",
                            "executed_code": executed_code,
                            "run_state": "rejected",
                            "comment": [msg],
                        },
                    }

                rn, rnm, rf, ri = encode_flat_tree(reply)
                rn_o = _align8(roff + 64)
                rnm_o = _align8(rn_o + len(rn))
                rf_o = _align8(rnm_o + len(rnm))
                ri_o = _align8(rf_o + len(rf) * 8)
                rend = _align8(ri_o + len(ri) * 8)
                if rend > roff + rmax:
                    raise BufferError(
                        f"shm-worker reply size {rend - roff} exceeds slot reply capacity {rmax}"
                    )
                if rn:
                    mm[slot_base + rn_o : slot_base + rn_o + len(rn)] = rn
                if rnm:
                    mm[slot_base + rnm_o : slot_base + rnm_o + len(rnm)] = rnm
                if rf:
                    struct.pack_into(f"={len(rf)}d", mm, slot_base + rf_o, *rf)
                if ri:
                    struct.pack_into(f"={len(ri)}q", mm, slot_base + ri_o, *ri)
                struct.pack_into(
                    "=QQQQIIIIQQ",
                    mm,
                    slot_base + roff,
                    rn_o,
                    rnm_o,
                    rf_o,
                    ri_o,
                    len(rn) // 4,
                    len(rnm),
                    len(rf),
                    len(ri),
                    0,
                    0,
                )
                sock.sendall(struct.pack("=QIiIIQ", eid, op, _STATUS_OK, sidx, rend - roff, 0))
            except Exception as exc:  # noqa: BLE001 - report error cleanly over control frame
                err_len = _write_slot_error(mm, slot_base, str(exc))
                sock.sendall(struct.pack("=QIiIIQ", eid, op, _STATUS_INTERNAL_ERROR, sidx, err_len, 0))
        return 0
    finally:
        if mm is not None:
            mm.close()
        sock.close()

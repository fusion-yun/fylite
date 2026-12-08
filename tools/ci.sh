#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ -n "${NODE_BIN:-}" && -d "$NODE_BIN" ]]; then
    export PATH="$NODE_BIN:$PATH"
fi
if [[ -d "$HOME/.local/bin" ]]; then
    export PATH="$HOME/.local/bin:$PATH"
fi
if ! command -v cargo >/dev/null 2>&1; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

if [[ -n "${PYTHON:-}" ]]; then
    PYTHON_BIN="$PYTHON"
elif command -v python3.14 >/dev/null 2>&1; then
    PYTHON_BIN="$(command -v python3.14)"
elif [[ -x "$HOME/.local/bin/python3.14" ]]; then
    PYTHON_BIN="$HOME/.local/bin/python3.14"
else
    PYTHON_BIN="$(command -v python3)"
fi
export PYTHONPATH="$ROOT/python:${PYTHONPATH:-}"

TIER="merge"
OFFLINE=1
RECEIPT_DIR=""
NO_LOCAL_PATCH=0
STRICT_RELEASE=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --quick)
            TIER="pr"
            shift
            ;;
        --tier)
            if [[ $# -lt 2 ]]; then
                echo "error: --tier requires pr|merge|release" >&2
                exit 2
            fi
            case "$2" in
                pr|merge|release) TIER="$2" ;;
                *) echo "error: invalid --tier '$2' (expected pr|merge|release)" >&2; exit 2 ;;
            esac
            shift 2
            ;;
        --online)
            OFFLINE=0
            shift
            ;;
        --receipt-dir)
            if [[ $# -lt 2 ]]; then
                echo "error: --receipt-dir requires a directory path" >&2
                exit 2
            fi
            RECEIPT_DIR="$2"
            shift 2
            ;;
        --no-local-patch)
            NO_LOCAL_PATCH=1
            shift
            ;;
        --strict-release)
            STRICT_RELEASE=1
            shift
            ;;
        -h|--help)
            cat <<'EOF'
Usage: tools/ci.sh [--tier pr|merge|release] [--quick] [--online] [--receipt-dir <dir>] [--no-local-patch] [--strict-release]

Gates:
  1. Repository locks, kernel-vv-receipt.json, and embedded Workbench resources
  2. Python unit tests (SDK, calibration, Workbench and physics runner)
  3. Rust CLI/EQ/DIDA gates (cli_core & cli)
  4. Physics validation for the selected tier (pr: Solov'ev; merge: --all; release: --suite special)
EOF
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

CARGO_FLAGS=()
if [[ "$OFFLINE" -eq 1 && "${CI_ONLINE:-0}" != "1" ]]; then
    CARGO_FLAGS+=(--offline)
fi

echo "==> [fylite] Gate 1: three-repo lock, delivery lockfile, kernel receipt and Workbench resources"
if ! command -v node >/dev/null 2>&1; then
    echo "error: 'node' not found in PATH (set NODE_BIN or install Node.js >= 20)" >&2
    exit 127
fi
node tools/check_three_repo_locks.mjs
node tools/check_frontend.mjs

if [[ "$NO_LOCAL_PATCH" -eq 1 ]]; then
    echo "==> [fylite] Checking Cargo.lock purity (--no-local-patch)"
    if grep -q 'path+file://' Cargo.lock; then
        echo "FAIL: Cargo.lock contains local path+file:// entries" >&2
        exit 1
    fi
    if [[ -f .cargo/config.toml ]] && grep -qE '^\[patch\.' .cargo/config.toml; then
        echo "NOTE: .cargo/config.toml carries local dev [patch] overrides; use clean CI checkout for unpatched release artifact builds."
    fi
fi

if [[ ! -f python/fylite/_native.abi3.so ]]; then
    echo "==> [fylite] Building PyO3 extension fy-py (_native.abi3.so)"
    PYO3_PYTHON="$PYTHON_BIN" cargo build "${CARGO_FLAGS[@]}" --release -p fy-py
    cp -f target/release/lib_native.so python/fylite/_native.abi3.so
fi

echo "==> [fylite] Gate 2: Python SDK, cert & workbench tests ($("$PYTHON_BIN" --version 2>&1))"
"$PYTHON_BIN" -m unittest discover -s tests -p "test_*.py"

if [[ "$TIER" == "pr" ]]; then
    echo "==> [fylite] Gate 3a (pr): cargo check --no-default-features --features cli_core --tests"
    cargo check "${CARGO_FLAGS[@]}" -p fy --no-default-features --features cli_core --tests
    echo "==> [fylite] Gate 3b (pr): cargo check --no-default-features --features cli --bin fy & fy-py"
    cargo check "${CARGO_FLAGS[@]}" -p fy --no-default-features --features cli --bin fy
    PYO3_PYTHON="$PYTHON_BIN" cargo check "${CARGO_FLAGS[@]}" -p fy-py
    echo "==> [fylite] Gate 3c (pr): cargo test --no-default-features --features cli --test diag_cli"
    cargo test "${CARGO_FLAGS[@]}" -p fy --no-default-features --features cli --test diag_cli
else
    echo "==> [fylite] Gate 3a ($TIER): cargo test --release -p fy --no-default-features --features cli_core"
    cargo test "${CARGO_FLAGS[@]}" --release -p fy --no-default-features --features cli_core
    echo "==> [fylite] Gate 3b ($TIER): cargo test --release -p fy --no-default-features --features cli & fy-py"
    cargo test "${CARGO_FLAGS[@]}" --release -p fy --no-default-features --features cli
    PYO3_PYTHON="$PYTHON_BIN" cargo build "${CARGO_FLAGS[@]}" --release -p fy-py
    cp -f target/release/lib_native.so python/fylite/_native.abi3.so
fi

VAL_EXTRA=()
if [[ -n "$RECEIPT_DIR" ]]; then
    mkdir -p "$RECEIPT_DIR"
    VAL_EXTRA+=(--receipt-out "$RECEIPT_DIR/fylite-vv-receipt.json")
fi
if [[ "$STRICT_RELEASE" -eq 1 ]]; then
    VAL_EXTRA+=(--strict-release)
fi

if [[ "$TIER" == "pr" ]]; then
    echo "==> [fylite] Gate 4 (pr): offline Solov'ev checks"
    cargo build "${CARGO_FLAGS[@]}" -p fy --no-default-features --features cli --bin fy
    FY_BIN="$(cd "${CARGO_TARGET_DIR:-target}" && pwd)/debug/fy"
    "$PYTHON_BIN" tools/validate_physics.py run --fy "$FY_BIN" --tier pr \
        --case eq.solovev.q0 --case eq.solovev.invalid-grid "${VAL_EXTRA[@]}"
elif [[ "$TIER" == "release" ]]; then
    echo "==> [fylite] Gate 4 (release): special multi-device universal pulse suite"
    cargo build "${CARGO_FLAGS[@]}" --locked --release -p fy --bin fy
    FY_BIN="$(cd "${CARGO_TARGET_DIR:-target}" && pwd)/release/fy"
    "$PYTHON_BIN" tools/validate_physics.py run --fy "$FY_BIN" --tier release --suite special "${VAL_EXTRA[@]}"
else
    echo "==> [fylite] Gate 4 (merge): complete offline physics coverage"
    cargo build "${CARGO_FLAGS[@]}" --locked --release -p fy --bin fy
    FY_BIN="$(cd "${CARGO_TARGET_DIR:-target}" && pwd)/release/fy"
    "$PYTHON_BIN" tools/validate_physics.py run --fy "$FY_BIN" --tier merge --all "${VAL_EXTRA[@]}"
fi

echo "PASS: fylite local CI (tier=$TIER)"

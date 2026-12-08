#!/usr/bin/env bash
set -euo pipefail

FYLITE_DIR="$(cd "$(dirname "$0")/.." && pwd)"
WORKSPACE_DIR="$(cd "$FYLITE_DIR/.." && pwd)"

export FYKERNEL_DIR="${FYKERNEL_DIR:-${FYLITE_KERNEL_DIR:-$WORKSPACE_DIR/fyKernel}}"
export FYDIDA_DIR="${FYDIDA_DIR:-$WORKSPACE_DIR/fyDIDA}"

if [[ -n "${PYTHON:-}" ]]; then
    PYTHON_BIN="$PYTHON"
elif command -v python3.14 >/dev/null 2>&1; then
    PYTHON_BIN="$(command -v python3.14)"
elif [[ -x "$HOME/.local/bin/python3.14" ]]; then
    PYTHON_BIN="$HOME/.local/bin/python3.14"
else
    PYTHON_BIN="$(command -v python3)"
fi

TIER="merge"
ONLINE_ARGS=()
FYLITE_EXTRA_ARGS=()
RECEIPT_DIR=""
STRICT_RELEASE=0
STRICT_DEFECTS=0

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
            ONLINE_ARGS+=(--online)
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
            FYLITE_EXTRA_ARGS+=(--no-local-patch)
            shift
            ;;
        --strict-release)
            STRICT_RELEASE=1
            FYLITE_EXTRA_ARGS+=(--strict-release)
            shift
            ;;
        --strict-defects)
            STRICT_DEFECTS=1
            shift
            ;;
        -h|--help)
            cat <<'EOF'
Usage: tools/ci-all.sh [--tier pr|merge|release] [--quick] [--online] [--receipt-dir <dir>] [--no-local-patch] [--strict-release] [--strict-defects]

Runs local CI across all three repositories in topological order:
  1. fyKernel/tools/ci.sh
  2. fyDIDA/tools/ci.sh
  3. fylite/tools/ci.sh
When --receipt-dir is set, emits per-repo fy.vv-receipt/1 files and aggregates vv-summary.{json,md}.
EOF
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

COMMON_ARGS=(--tier "$TIER" "${ONLINE_ARGS[@]}")
if [[ -n "$RECEIPT_DIR" ]]; then
    mkdir -p "$RECEIPT_DIR"
    COMMON_ARGS+=(--receipt-dir "$RECEIPT_DIR")
fi

run_stage() {
    local name="$1"
    local script="$2"
    shift 2
    echo "========================================"
    echo "Running local CI: $name ($script $*)"
    echo "========================================"
    if [[ ! -x "$script" ]]; then
        echo "FAIL: missing executable CI script: $script" >&2
        return 1
    fi
    "$script" "$@"
}

STATUS=0
KERNEL_RES="SKIP"
DIDA_RES="SKIP"
FYLITE_RES="SKIP"
AGG_RES="SKIP"

if run_stage "fyKernel" "$FYKERNEL_DIR/tools/ci.sh" "${COMMON_ARGS[@]}"; then
    KERNEL_RES="PASS"
else
    KERNEL_RES="FAIL"
    STATUS=1
fi

if run_stage "fyDIDA" "$FYDIDA_DIR/tools/ci.sh" "${COMMON_ARGS[@]}"; then
    DIDA_RES="PASS"
else
    DIDA_RES="FAIL"
    STATUS=1
fi

if run_stage "fylite" "$FYLITE_DIR/tools/ci.sh" "${COMMON_ARGS[@]}" "${FYLITE_EXTRA_ARGS[@]}"; then
    FYLITE_RES="PASS"
else
    FYLITE_RES="FAIL"
    STATUS=1
fi

if [[ -n "$RECEIPT_DIR" ]]; then
    AGG_ARGS=(--receipt-dir "$RECEIPT_DIR" --tier "$TIER")
    if [[ "$STRICT_RELEASE" -eq 1 ]]; then
        AGG_ARGS+=(--strict-release)
    fi
    set +e
    "$PYTHON_BIN" "$FYLITE_DIR/tools/aggregate_vv_receipts.py" "${AGG_ARGS[@]}"
    AGG_CODE=$?
    set -e
    case "$AGG_CODE" in
        0)
            AGG_RES="PASS"
            ;;
        3)
            if [[ "$STRICT_DEFECTS" -eq 1 ]]; then
                AGG_RES="FAIL(OPEN_DEFECT)"
                STATUS=3
            else
                AGG_RES="PASS_WITH_OPEN_DEFECT"
            fi
            ;;
        4)
            AGG_RES="FAIL(BLOCKED_OR_STALE)"
            STATUS=4
            ;;
        *)
            AGG_RES="FAIL(exit=$AGG_CODE)"
            STATUS=1
            ;;
    esac
fi

echo ""
echo "================ LOCAL CI SUMMARY (tier=$TIER) ================"
echo "fyKernel      : $KERNEL_RES"
echo "fyDIDA        : $DIDA_RES"
echo "fylite        : $FYLITE_RES"
if [[ -n "$RECEIPT_DIR" ]]; then
    echo "vv-aggregate  : $AGG_RES ($RECEIPT_DIR/vv-summary.md)"
fi
echo "==============================================================="

exit "$STATUS"

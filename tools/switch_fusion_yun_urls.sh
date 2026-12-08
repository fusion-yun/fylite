#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
FY_CARGO="$ROOT/fy/Cargo.toml"

APPLY=0
KERNEL_REPO="fyKernel.git"

usage() {
    cat <<'EOF'
Usage: tools/switch_fusion_yun_urls.sh [--apply] [--kernel-repo <name.git>]

Dry-run by default: previews the git URL rewrite from private SSH
  ssh://git@github.com/simpla-fusion/*.git
to public HTTPS
  https://github.com/fusion-yun/*.git
in fy/Cargo.toml, and prints the matching manual steps for fyKernel, fyDIDA,
and regenerating Cargo.lock before pushing a public fusion-yun release.

Options:
  --apply                  Rewrite fy/Cargo.toml in place.
  --kernel-repo <name.git> Target repo name under fusion-yun for fyKernel
                           (default: fyKernel.git; note local fyKernel remote
                            also references fusion-yun/fylite_dev.git).
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --apply)
            APPLY=1
            shift
            ;;
        --kernel-repo)
            if [[ $# -lt 2 ]]; then
                echo "error: --kernel-repo requires a value" >&2
                exit 2
            fi
            KERNEL_REPO="$2"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

python3 - "$FY_CARGO" "$APPLY" "$KERNEL_REPO" <<'PY'
from pathlib import Path
import sys

cargo_path = Path(sys.argv[1])
apply_changes = sys.argv[2] == "1"
kernel_repo = sys.argv[3]

orig = cargo_path.read_text(encoding="utf-8")
updated = orig.replace(
    "ssh://git@github.com/simpla-fusion/fyKernel.git",
    f"https://github.com/fusion-yun/{kernel_repo}",
).replace(
    "ssh://git@github.com/simpla-fusion/",
    "https://github.com/fusion-yun/",
)

if orig == updated:
    print(f"No simpla-fusion SSH URLs found in {cargo_path}.")
    sys.exit(0)

if apply_changes:
    cargo_path.write_text(updated, encoding="utf-8")
    print(f"Updated {cargo_path} to https://github.com/fusion-yun/ URLs.")
else:
    print(f"[DRY-RUN] Preview diff for {cargo_path}:")
    for o, n in zip(orig.splitlines(), updated.splitlines()):
        if o != n:
            print(f"- {o}")
            print(f"+ {n}")
    print("\nRe-run with --apply when fusion-yun upstreams are pushed.")
PY

cat <<EOF

Next steps for public fusion-yun cutover (run only after pushing spdata, ${KERNEL_REPO%.git}, and fyDIDA to fusion-yun):
  1. Ensure fyKernel/Cargo.toml and fyDIDA/Cargo.toml also point to https://github.com/fusion-yun/{spdata.git,${KERNEL_REPO}} (or match the pushed commits).
  2. Temporarily move .cargo/config.toml out of the way, run:
       cargo fetch
     to regenerate Cargo.lock against https://github.com/fusion-yun/*.git (0 path+file:// entries), then restore .cargo/config.toml if needed locally.
  3. Verify Gate 1 & lockfile purity:
       node tools/check_three_repo_locks.mjs && node tools/check_frontend.mjs && ! grep -q 'path+file://' Cargo.lock
EOF

#!/usr/bin/env bash
# Build one audited, optimized CPython 3.14 Linux x86_64 wheel from this commit.
# No GitHub CI, no PyPI upload, no editable install into a consuming project.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
cd "$root"
[[ "$(uname -s)" == Linux && "$(uname -m)" == x86_64 ]] || {
  echo "This release procedure targets Linux x86_64 only." >&2; exit 1;
}
if [[ -n "$(git status --porcelain --untracked-files=normal)" ]]; then
  echo "A clean source checkout is required; inspect git status first." >&2
  exit 1
fi
unset PYTHONPATH VIRTUAL_ENV UV_PROJECT_ENVIRONMENT
export PYTHONNOUSERSITE=1
export UV_PYTHON=3.14
python="$(uv python find 3.14)"
"$python" -c 'import sys, sysconfig; assert sys.implementation.name == "cpython" and sys.version_info[:2] == (3, 14) and not sysconfig.get_config_var("Py_GIL_DISABLED")'
version="$(PYTHON="$python" bash scripts/package-version.sh --check)"
[[ "$version" == 2.0.0rc10+tmc.* ]] || { echo "Not a TMC release version" >&2; exit 1; }
commit="$(git rev-parse HEAD)"
tree="$(git rev-parse 'HEAD^{tree}')"
out="$root/dist/tmc/$version"
mkdir -p "$out"
if [[ -n "$(find "$out" -mindepth 1 -maxdepth 1 -print -quit)" ]]; then
  echo "Output already exists: $out; move it aside explicitly before rebuilding." >&2
  exit 1
fi

# Use the upstream pinned build tool and feature set; never silently build with
# target-cpu=native. ThinLTO reduces peak linker memory vs upstream fat LTO.
if [[ -n "${RUSTFLAGS:-}${CARGO_ENCODED_RUSTFLAGS:-}${CARGO_BUILD_RUSTFLAGS:-}${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-}${CARGO_BUILD_TARGET:-}" ]]; then
  echo "Unset custom Rust target/flag overrides for a distributable wheel." >&2
  exit 1
fi
export CARGO_PROFILE_RELEASE_LTO=thin
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
export MATURIN_VERSION="$(PYTHON="$python" bash scripts/maturin-version.bash)"
# Capture from the pinned checkout, before the neutral smoke-test directory.
export TMC_BUILD_RUSTC="$(rustc --version)"
export TMC_BUILD_CARGO="$(cargo --version)"
uv lock --project python --check
compat=()
if [[ -n "${TMC_MANYLINUX:-}" ]]; then
  compat=(--compatibility "$TMC_MANYLINUX")
fi
(
  cd python
  uv run --no-project --no-build --python "$python" \
    --with "maturin==$MATURIN_VERSION" --with patchelf -- \
    maturin build --release --locked --interpreter "$python" \
      --auditwheel repair "${compat[@]}" --out "$out"
)

shopt -s nullglob
wheels=("$out"/*.whl)
[[ "${#wheels[@]}" -eq 1 ]] || { echo "Expected one wheel" >&2; exit 1; }
wheel="${wheels[0]}"
[[ "$(basename "$wheel")" == "nautilus_trader-$version-cp314-cp314-"* ]] || {
  echo "Unexpected Python ABI/version: $wheel" >&2; exit 1;
}
if [[ "$(basename "$wheel")" != *manylinux* ]]; then
  echo "Not a manylinux-tagged wheel; do not distribute as portable. Use a suitable older build environment." >&2
  exit 1
fi
git diff --quiet HEAD --

# Install without a source checkout on sys.path, and compare the installed
# native binary byte-for-byte with the archive member.
temp="$(mktemp -d)"
trap 'rm -rf "$temp"' EXIT
uv venv --python "$python" "$temp/venv"
uv pip install --python "$temp/venv/bin/python" --no-deps --no-build "$wheel"
(
  cd "$temp"
  "$temp/venv/bin/python" -I - "$wheel" "$version" "$commit" "$tree" "$out" <<'PY'
import hashlib
import importlib.metadata
import json
import os
import platform
import sys
import zipfile
from pathlib import Path

import nautilus_trader
import nautilus_trader._libnautilus as native
from nautilus_trader.adapters.hyperliquid import HyperliquidDataClientConfig
from nautilus_trader.adapters.sandbox import SandboxExecutionClientConfig
from nautilus_trader.live import LiveNodeHandle
from nautilus_trader.model import OrderBookDeltas

wheel, version, commit, tree, out = sys.argv[1:]
wheel = Path(wheel)
out = Path(out)

def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

assert nautilus_trader.__version__ == importlib.metadata.version("nautilus-trader") == version
extension = Path(native.__file__).resolve()
assert extension.is_relative_to(Path(sys.prefix).resolve()), extension
assert hasattr(OrderBookDeltas, "source_revision")
for name in ("request_data_fence", "data_fence_status", "release_data_fence", "abort_data_fence"):
    assert callable(getattr(LiveNodeHandle, name))
assert HyperliquidDataClientConfig and SandboxExecutionClientConfig
with zipfile.ZipFile(wheel) as archive:
    members = [name for name in archive.namelist()
               if name.startswith("nautilus_trader/_libnautilus.") and name.endswith(".so")]
    assert len(members) == 1, members
    with archive.open(members[0]) as stream:
        extension_sha = hashlib.file_digest(stream, "sha256").hexdigest()
    assert extension_sha == digest(extension)
    wheel_metadata = next(name for name in archive.namelist() if name.endswith(".dist-info/WHEEL"))
    tags = [line.removeprefix("Tag: ") for line in archive.read(wheel_metadata).decode().splitlines()
            if line.startswith("Tag: ")]
    assert tags and all(tag.startswith("cp314-cp314-") for tag in tags), tags
manifest = {
    "package": "nautilus-trader",
    "version": version,
    "source_commit": commit,
    "source_tree": tree,
    "wheel": wheel.name,
    "wheel_sha256": digest(wheel),
    "extension_sha256": extension_sha,
    "tags": tags,
    "build_python": sys.version,
    "build_platform": platform.platform(),
    "build_libc": platform.libc_ver(),
    "rustc": os.environ["TMC_BUILD_RUSTC"],
    "cargo": os.environ["TMC_BUILD_CARGO"],
    "maturin": os.environ["MATURIN_VERSION"],
    "profile": "release",
    "lto": "thin",
}
(out / "build-manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
print("TMC_WHEEL_SMOKE_PASS " + json.dumps(manifest, sort_keys=True))
PY
)
(
  cd "$out"
  sha256sum "$(basename "$wheel")" build-manifest.json > SHA256SUMS
  sha256sum --check SHA256SUMS
)
printf 'Wheel and evidence: %s\n' "$out"

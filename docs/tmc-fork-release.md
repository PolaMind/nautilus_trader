# TMC fork release and installation

This downstream fork retains upstream LGPL-3.0 licensing and upstream Rust rc10 version/user agent. The Python package is deliberately identified as **2.0.0rc10+tmc.1**, not the official 2.0.0rc10 wheel. The package/import names stay unchanged. Do not publish this local-version distribution to upstream PyPI or upstream release infrastructure.

## Accepted source

- Integration branch: `tmc/rc10`; upstream base `09d9233f940a52eeba235063367dc3338cd15313`.
- N01 source revision, N02 invalidation, N03 native publication/submit fence: PRs #1–#3 merged. Integration commit `ecdd35f46650ce5c1aa4c3da6cd1512647d06287` has the identical source tree as accepted N03b `5640acf0f6be834ea0b6a6512fe52fc083cef060`.
- Owner reported N03b all tests passed with B #127 `0fc40ceaf34a8836c172853f38753f1521185ac0`, native extension SHA-256 `c78e9a8394d01979a162b794c6edcf79787578eddaa52ffaad65ab7140cc5fb5`. Actual concurrent witness: 4 queued market events, pregrant [6,7], 3/1/0 ETH, one financial commit/outbox; A fee 2.21373 NAV 9997.78627, B fee 0.73791 NAV 9999.26209. Six reported fault scenarios passed. Raw Rust/crash counts not supplied. This is debug-extension evidence, not evidence for a new optimized wheel.
- The fence is a bounded local Hosted Sandbox mechanism, not a general exchange-order or latency guarantee.

## Build once on a resource-capable Linux x86_64 host

Use a clean checkout of the exact release candidate commit, CPython 3.14 (standard GIL), the repository Rust toolchain, uv, lld and existing build prerequisites. Reuse Cargo caches; never run cargo clean as a routine release step. The upstream feature set remains unchanged. The release profile uses ThinLTO, to reduce peak linker memory versus upstream fat LTO.

```bash
bash scripts/tmc/build-wheel.bash
```

Optional: set `CARGO_BUILD_JOBS=1` for less peak memory. Set `TMC_MANYLINUX=manylinux_2_35` only when intentionally targeting that glibc baseline; if incompatible, use a suitable older manylinux builder, never rename a wheel or bypass its audit. The default Maturin audit chooses the compatible platform tag. CPython version/ABI, architecture and glibc version must match the receiving machine. A manylinux_2_35_x86_64 wheel, for example, requires glibc >= 2.35 on x86_64. Ubuntu 22.04 commonly has glibc 2.35; inspect the actual machine:

```bash
uname -m
getconf GNU_LIBC_VERSION
uv python find 3.14
```

Output: `dist/tmc/2.0.0rc10+tmc.1/` with one .whl, build-manifest.json, SHA256SUMS. A clean venv smoke test imports the installed wheel, checks its version, added APIs and native extension hash. Smoke PASS is not full execution acceptance; run B's installed-wheel N03b regression and confirm receiving-machine compatibility before publishing.

## Publish the verified artifacts

After the release candidate is merged (identical tree) and the actual optimized wheel has passed acceptance, tag the **exact build commit** from build-manifest.json, not an unrelated later branch head. Use a prerelease because upstream rc10 is a release candidate. Do not overwrite tags or existing release assets; increment the local version for changed binaries. No upstream CI, R2, crates.io or PyPI upload.

```bash
cd /root/tmc-nautilus
out="$PWD/dist/tmc/2.0.0rc10+tmc.1"
(cd "$out" && sha256sum --check SHA256SUMS)
commit="$(uv run --no-project --python 3.14 python -c 'import json,sys;print(json.load(open(sys.argv[1]))["source_commit"])' "$out/build-manifest.json")"
git fetch origin tmc/rc10
git merge-base --is-ancestor "$commit" origin/tmc/rc10
tag=v2.0.0rc10+tmc.1
git tag -a "$tag" "$commit" -m "TMC NautilusTrader rc10 release 1"
git push origin "refs/tags/$tag"
gh release create "$tag" --repo PolaMind/nautilus_trader --verify-tag --prerelease \
  --title "NautilusTrader 2.0.0rc10+tmc.1" \
  --notes "Downstream TMC fork: N01–N03. Linux x86_64 CPython 3.14. See build-manifest.json for exact source and ABI." \
  "$out"/*.whl "$out/build-manifest.json" "$out/SHA256SUMS"
```

The GitHub tag provides the corresponding source under the original license. Retain the tagged source, original copyright/license and build instructions. Keep releases immutable in practice; never use `gh release upload --clobber`. If an upload is interrupted, inspect the release and hashes before resuming; do not silently replace assets.

## Install on another Ubuntu machine (no Rust)

After the release is published, use a fresh environment, not a running trading service. `gh` is optional; assets can also be downloaded from the release page in a browser.

```bash
mkdir -p ~/tmc-nautilus-wheel
cd ~/tmc-nautilus-wheel
gh release download v2.0.0rc10+tmc.1 --repo PolaMind/nautilus_trader \
  --pattern '*.whl' --pattern build-manifest.json --pattern SHA256SUMS
sha256sum --check SHA256SUMS
uv venv --python 3.14 .venv
uv pip install --python .venv/bin/python --no-build --no-deps ./*.whl
.venv/bin/python -I -c 'import nautilus_trader; from nautilus_trader.live import LiveNodeHandle; assert nautilus_trader.__version__ == "2.0.0rc10+tmc.1"; assert hasattr(LiveNodeHandle, "data_fence_status"); print(nautilus_trader.__version__)'
```

The release package has no mandatory Python dependencies (optional visualization extras remain available). A consuming project must lock the exact local version and release wheel URL/hash; `==2.0.0rc10` alone can match local versions under PEP 440. Do not replace the official-wheel B environment during N03b independent verification. Production B migration is U01d4 and is a separate change.

## Future maintenance

Only rebuild for demonstrated defects, upstream upgrade or new supported ABI/platform. No separate package index or permanent CI release matrix is needed for one wheel. New source or binary contents require a new local version and release; no overriding the existing tag/hash.


## R03-5a2 candidate (tmc.2)

Operator confirmed the Hyperliquid crate suite on `b276ac72ab37a4d6feb3ebac331dbbc5eb225884` after the subscription ordering and isolated logger-test corrections. The current release remains tmc.1. This candidate increments only the Python distribution version and matching workspace lock entry; Rust/upstream version and build feature set are unchanged.

Build from the exact clean candidate HEAD with `bash scripts/tmc/build-wheel.bash`, retaining the actual wheel, build-manifest.json and SHA256SUMS under `dist/tmc/2.0.0rc10+tmc.2/`. For the first comparative gate retain the existing Linux x86_64 CPython 3.14 glibc 2.39 target; portability to the older 2.35 host is a separate measured build/acceptance gate. No release publication or change to B's formal lock until actual artifact identity is available and the candidate passes B's installed-wheel regression. Never reuse or overwrite tmc.1 assets. A clean smoke result is not a rapid-churn or financial acceptance result.

## Deferred cleanup: retired N03 publication fence (R06-1)

B's `OrderedNativeSession` (R03+) uses a data-only `LiveNode` (`native_ingress.py`) paired with a synchronous `BacktestEngine` (`controlled_native.py`), and no longer installs a Sandbox execution client or calls `request_data_fence` / `NAUTILUS_DATA_FENCE`.

In `v2.0.0rc10+tmc.2`, when `request_data_fence` is never called (`state.lease` is `None`), `DataPublicationFence` immediately forwards `DataEvent`/`SystemEvent` and `authorize_submit` returns `Ok(())` for untagged orders. Because this leaves zero runtime/correctness impact on TMC, do **not** rebuild or bump the wheel solely to delete N03. Instead, remove the retired N03 code together with the next required fork change/rebuild (`tmc.3` or later):

- Delete `crates/live/src/node/fence.rs`.
- Remove fence wiring from `crates/live/src/node/mod.rs` (`mod fence;`, `publication_fence`, `fence_active`, `LiveNodeHandle` fence methods, and `NAUTILUS_DATA_FENCE=` order-tag authorization).
- Restore `crates/live/src/node/builder.rs` (`LiveNodeHandle::new()`), `crates/live/src/node/state.rs`, `crates/live/src/runner.rs`, `crates/live/src/python/node.rs`, and `python/nautilus_trader/live/__init__.pyi`.
- Remove fence-only `DispatchIngress` / `DispatchSender::with_ingress` / `DispatchMessage::message()` from `crates/common/src/live/sender.rs` and `crates/common/src/live/dispatch.rs`.
- Remove the 4 `LiveNodeHandle` fence method assertions from `scripts/tmc/build-wheel.bash`.

Retain N01 (`OrderBookDeltas.source_revision`), N02 (`BookInvalidation` signals), and the `tmc.2` Hyperliquid subscription command ordering fix.

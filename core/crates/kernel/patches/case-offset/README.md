# Per-ring case offset solver

The i_overlay patch adds a selector that sees the input ring index and the number
of segments produced by the original builder. It changes the per-ring strategy
only. The existing miter construction, default solver precision and final
positive-fill union are still used. The kernel trial applies the selector to
the i32 case path. It uses fragmentation when a ring constructs at least 1,024
segments and at least seven eighths of its source edges are no longer than the
absolute offset. This estimates overlap using the offset relative to the input
geometry. The i64 path uses the existing call.

## Precision-pass pair pruning

The dense i32 selector chooses `FragPrune`. On the serial fragment path,
after a pass schedules a precision increase, the splitter records the exact
endpoints of segments that received no column or border mark. After applying
the marks and merging, it remaps those endpoints to the new segment indices.
The next column sweep skips a pair only when both segments match. The column
layout and fragment boxes depend only on the exact endpoints. Only a proper
crossing can depend on the snap radius, and it always marks at least one
segment. All remaining pairs keep their original enumeration and operand order.

The final outline union, i64 offsets, tree fallback, ordinary fragment strategy
and multithreaded fragment path use their existing enumeration. The Case
selector is the only production caller that opts into `FragPrune`.

To reproduce the pruning source, extract `core/vendor/i_overlay-9.0.0` from
`99eea4055`, change into that extracted vendor directory, and run
`git apply --unidiff-zero /absolute/path/to/precision-pass-pair-pruning.patch`.
The original selector replay below still reconstructs the earlier isolated trial.

## Pinned source

Root Cargo resolves the checked-in i_overlay 9.0.0. Its registry archive SHA-256
is `a518dce2d7cf7e3758159747e7175c8b86ccdcd8d333dfcb7dbeb3eac2e324fc`
and its upstream revision is `26782e3b93f9b7d2516e7653f3d56eebc31af798`.
The archive omits the license texts. The vendor carries the [MIT](../../../../vendor/i_overlay-9.0.0/LICENSE-MIT)
and [Apache-2.0](../../../../vendor/i_overlay-9.0.0/LICENSE-APACHE) texts from that revision.

Of 137 archived Rust files, 133 match byte-for-byte. The ring selector and
precision-pass pruning patches account for the four changed files. The vendor keeps the
published library target, runtime dependency constraints and feature definitions.
Upstream test targets, development dependencies, and documentation assets are
outside the vendored build source. The [security record](../../../../vendor/i_overlay-9.0.0-security.json)
pins every retained file, and the security audit restores the registry package
identity in its advisory input.

Locked offline Cargo comparisons matched all package versions and resolved
features for native Core and renderer, the WASM page, renderer and both workers.
The root lockfile changes only the i_overlay source identity. Standalone CAD
resolved the same graph and lockfile and built byte-identical provider WASM and
bindings. Root and CAD `cargo deny` passed. The root advisory audit reports
`cookie` 0.18.2 and `url` 2.5.8 from byte-identical baseline and candidate audit
inputs.

## Release application comparison

The baseline was `b4f0ef8fd`, including the foam subtraction change. Both builds
used `scripts/build-web.py` in release mode. Chrome 156.0.8078.73 fetched each
site's verified page WASM in fresh profiles. Three rounds alternated build order
and committed wall thickness 2.50 and 3.00 mm, then clearance 0.52 and 0.62 mm.
Each timing starts at edit dispatch and ends at the first animation frame that
observes a fresh Case scene and render submission. All timed edits reached the
same fast preview mode in both builds.

| Demo | Edit | Baseline median | Patched median | Median paired change (range) |
| --- | --- | ---: | ---: | ---: |
| Split 42 | Wall | 559.3 ms | 443.1 ms | −117.3 ms (−148.7 to −82.6) |
| Split 42 | Clearance | 587.2 ms | 469.3 ms | −117.5 ms (−125.7 to −108.2) |
| Studio 60 | Wall | 208.8 ms | 211.1 ms | +2.2 ms (−21.4 to +29.0) |
| Studio 60 | Clearance | 241.3 ms | 288.2 ms | +6.3 ms (−13.1 to +87.2) |
| Macro 12 | Wall | 194.2 ms | 187.7 ms | −10.5 ms (−19.8 to +12.5) |
| Macro 12 | Clearance | 229.2 ms | 223.0 ms | −3.0 ms (−120.2 to +10.1) |

Each row has six matched edits. Split 42 improved in all twelve pairs. Median
time to the second animation frame fell by about 110 ms for both edit types,
and the median longest animation frame shortened by about 111 ms. Median
paired renderer submission and CAD worker intervals moved by less than 3 ms.
The two smaller controls had median paired second-frame changes within 1 ms.
Their end-to-end timings varied more, and Macro 12 clearance had a median
paired 18.1 ms increase in the longest frame across the post-edit window.
The page WASM was 563 bytes smaller with the patch.

## Ordered geometry and fabrication parity

The native replay compared 18 full assemblies with ordered diagnostics,
18 raw preparation results, 10 accepted preparation results with the PCB
reference, and 18 plate export outcomes. All 64 serialized records matched
byte-for-byte. The inputs covered the three demos, Split 42 with a moved MCU,
wall and clearance edits, rotated concavity, a split, dense holes, adjacent
and overlapping contours, and valid and invalid range-boundary inputs.
Component placement was exercised in the native replay. Release Chrome
timings covered wall and clearance edits.

The release CAD provider generated matching SHA-256 hashes for four full
assembly STEP exports and 54 verified body STL exports. STL verification
reports also matched. The focused Core kernel, mechanical and artifact suites
passed 461 tests, including exact ordered ring output for the activated path.

The local `.evidence/per-ring-*.log` files retain the release build and asset
identities, browser timings, geometry and export comparisons, and replay sources.

## Replay the isolated kernel trial

Use a clean checkout at `b4f0ef8fd`. Set `archive` to the path of the
cached i_overlay 9.0.0 crate archive. The trial extracts it under the checkout's
`target` directory. Cargo dependencies must be cached for the offline run.

```bash
(
    set -euo pipefail
    test -z "$(git status --porcelain)"
    patch_dir="$PWD/core/crates/kernel/patches/case-offset"
    trial_dir=target/per-ring-offset-replay
    mkdir -p target
    mkdir "$trial_dir"

    sha256sum --check <<<"a518dce2d7cf7e3758159747e7175c8b86ccdcd8d333dfcb7dbeb3eac2e324fc  $archive"
    tar -xzf "$archive" -C "$trial_dir"
    git apply --unidiff-zero --directory="$trial_dir/i_overlay-9.0.0" \
        "$patch_dir/i-overlay-9.0.0.patch"

    mkdir -p "$HOME/.cache/tmp"
    exec 9>"$HOME/.cache/tmp/boardstudio-build.lock"
    flock 9
    export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
    export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

    cp Cargo.lock "$trial_dir/Cargo.lock.original"
    git apply --unidiff-zero "$patch_dir/kernel.patch"
    trap 'cp "$trial_dir/Cargo.lock.original" Cargo.lock
          git apply --reverse --unidiff-zero "$patch_dir/kernel.patch"' EXIT
    override="patch.crates-io.i_overlay.path=\"$PWD/$trial_dir/i_overlay-9.0.0\""
    cargo update --offline --config "$override" -p i_overlay
    cargo nextest run --offline --locked --config "$override" -p boardstudio-core-kernel
)
```

The unmodified kernel suite passed all 117 tests. The patched suite passed all
118, including exact shape, hole, ring, and coordinate order for nearby and
overlapping solids, mirrored rings, dense holes, and an input near the case
coordinate limit across five offsets. The existing tests cover the successful
i64 fallback and its range error. A separate native corpus matched all 320
ordered results, with fragmentation selected in 232 cases.

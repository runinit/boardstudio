# Per-ring case offset trial

The i_overlay patch adds a selector that sees the input ring index and the number
of segments produced by the original builder. It changes the per-ring strategy
only. The existing miter construction, default solver precision and final
positive-fill union are still used. The kernel trial applies the selector to
the i32 case path. It uses fragmentation when a ring constructs at least 1,024
segments and at least seven eighths of its source edges are no longer than the
absolute offset. This estimates overlap using the offset relative to the input
geometry. The i64 path uses the existing call.

The published i_overlay 9.0.0 and 9.1.0 APIs keep the per-ring choice internal.
Cargo path overrides require the complete package source before resolution.
The trial uses the checksum-pinned registry archive and a local path override.
A clean checkout uses the registry package until a production source is
selected.

- The upstream route is a published release exposing a ring strategy selector.
  Re-run ordered-coordinate and release application comparisons before adopting
  the new version.
- The local route is a reviewed, provenance-checked vendor of the pinned
  package's build source and licenses, with the patch recorded separately.
  This fits the existing Cargo path override, offline resolution and CI model
  but adds 137 upstream Rust source files and a dependency maintenance
  obligation. A generated path override would instead add a prerequisite to
  ordinary Cargo, CI and security tooling.

## Reproduce the kernel checks

Use a clean checkout at this patch commit. Set `archive` to the path of the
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

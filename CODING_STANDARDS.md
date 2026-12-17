# Coding standards

Read when authoring or reviewing code. Mechanical rules live in `python3 scripts/check.py`; this
file holds the judgement calls that no check can make.

## Code & contracts

- **Keep one current BoardStudio representation.** Under [ADR-0046](docs/adr/0046-pre-release-compatibility.md),
  remove migrations, aliases, fallback readers, dual writers and defaults used solely for older
  BoardStudio data at cutover. Keep defaults that express current behavior. Verify current
  round trips and explicit rejection of unsupported versions without corrupting stored data.
  Preserve supported external formats and their independent checks.
- **Reuse the helper.** When the module or its neighbours already implement the geometry or
  arithmetic (`rotate` in `matrix/splay.rs`), call it and widen visibility if needed. A second
  hand-rolled copy drifts the first time one of them changes.
- **Keep the operation order of saved arithmetic.** Poses are persisted and hashed. Preserve
  floating-point evaluation order (`a + (b - c)` can differ from `(a + b) - c` in the last bit)
  and pin it with an exact-equality test. Because axis-aligned angles (`0°`/`90°`) and tolerance
  helpers (`close()`) mask float reassociation, pin a non-axis angle (`30°`/`37°`) and non-zero
  origin with `assert_eq!` or `.to_bits()` *before* extracting or consolidating math helpers.
- **Say why a pinned contract is pinned.** Any variant, flag, `debug-assertions` exception
  (`dioxus-cli-config`), or branch kept for a golden fixture (`core/tests/fixtures/boundary/transcript.json`)
  or runtime invariant carries a comment naming it so later cleanup does not undo it. Never delete
  invariant or "why" comments to pad LOC reductions (`check_reduction.py` excludes comments/blank lines).
- **Audit the full corpus before writing custom parsers or workarounds.** Before extending a custom
  format reader or repair layer (STEP, KiCad, etc.), measure entity/feature coverage across the
  entire asset corpus first; prefer a small permissive crate or general algorithm over per-fixture
  special cases.
- **Delete on cutover—never leave dual paths.** When replacing a subsystem (e.g., sync edits
  replacing queued tickets, derived symmetry replacing post-hoc reconciliation), delete the retired
  path in the same change or immediate follow-up rather than keeping both alive.
- **A fold is not a simplification—always prefer real simplification, refactoring, and deduplication.** Merging files verbatim or renaming a controller into its view removes zero complexity; actively deduplicate shared logic, collapse redundant state layers/prop-bags/indirection, and leave touched subsystems simpler than you found them.
- **Synchronous `Runtime::commit` needs no async settlement ceremony.** Handle
  `Result<AcceptedSnapshot, String>` inline at the call site; do not keep `PendingSettlement`,
  polling `use_effect`s, `committing` flags, generation/request-ID guards, or `ProjectionIdentity`
  memo mirrors for synchronous edits. Reserve a minimal counter/token strictly for genuinely async
  I/O (`DefinitionLoader`, worker jobs, storage).
- **Keep UI event adapters thin and one-way.** Normalize DOM events into pure `CanvasInteraction`
  events without cloning large `*Input` prop-bags or duplicating state in parallel `RefCell`s;
  dependencies flow downward (`workspace -> editor/canvas_adapter`, never
  `workspace -> workbench/editor_session`).
- **No panicking unwraps in production core or runtime.** Non-test code across `core/crates/*` and
  `web/crates/runtime` enforces `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`;
  propagate typed errors cleanly rather than trapping the browser WASM instance.
- **RAII DOM listeners only in UI code.** Never leak `Closure::wrap` + `.forget()` listeners in
  Dioxus components; bind window/document listeners through `ui_shared::DomEventListener` (or
  `host::renderer_host::Listener`-style RAII guards). Only permanent worker globals
  (`service_worker.rs`, `cad_worker.rs`) and self-releasing `Closure::once_into_js` are exempt.
- **Shared 3D viewport lives below workspaces.** `<Viewport3D />` and shared camera/scene helpers
  live in `web/crates/ui-shared/src/viewport_3d/`. Workspace crates (`case`, `parts`, `layout`,
  `pcb`, `workspaces`) must not depend sideways on `case`.
- **Keep pre-paint theme and WCAG AA contrast in sync.** Any palette edit in `web/tailwind.css`
  must pass `scripts/check-theme-contrast.py` across all four Theme × Appearance combinations and
  keep `FIRST_PAINT_THEME_HEAD` (`--canvas`) aligned in `scripts/build-web.py`.
- **Isolate high-frequency camera reactivity from workspace roots.** Keep `store.camera` reads
  inside `<svg viewBox>` viewport shells (`ReactiveSvgViewport` / `LayoutSvgViewport`) and zoom
  readouts, and compute live view rects via `camera_view_rect` inside pointer, wheel, and zoom
  handlers so zoom/pan does not re-render docks, inspectors, or static scenes; only subscribe higher
  when an active camera-dependent overlay requires it.
- **Avoid eager hidden DOM trees, uncached projections, and cross-tab router churn.** Do not set
  `keep_mounted: true` on collapsed `InspectorSection` / `Collapsible` containers that own no local
  drafts. Never call `resolved_document`, `captured_case_*`, or `CoreEngine::resolve_mechanical`
  inside per-part/per-cell loops or uncached across workspace mounts—reuse `store.resolved_document`
  and the `Weak<ProjectDoc>`-verified host caches (`captured_case_inputs_cached`,
  `resolved_mechanical_cached`), and gate router-level memos/layout bounds
  (`use_layout_runtime_providers`) on whether the active workspace actually needs them instead of
  keying on every `active_workspace` change.
- **Pass 3D mesh and line geometry as typed `Float32Array` buffers.** Never serialize mesh
  `positions`, `normals`, `colors`, or `lines` through `serde_json::Value` number arrays; route them
  through `SceneMeshBuffers` (`Rc<[f32]>` → `Float32Array`) so they hit `renderer/src/wasm.rs`'s
  single-copy fast path instead of per-coordinate JS/WASM boundary calls.
- **Instance repeated 2D SVG footprints with `<defs>` / `<use>` and inline primitives.** On 2D PCB
  and Layout canvases, deduplicate identical `(definition_id, generator_parameters, side)` footprints
  and pads into `<defs>` templates rendered via plain inline helpers (`render_footprint_graphics`,
  `render_graphic_element`) rather than per-primitive Dioxus components, referencing each template
  with `<use href="#..." />` while keeping per-part dynamic elements (selection courtyard, hit rect,
  reference label) on the instance `<g>`.
- **Keep base CSS layered and SVG classes explicit.** Keep resets in
  `web/assets/workbench-base.css` inside `@layer base` so Tailwind v4 `@layer utilities` win; give
  standalone vector icons explicit `fill-none stroke-current` classes, and give non-icon `<svg>`s
  inside `Button` an explicit `size-*` class (e.g., `size-full`) so `Button`'s
  `[&_svg:not([class*='size-'])]:size-4` rule does not shrink them to 16px.
- **Never allocate `Callback::new` in component render bodies.** Use `use_callback` or return plain
  struct/RSX parts directly (`use_layout_toolbar_parts`) instead of render-prop `Callback::new`,
  which leaks a new Dioxus callback handle on every re-render.
- **Scope shared UI bridges, panel policies, and workspace transient state.** Embedded inline
  previews (e.g., Parts Inspector 3D) must never register on main-stage control bridges
  (`Viewport3dControlBridge` requires explicit opt-in and LIFO unmount cleanup). Keep
  workspace-specific transient view state local to its workspace, and never overload narrow/mobile
  visibility booleans to drive unified desktop panels without an explicit pure policy helper.
- **Keep overlay, gesture, and reduced-motion ergonomics safe.** Handle sheet/overlay Escape via
  bubble-phase `dom::on_escape_key` so nested popovers, comboboxes, and draft inputs consume Escape
  first; dismiss layout-shifting toolbars/shelves on `pointerup` rather than `pointerdown` so
  in-progress canvas clicks/drags never shift mid-gesture; attach `stop_space_pan` to interactive
  stage/toolbar buttons in pan-capable canvases; and scope CSS transitions inside
  `@media (prefers-reduced-motion: no-preference)` (or match selector specificity in `reduce`) so
  active modifier classes cannot defeat reduced motion.
- **Do not duplicate host observers or add speculative helpers.** `host::renderer_host` already owns
  3D canvas `ResizeObserver` backing-buffer and camera viewport updates—never add a second wrapper
  `ResizeObserver` in UI crates that calls `fit()` and discards user orbit. Every new shared helper,
  prop, or CSS class must have a live production caller in the same change.
- **Compose shared UI chrome and inspector primitives—never hand-roll per-workspace shells.**
  Extract repeated toolbar, canvas, or inspector patterns into `web/crates/ui-shared` before
  rolling UI changes across workspaces. Every editing workspace stage toolbar must compose
  `ui_shared::stage_toolbar` (`render_stage_toolbar`, `use_stage_toolbar_state`,
  `stage_view_shelf`, `stage_choice_shelf`); 2D canvases share `ReactiveSvgViewport`'s drafting
  grid; and workspace inspectors compose typed `ui_shared::inspector_primitives` (`SectionHeading`,
  `StatusBadge`, `KeyValueRow`, `ChoiceRow`, `FindingCard`, `CompactListRow`) alongside
  `inspector_fields` instead of duplicating raw HTML/CSS class markup.
- **Never read a `ReactiveSlot` in its owning component, and keep Dioxus hooks unconditional.**
  `use_reactive_slot` bumps a version signal in `use_effect`, so reading `slot.current()` inside
  the component that provides it (directly or through a helper hook) creates an infinite
  re-render loop that freezes the browser main thread. Pass the owner's local value directly
  instead, provide shared context bridges (`Viewport3dControlBridge`) above any hook that reads
  them, and call all Dioxus hooks (`use_signal`, `use_callback`, `use_context`) before early
  `Option` returns.

## 3D caches, geometry & latency invariants

- **Retain intra-project warm 3D/CAD caches across scope switches.** Keep warm 3D/CAD caches,
  workers, and multi-slot `WARM_POOL` canvases across intra-project scope switches
  (`instance_id: None <-> Some(...)`), evicting only on project close or `session_epoch`
  change; never let unkeyed `Parts` or draft views clobber keyed Case/Layout 3D canvases, and
  never drop retained same-scope 3D/Case scenes on transient `!saved` (`Durability::Saving`).
- **Keep Case/DFM evaluation pure and geometry exact.** Never call uncached
  `resolved_mechanical_cached` in pre-paint UI hooks (use
  `mechanical_export_options_if_cached`); preserve `frame-outline` diagnostic order before
  `validate_base_inputs` when `gasket_board_outline` does not replace contours; and never batch
  overlapping shapes into a single `FillRule::EvenOdd` `geometry::overlay` slice.
- **Profile browser latency before deferring work.** When chasing browser latency, isolate
  bottlenecks natively first and measure `raf1`/`raf2`, `maxLoafMs`/`settleMaxLoafMs`,
  adjacent-tab sums, and multi-run medians against a `build-web.py` release build (see
  `chrome-wasm-profiling`) before guessing. Never add `sleep`/`setTimeout`/`yield` delays that
  shift work past `raf2` or into the settle window unless JSON `maxLoafMs`, `settleMaxLoafMs`,
  and the next tab's `ms` do not worsen; keep independent heavy worker jobs on separate lanes,
  ensure idle prefetch warms the exact artifact the foreground tab consumes (with foreground
  requests joining a matching in-flight job), and gate deferred follow-up work on the awaited
  async result rather than a fixed timer alone. Never coarsen canonical `core/` geometry or
  silently drop rendered UI features (`Shape::Text`, keepout cues, loading states) for
  frame/shader gains—optimize at the render/mesh boundary instead. Use demo boards as performance
  fixtures, base production optimizations on geometry and scene inputs, and verify across boards
  with different shapes, architectures, and model loads.
- **Maintain single-owner async guards and hook teardown.** Exactly one armed `Pending*` guard
  may own `pending` across await points (with zero awaits between disarm and handoff), and every
  delayed task in a shell/router hook must cancel on workspace change and in `use_drop`. UI action
  callbacks must validate captured `Scope` (`session_epoch`, `document_id`, `board_id`) and live
  target ownership inside their synchronous commit resolver, and reopenable async UI forms must tag each opening
  with a monotonic ID so cancelled loads cannot revive reopened state. Export cancellation releases
  worker resources immediately while keeping lease metadata until terminal `Settled` handling finishes
  so stale `"Cancelled."` banners stay suppressed after navigation.

## Cargo & build performance

- **Avoid redundant generic/component monomorphizations in release WASM.** Prefer concrete helpers
  and non-generic inner views over deeply parameterized Dioxus components so release `.wasm` stays
  lean alongside `strip = "debuginfo"`, `lto = "fat"`, and `panic = "abort"`.

- **Keep WASM dependency features unified.** Never add a private `web-sys` feature list (use
  `web-sys = { workspace = true }`). Before changing features or dependencies in `web/`,
  `web/crates/*`, or `renderer/`, verify with `cargo tree --locked --offline --target wasm32-unknown-unknown`
  across `page`, workers, and `renderer` that no leaf or host proc-macro feature diff duplicates
  Core or `web-sys` builds.
- **Avoid contagious features for local needs.** Do not enable graph-wide Cargo features
  (`serde_json/preserve_order`, broad codec defaults, oversized protocol crates) when a local
  helper or explicit sort suffices; Cargo unifies features across the build graph.
- **Audit user-facing surfaces when stripping crate features.** Passing existing tests is not proof
  a disabled feature is unused. Check what user syntax, formats, or saved files a feature gates and
  add a regression test for the boundary kept.
- **Benchmark build, profile, and sharding changes end-to-end.** Measure compile CPU, test/browser
  wall time, and `check.py release` `.wasm` sizes together. Reject changes that trade compile time
  for worse runtime or reload overhead.

## Tests & tooling

- **Native-first tests.** Pure controller, view-model, projection, and Dioxus `VirtualDom` tests
  belong in native `#[test]`. Reserve `#[wasm_bindgen_test]` and headless Chrome for genuine
  DOM/pointer/WebGL/worker/IndexedDB boundaries.

- **Minimalist test bar — one contract, one owner, real assertions.**
  - **Check relative motion in both directions.** Alongside nominal and symmetric
    cases, use unequal travel limits so reversing the sign changes the result.
    For example, move a plate from −0.1 to +0.4 mm with a 0.2 mm gap at rest.
    A fixed obstacle above must block and one the same distance below must clear.
  - **No vacuous or meta-tests:** Never test derived traits (`Serialize`/`PartialEq`/`Default`),
    constant tables, trivial getters/enum-to-string matches, `is_ok()`-only smoke checks, or
    test-only helper code (`step_accuracy`, lint helpers, assertion shims).
  - **One owner per invariant:** Test a rule once at its owning layer (never re-test `core/` or
    `ui-model` contracts through re-export proxies, upper `web/` crates, or `page_suite_tests`).
  - **Collapse repetitions and reuse builders:** Three or more cases differing only by input belong
    in one table-driven `#[test]`; build fixtures through crate test support (`core/tests/support`,
    `web/crates/runtime/src/test_support`, `cad/core/src/test_support.rs`) rather than cloning JSON literals.
  - **Assert contracts, not internals:** Never pin `Debug` formatting, internal vertex/entity IDs,
    heuristic cache numbers, global catalogue lengths, wall-clock timings, or exact UI/error prose.
  - **Delete on retirement:** Removing a legacy path or async ceremony removes its tombstones in
    the same commit; every test file under `scripts/` must be registered in `scripts/check.py`.
  - **Keep Python strictly as thin stdlib orchestration — domain tests belong in Rust:** Never test
    geometry, CAD, footprint, or catalogue logic in Python/JS scripts; reserve Python tests for
    silent-failure and security contracts (lockfile audit, CI policy, mutation restore, path-escape
    and build-lock safety) rather than 1:1 mocks of internal build-script choreography.

- **Review geometry changes before committing; name every weakened test.** A green
  `check.py quick` does not cover outline, mechanical, or case-compiler geometry on its own: before
  committing such a change made outside a reviewed wave, run a review pass on the diff (`/code-review`
  or a read-only review delegate). When a test fixture or assertion changed to make a test pass
  (a moved margin, a loosened bound, a renamed expectation), name it in the report with the
  behavior change it reflects, so a hidden regression never passes as a fixture tweak.

- **Guard test consolidation against silent coverage loss, float drift, and WASM feature leakage.**
  When refactoring or consolidating tests:
  - **Diff test discovery before and after:** Capture `cargo nextest list` for every touched crate
    before and after the batch so zero tests are silently dropped or skipped
    (`scripts/check_native_tests.py` enforces complete execution, and `autotests = false` crates
    require explicit target/module registration).
  - **Keep geometry/math assertions exact:** Never replace `assert_eq!` or `.to_bits()`
    float-pinning assertions with tolerance helpers (`close`/`assert_close`) during consolidation,
    preserve independent geometry/projection oracles (`cad/core/src/layered/tests/oracle.rs`,
    per-part datasheet nominals), and name any intentionally adjusted expectation per the geometry
    review rule above.
  - **Verify `test-support` isolation on WASM:** Whenever a `test-support` feature is added or
    wired into `[dev-dependencies]`, re-run
    `cargo tree --locked --offline --target wasm32-unknown-unknown` across `boardstudio-web`,
    workers, and `renderer` to confirm production/release `.wasm` builds never unify or pull test
    helpers.

- **Match surrounding tests and isolate shared browser state with RAII.** Follow sibling fixture
  shape and naming. Because `wasm-bindgen-test-runner` shares one document and WASM memory per
  crate, own mounted DOM roots, injected `<style>` nodes, and modified `localStorage` through RAII
  guards that tear down the render task and restore the shared state.
- **Keep one leaf helper per tooling contract.** Share leaf modules (`tailwind_tools`, `cargo_json`,
  `browser_tools`) instead of duplicating CLI discovery, Cargo JSON parsing, shallow `TMPDIR`/Chrome
  env setup, or asset staging across scripts. Avoid circular imports into `check.py` and keep
  launcher `exec`/output contracts aligned with `scripts/test-check.py`.

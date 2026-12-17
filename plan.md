# BoardStudio MCU, USB and enclosure refactoring plan

## 1. Assessment

**Start with the duplicated seam-gasket emitter.** It has the clearest deletion opportunity, existing independent geometry controls, and a small implementation boundary. Follow it with the Sandwich fit calculations, where the parallel implementations already disagree under certain inputs.

I reviewed the clean local `dev` checkout at `56805b7b1c2070e23782702f201929f1d4133744`, including the unpublished implementation, against `6ff09db21`. I read [AGENTS.md](/home/chris/01_Projects/ts-boardstudio2/AGENTS.md), [CODING_STANDARDS.md](/home/chris/01_Projects/ts-boardstudio2/CODING_STANDARDS.md) and the [implementation plan](/home/chris/01_Projects/ts-boardstudio2/docs/plans/mcu-sockets-usb-and-overlapping-case/plan.md).

The diff contains **193 files, 35,111 additions, 683 deletions and 34,428 net physical lines**.

| Category | Added | Removed | Net |
|---|---:|---:|---:|
| Production Rust | 12,751 | 511 | **12,240** |
| Rust tests, including inline tests | 15,510 | 104 | 15,406 |
| Eight generated CAD fixtures | 5,437 | 0 | 5,437 |
| Browser harness | 648 | 0 | 648 |
| Browser harness tests | 647 | 1 | 646 |
| Static footprint goldens | 66 | 66 | 0 |
| Mutation definitions | 24 | 0 | 24 |
| Documentation | 20 | 1 | 19 |
| Cargo manifests and lockfile | 8 | 0 | 8 |

Using the repository's [reduction counter](/home/chris/01_Projects/ts-boardstudio2/docs/plans/clean-slate-reduction/check_reduction.py:333), which excludes comments and blank Rust lines, the production increase is **10,082 code lines** and the Rust test increase is **14,048 code lines**.

Only 35.6% of the physical growth is production Rust. The six largest production contributions are `part_mount` (+724 code lines), `battery_under_controller` (+722), the Parts mechanical profile (+694), socket contracts (+677), Case mounting controls (+610), and KiCad socket hardware (+554).

The primary maintenance problem is repeated ownership of physical calculations and editing semantics across these modules. Several large files contain legitimate new capabilities and should remain intact.

## 2. Prioritized production refactors

Estimates below are net non-comment production code lines removed after introducing the replacement helpers. They are source-based estimates with approximately 30–50% uncertainty.

| Priority | Refactor | Correctness risk if left duplicated | Estimated reduction |
|---|---|---|---:|
| P1 | Share seam-gasket geometry and material emission | High | 70–95 |
| P1 | Consolidate Sandwich fit and USB headroom | High | 65–105 |
| P1 | Share resolved socket hardware dimensions and export traversal | High | 20–50 |
| P1 | Consolidate USB sweep preparation and wall fitting | High | 50–95 |
| P1 | Align battery target resolution and live fit | High | 15–40 |
| P2 | Share Case and Parts socket editing semantics | Medium-high | 85–135 |
| P2 | Consolidate footprint contact-group construction and layout precedence | Medium | 25–45 |
| P2 | Reuse overlap selection and resolved gasket geometry | Medium | 15–35 |
| P3 | Consolidate battery candidate construction | Medium | 15–30 |
| P3 | Simplify parametric mesh construction | Low-medium | 20–40 |
| | **Estimated production total** | | **380–670** |

### P1.1 — One seam-gasket emitter

**Best first small refactor.**

The rigid and gasket compilers independently construct almost the same physical seal.

- [two_piece.rs:545–656](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/two_piece.rs:545) builds the rigid seal, called at [line 528](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/two_piece.rs:528).
- [assembly.rs:1427–1528](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal/assembly.rs:1427) builds the gasket seal, called at [line 243](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal/assembly.rs:243).

Both implementations offset the outer and inner rings, reverse holes, calculate centerline perimeter with the same fallback, construct body IDs, emit the gasket body and append identical silicone material records.

**Canonical owner:** [compilers/overlap.rs](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/overlap.rs:169), alongside the existing seam-seat calculation. Reuse [region_ids_for_rings](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/shared.rs:103) and [push_gasket_element_body](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/shared.rs:789).

Implement a shared seal emitter accepting the structural contours, caller-resolved region IDs, validated groove dimensions, configuration, revision and output. Delete both emission loops.

Preserve three distinctions:

- Rigid derives region IDs from `section.bottom_outer`. Gasket derives them from `self.rings` while emitting against `self.outer`.
- Gasket retains its additional minimum-wall, suspension-pocket and tower checks in [internal/overlap.rs:128–168](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal/overlap.rs:128).
- Seal emission remains separate from the subtractive groove operation. Preserve operation ordering, contour winding, material quantities, exact IDs and absence of a suspension explosion group.

**Acceptance:** identical body and material records for single-region, split-region, tilted, no-seal and invalid-seal fixtures. Preserve both the rigid [groove and BOM test](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/two_piece/tests.rs:1196) and gasket [suspension and BOM test](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/tests/gasket_tests.rs:2718).

### P1.2 — Make Core authoritative for Sandwich fit

The Case inspector duplicates calculations it already requests from Core.

| Case implementation | Existing Core equivalent |
|---|---|
| [sandwich_upper_view:35](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/sandwich_top.rs:35) | [sandwich_upper_geometry:821](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:821) |
| [sandwich_raise_view_to_fit:85](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/sandwich_top.rs:85) | [sandwich_raise_top_to_fit:954](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:954) |
| [sandwich_usb_view:118](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/sandwich_top.rs:118) | [sandwich_resolve_usb:914](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:914) |
| [SandwichTopSection:224–248](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/sandwich_top.rs:224) | [sandwich_fit_report:1044](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:1044) |

**There is an existing semantic discrepancy.** When USB already fits, Core's report uses the current upper-frame top as the USB contribution to the recommended minimum. Case uses the actual USB top plus minimum roof.

For example, with an 8 mm upper top, a 6 mm USB top, a 1.5 mm roof and 0.5 mm clearance, assuming other constraints are lower, the Case calculation recommends 8 mm while Core's report recommends 8.5 mm. The existing [Core test](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:1488) masks this difference because switch access dominates.

Make the actual required USB roof the canonical contribution. Add that failing control before changing the report. Preserve the existing Case behavior and prevent repeated Fit actions from increasing an already fitting stack.

Then consume `SandwichFitReport.upper`, `.usb`, `.min_recommended_top_z`, `.bolt_span` and `.bolt_validation` directly. Delete the parallel UI geometry and USB-resolution types, recommendation wrapper and raise calculation. Retain the UI-only slider conversion, active-board switch aggregation, missing-anchor handling and layer ID presentation.

Two additional controls are necessary:

- [sandwich_anchored_top_z:781](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:781) sums layer thicknesses before adding the plate origin. [sandwich_stack_elevations:743](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/datums.rs:743) accumulates from the origin. Pin nontrivial fractional stacks before consolidating their arithmetic.
- [emit_usb_headroom_assistance:255](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/sandwich.rs:255) processes every automatic opening. Its [existing USB fixture](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/sandwich.rs:741) even sets `cable: None`. Add a real USB fixture and a tall non-USB decoy before restricting USB-specific guidance to cable-enabled ports. Treat this as a separate correctness change.

### P1.3 — Resolve socket dimensions once and project them into each consumer

[part_mount.rs:607–623](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/part_mount.rs:607) and [KiCad socket_hardware.rs:34–47](/home/chris/01_Projects/ts-boardstudio2/core/crates/artifact/src/artifact/kicad/socket_hardware.rs:34) independently calculate retained carrier height, housing clamping and pin dimensions.

These values feed three production representations:

- Mechanical occupancy through [part_geometry.rs:366](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/part_geometry.rs:366).
- Typed BOM pieces through [socket_hardware.rs:93–109](/home/chris/01_Projects/ts-boardstudio2/core/crates/artifact/src/artifact/kicad/socket_hardware.rs:93).
- Parametric model emission through [socket_hardware.rs:351–380](/home/chris/01_Projects/ts-boardstudio2/core/crates/artifact/src/artifact/kicad/socket_hardware.rs:351).

Add a small `ResolvedPartMount` hardware-dimensions projection in mechanical-base. Delete artifact's `mount_z_spans` and the duplicate clamping. Keep the actual world-space occupancy and KiCad face-relative lowering separate. Their coordinate systems and floating-point operation order differ.

Also share the board traversal at [socket_hardware.rs:560](/home/chris/01_Projects/ts-boardstudio2/core/crates/artifact/src/artifact/kicad/socket_hardware.rs:560) and [line 587](/home/chris/01_Projects/ts-boardstudio2/core/crates/artifact/src/artifact/kicad/socket_hardware.rs:587). The PCB handoff requests both outputs independently at [pcb_handoff.rs:68](/home/chris/01_Projects/ts-boardstudio2/web/crates/runtime/src/pcb_handoff.rs:68) and [line 149](/home/chris/01_Projects/ts-boardstudio2/web/crates/runtime/src/pcb_handoff.rs:149).

Use a per-export evaluated mounting result, with separate BOM and model projections. Keep the existing standalone export entry points for other callers.

**Critical invariants**

- Explicitly disabled 3D models still contribute physical BOM hardware.
- Legacy sockets and explicit Direct produce no invented hardware.
- Preserve stacked support faces, PCB thickness, the separate 1.6 mm model-origin adjustment, reverse mounts and explicit transforms.
- Preserve identical copper, electrical pads, nets, primary-form-only model attachment and stable asset IDs.
- Preserve the existing socket codec and its legacy rectangle and oriented-quad support.

The existing [KiCad integration tests](/home/chris/01_Projects/ts-boardstudio2/core/crates/artifact/src/artifact/kicad/socket_hardware.rs:918) already provide a strong boundary for this work.

### P1.4 — Consolidate USB preparation and repeated wall fitting

The actual aperture calculation already has a good owner in [ports/access.rs:97](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports/access.rs:97). The duplication surrounds it.

- [Board port preparation:346–409](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports.rs:346)
- [Display roof relief:24–137](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/top_windows/usb_relief.rs:24)
- [Case mount summary:223–267](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/part_mounting.rs:223)
- [Fixed daughterboard preparation:172–226](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/attachments/daughterboard.rs:172)

Move board-mounted aperture preparation into mechanical-base using the evaluated placement, effective interface, resolved mount and configuration. Reuse the existing [kernel port helpers](/home/chris/01_Projects/ts-boardstudio2/core/crates/kernel/src/ports.rs:18), while preserving the compiler's explicit invalid-interface diagnostics. Delete Case's second interface lookup and sweep setup, and share the oriented rectangle construction with display relief and daughterboards.

Keep the different depth policies. Roof relief extends to the overmold shoulder, placement reserves bounded reach plus web, and the finished cut reaches the actual shell. Fixed daughterboards retain zero board travel.

There is also repeated work within a single cut:

1. [cut_port:1053](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports.rs:1053) computes straddled bodies.
2. [fitted_wall_reach:1095](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports.rs:1095) recalculates their reach.
3. [split_port_across_bodies_with_radius:710](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports.rs:710) recomputes straddled bodies.
4. [The cut loop:752](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports.rs:752) fits the points again.

Have the existing intersection traversal retain each body's index, Z overlap and reach. Pass that result through the cut stage. Preserve independent post-cut validation, per-body film snapping, seam-seal interruption, insert fallback and diagnostic ordering.

The previous `PortVerticalSweep` at [ports.rs:57–76](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports.rs:57) lost its production caller in this diff. Remove it after confirming the internal crate's public API boundary.

### P1.5 — Align under-controller battery resolution

The main solver already has a canonical owner in [battery_under_controller.rs:669–715](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_under_controller.rs:669).

Repeated target and mount resolution occurs in:

- [Battery diagnostics:523–561](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery.rs:523).
- [Auto-placement edit:41–65](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/edit/changes/battery.rs:41).
- [Pocket construction:135–153](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/sculpting/wedge.rs:135).
- [Live snapshot:19–40](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/live_interference/snapshot.rs:19).
- Initial and final committed fits at [resolve.rs:292](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/resolve.rs:292) and [line 923](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/resolve.rs:923).

**Source-level parity risk:** live snapshot construction collects every controller in the document. Committed [target resolution:170–211](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_under_controller.rs:170) rejects controllers owned by another board. A cross-board live target can therefore enter a different resolution path. Runtime reproduction remains outstanding.

Use a single typed target-to-mount resolver and one borrowed definition index per snapshot or resolve pass. Reuse the existing [EvaluatedPartIndex](/home/chris/01_Projects/ts-boardstudio2/core/crates/kernel/src/matrix/layout/adoption.rs:362) pattern. Share the ready/unready fit dispatch currently repeated in [live_interference/types.rs:257–273](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/live_interference/types.rs:257). Preserve the distinction between committed identity diagnostics and live unknown-obstacle blocking.

Keep the initial and final geometry solves because their stock, bounds and keepouts can change. Reuse only the unchanged resolved controller data.

**Do not collapse provisional auto-placement into committed acceptance.** The fast seating pass at [battery_under_controller.rs:761](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_under_controller.rs:761) and constrained fallback at [battery.rs:128–172](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/edit/changes/battery.rs:128) deliberately have less information than committed resolution. Preserve the provisional UI guidance and subsequent switch, support, tilt and pocket checks.

### P2 — Remove repeated editing and construction rules

| Opportunity | Evidence and implementation |
|---|---|
| Socket draft conversion | [Case:272–382](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/part_mounting.rs:272) and [Parts:219–338](/home/chris/01_Projects/ts-boardstudio2/web/crates/parts/src/parts/mechanical_profile.rs:219) implement nearly identical choices, drafts, preset mapping and assembly construction. Move the shared pure vocabulary into `web-ui-model`. Keep Case's Inherit option and explicit Direct override distinct from Parts' unchanged-value preservation and library-level Direct clearing. Reuse Core housing dimensions instead of Parts' copied preset numbers. |
| Optional MCU contacts | [Nice Nano:113–141](/home/chris/01_Projects/ts-boardstudio2/footprints/src/generators/ceoloide/mcu_nice_nano.rs:113) and [SuperMini:127–155](/home/chris/01_Projects/ts-boardstudio2/footprints/src/generators/ceoloide/mcu_supermini_nrf52840.rs:127) duplicate sorting, pad-ID conversion, footprint Y conversion and optional group assembly. Add a helper beside [base_socket_groups:158](/home/chris/01_Projects/ts-boardstudio2/footprints/src/generators/ceoloide/mcu_promicro.rs:158). Keep generator-specific coordinates and emission ordering local. |
| Layout selection | [Parts effective_layout:29–53](/home/chris/01_Projects/ts-boardstudio2/web/crates/parts/src/parts/socket_layout.rs:29) mirrors [Core resolve_socket_layout:208–249](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/part_mount.rs:208). Let Core return the selected layout and provenance. Allow definition-only selection without instance overrides. Retain validation at the production resolver boundary and editable invalid drafts in Parts. |
| Overlap selection | [DFM:1083](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/dfm.rs:1083) and [Case:93](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/shell_joint.rs:93) reproduce [tilt::overlap_spec_for_architecture:33](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/tilt.rs:33). Reuse the existing selector and delete both matches. Keep mutable preview validation and gasket initialization separate. |
| Gasket shell resolution | [Assembly:808](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal/assembly.rs:808) and [live publication:1100](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal/assembly.rs:1100) resolve the same section. [Early publication:263](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal.rs:263) makes this repeat even before closure planning. Resolve once per gasket compilation and borrow the result. Preserve early live output on blocked builds and the structural fallback. |

### P3 — Smaller, bounded opportunities

- **Battery search.** [Manual search:459–467](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_search.rs:459) and [under-controller search:1129–1137](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_search.rs:1129) repeat dimension swapping. Their candidate constructors at [line 538](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_search.rs:538) and [line 1148](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_search.rs:1148) differ primarily by placement. Share those leaf operations. Preserve deterministic search ordering, controller-specific web scoring and the 96-exact-solve cap.
- **Parametric mesh.** [push_prism:64](/home/chris/01_Projects/ts-boardstudio2/web/crates/runtime/src/parametric_sockets.rs:64) and [push_box:133](/home/chris/01_Projects/ts-boardstudio2/web/crates/runtime/src/parametric_sockets.rs:133) both emit rectangular solids. Share geometry emission only if triangle sequence, normals, winding and exported STL bytes remain identical. Their current face order differs. Drop this item if preserving compatibility consumes the savings.
- **Bounds.** Replace repeated footprint bounds loops in [part_mount.rs:744](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/part_mount.rs:744) and [Case part_mounting.rs:206](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/part_mounting.rs:206) with [geometry2d::points_bounds](/home/chris/01_Projects/ts-boardstudio2/core/crates/kernel/src/geometry2d.rs:422), retaining explicit non-finite and degenerate rejection.

## 3. Test and fixture consolidation

A separate **approximately 180–350 test and harness code lines** look removable without sacrificing unique controls.

| Repetition | Recommended deletion |
|---|---|
| Four nearly identical 2×12 controller fixtures | [Battery search:1882](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/battery_search.rs:1882), [battery edits:355](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/edit/battery_tests.rs:355), [live interference:1674](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/live_interference/tests.rs:1674) and [sculpting:2963](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/sculpting/tests.rs:2963). Introduce one controller-definition builder in existing [mechanical-base test support](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/test_support.rs:187). Leave specialized poses, clearances, battery options and assertions at their callers. |
| Identical wedge/trim extraction | [Rigid tests:1376](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/compilers/two_piece/tests.rs:1376) and [gasket tests:3066](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/tests/gasket_tests.rs:3066). Share the operation reader through existing test support. Retain independent rigid and gasket fixture construction and expected plane checks. |
| Catalogue lookup | [usb_prepared_passage_tests.rs:18](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical/src/mechanical/tests/usb_prepared_passage_tests.rs:18) can use [catalogue_definition:168](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/test_support.rs:168) after confirming the same generator identity. |
| UI/Core agreement tests | Retire [sandwich_usb_view_agrees_with_core_resolution:5692](/home/chris/01_Projects/ts-boardstudio2/web/crates/case/src/mechanical_settings/tests.rs:5692) when the duplicate UI calculation disappears. Move any unique invalid inputs to Core. Keep mounted controls, accepted patch values and custom upper-layer selection assertions. |
| Browser mocks and duplicated project snapshots | [Overlap mocks:757](/home/chris/01_Projects/ts-boardstudio2/scripts/test-run-drag-browser.py:757), [Sandwich mocks:855](/home/chris/01_Projects/ts-boardstudio2/scripts/test-run-drag-browser.py:855) and [socket mocks:927](/home/chris/01_Projects/ts-boardstudio2/scripts/test-run-drag-browser.py:927) repeat smoke-object setup and whole-project literals. Share fixture builders and remove call-list choreography already exercised by the real tours. Retain stuck revisions, unexpected persistence, missing controller cards, failed restoration and other silent-failure controls. |
| Browser tour dispatch | [Standalone placement:2294–2297](/home/chris/01_Projects/ts-boardstudio2/scripts/run-drag-browser.py:2294) and [combined suite:2907–2910](/home/chris/01_Projects/ts-boardstudio2/scripts/run-drag-browser.py:2907) repeat the same four calls. Share their ordered tour sequence while preserving different setup and restoration requirements. |

Keep the actual [construction tours](/home/chris/01_Projects/ts-boardstudio2/scripts/run-drag-browser.py:2278). They cover browser persistence, slider preview versus commit, catalogue insertion, socket edits, USB roof actions and restoration across genuine UI boundaries.

### Independent verification that must survive

| Boundary | Why it remains independent |
|---|---|
| [Tagged port-cut validation](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-base/src/mechanical/ports/access.rs:230) and [prepared-stock validation](/home/chris/01_Projects/ts-boardstudio2/core/crates/kernel/src/case/readers/usb_passage.rs:376) | The first checks semantic cuts and printable films. The second reconstructs remaining material from finished operations, catching missing or misleading cut metadata. |
| [Gasket motion validation](/home/chris/01_Projects/ts-boardstudio2/core/crates/mechanical-compilers/src/gasket/internal/motion/validation.rs:178) and [USB material reconstruction](/home/chris/01_Projects/ts-boardstudio2/core/crates/kernel/src/case/readers/usb_passage.rs:110) | They have related section mathematics but different collision policies, motion frames and conservative treatment of unsupported operations. Avoid sharing their acceptance decisions or complete material evaluators. |
| [Preview connectivity](/home/chris/01_Projects/ts-boardstudio2/core/crates/body-preview/src/bands.rs:106) and [exact CAD construction](/home/chris/01_Projects/ts-boardstudio2/cad/core/src/layered/build.rs:13) | Preview checks band connectivity before final sculpting. Exact CAD establishes connectivity throughout operation processing. |
| [Live fixture freshness](/home/chris/01_Projects/ts-boardstudio2/core/crates/body-preview/tests/wave4_sections.rs:668) and [exact CAD section probes](/home/chris/01_Projects/ts-boardstudio2/cad/core/src/layered/tests/prepared_geometry.rs:487) | The first protects against stale prepared fixtures. The second independently verifies material and air in exact solids. Preserve all eight committed snapshots and their negative probes. |
| [Actual footprint projection](/home/chris/01_Projects/ts-boardstudio2/footprints/tests/mcu_socket_baseline.rs:61) and contact-group metadata | Expected mounting contacts must continue to be checked against generated pads. Generating expectations through the same helper would conceal indexing defects. |

## 4. Implementation sequence and verification gates

### Batch 1 — Small, high-confidence deletions

1. Extract the seam-gasket emitter.
2. Share optional MCU contact-group construction.
3. Reuse the overlap architecture selector.
4. Consolidate controller fixtures and wedge readers.

Keep each change independently reviewable. The first commit should contain only the seam emitter and its necessary characterization controls.

### Batch 2 — Correctness-sensitive ownership

5. Establish Sandwich recommendation and non-USB regression controls, then consolidate the fit implementation.
6. Introduce shared socket hardware dimensions and per-export traversal.
7. Share Case/Parts socket drafts and effective layout selection.

### Batch 3 — Geometry and live resolution

8. Share board USB aperture preparation.
9. Remove duplicate pre-cut wall intersection work.
10. Reuse resolved gasket sections.
11. Align battery target resolution, live fit and committed mount reuse.
12. Consolidate battery candidate construction.

### Batch 4 — Remaining simplification

13. Reduce browser mock scaffolding and dispatch duplication.
14. Attempt mesh consolidation only with exact compatibility evidence.
15. Measure cumulative production and test reduction separately.

### Required negative controls

| Area | Controls that must fail under the corresponding regression |
|---|---|
| Mounts and footprints | Restore the 5 mm offset, include a jumper via as a mounting pin, incorrectly populate an optional group, reverse a back-side transform, ignore explicit Direct or collapse mirrored parts sharing a reference. |
| BOM and KiCad | Duplicate a primary footprint, change pad/net/copper output, remove physical BOM items when models are disabled, overwrite an explicit transform, or merge distinct oriented housing specs. |
| USB | Omit the top, seam, tongue, bezel or insert cut, leave a thin film, place a same-Z decoy cut elsewhere, double moving travel, enlarge a fixed aperture, or miss asymmetric plate/foam intrusion. |
| Overlap | Change structural perimeter, refill the cavity, register an automatic lip under overlap, remove an authored lip, alter gasket compression, lose region IDs, or violate the tilted skirt edge allowance. |
| Sandwich | Raise an already adequate stack on repeated Fit, choose a lower frame, move PCB/plate/battery datums, accept an invalid height, or issue USB-specific guidance for an unrelated port. |
| Battery | Accept a wrong-board controller, exclude another component's obstacle, accept an obstructed cable, miss a shared-Z socket collision, change deterministic candidate ranking, or promote provisional placement to accepted fit. |
| UI | Lose custom pin or housing values through unrelated edits, confuse Inherit and Direct, commit a preview-only change, or break undo/redo and save/reload. |

### Verification policy

- Before extracting persisted geometry calculations, pin exact equality at a non-zero origin and a non-axis rotation such as 37°. Preserve floating-point evaluation order.
- Run targeted `cargo nextest` suites for affected crates through `scripts/with-build-lock.sh`. Include mechanical-base, mechanical-compilers, mechanical, artifact, footprints, runtime, Case and Parts as appropriate.
- Run the existing [mutation specification](/home/chris/01_Projects/ts-boardstudio2/docs/plans/mcu-sockets-usb-and-overlapping-case/mutations.json) for `restore-fixed-mcu-standoff` and `omit-top-usb-share`. Update mutation anchors when the cut implementation moves, and require a passing baseline, killed mutant and verified restoration.
- For geometry batches, run the body-preview Wave 4 section suite, exact CAD suite and fixture freshness comparison. No fixture regeneration or golden update should be needed for a behavior-preserving refactor.
- Run repository tooling, quick checks and the full `scripts/check.py --with-case-live` gate after integration, with current providers and the shared build lock. Review geometry changes independently before acceptance.
- Require removal of the duplicated implementations and a non-positive production code delta for each refactoring batch. Treat projected savings as advisory. Reject cosmetic file moves, new unused helpers, weakened controls and speculative cross-document caches.

## 5. Expected outcome and limits

The defensible initial target is **380–670 fewer production code lines plus 180–350 fewer test/harness lines**, or roughly **560–1,020 lines overall**, while preserving the independent CAD and prepared-stock evidence. The larger benefit is eliminating parallel implementations that can silently disagree about the same hardware.

I would avoid a broader rewrite of `ResolvedPartMount`, the socket codec, the mechanical compiler architecture or the rendering pipeline. Their current boundaries are largely appropriate. The plan focuses on duplicated computations and ownership within those boundaries.

This was a read-only source review. The growth measurements and caller relationships were verified locally. Runtime discrepancies remain source-derived findings pending the specified regression controls. No files were edited, no builds or tests were run, and no commits, delegation, PR actions or pushes were performed. The previously recorded software acceptance and outstanding physical-fit limitations remain separate from this review.

# Universal MCU Socket Mounting, Pluggable USB-C Openings, Adjustable Sandwich Top Case, and Overlapping Two-Piece Enclosure Plan

**Status:** Waves 0–4 complete on local `dev`. Software acceptance passed at `eef099f3f`. Physical fit remains unverified.

### Final acceptance

- Independent review found no blockers. Follow-ups cover asymmetric plate and foam motion relative to fixed USB ports, missing seam, tongue, bezel and insert cuts, FDM bridging, fixture freshness, and the socketed USB roof action in Chrome.
- Formatting, repository tooling, quick and full `./scripts/with-build-lock.sh python3 scripts/check.py --with-case-live` passed. The full run passed 3,311 native tests and 438 CAD tests, with 11 native and 3 CAD skips. An earlier offline cache cleanup timeout cleared in isolation and in the complete rerun with `BOARDSTUDIO_CHECK_JOBS=2`.
- The eight exact CAD fixtures are compared to live preparation. For intentional geometry changes, regenerate with `./scripts/with-build-lock.sh cargo test -p boardstudio-body-preview --test wave4_sections dump_wave4_cad_fixtures -- --ignored` and review the geometry diff before acceptance.
- Battery auto-placement is provisional until resolved against switches and supports. The preview checks disconnected bands before final sculpting. Exact CAD checks connectivity after each operation. Prepared USB validation conservatively treats cross bores, sloped pockets and perimeter chamfers as uncut stock.
- Measure the proposed 2.41 mm socket seating height, USB datum and 0.5 mm battery lead allowance on hardware. Split 42 can require a thinner overlap or a different seal to meet recess and wall limits.

### Wave tracker

- Wave 0 landed through `392497f20`. Independent review found no blockers. Follow-up fixes preserve socket presets and battery placement through edits, validate imported layouts and battery targets, and diagnose invalid cable envelopes. Formatting, repo/tooling and quick passed after provider refresh (3,108 native passes, 10 skipped, 430 CAD passes, 3 skipped). The five baseline defects remain intentionally reproduced until their owning waves.
- Wave 1 landed through `8a2dcec9e`. Independent review found no blockers. Provider refresh, formatting, repo tooling and quick passed (3,146 native and 430 CAD passed, 10 and 3 skipped). Wave 3 must expose imported USB cable opt-in and explicit contact population. Stacked tails still assume primary board thickness. Wave 4 must verify prepared stock independently.
- Wave 2 landed through `043ad5418`. The independent review found no blockers. Follow-ups added rigid driver clearance, preserved authored lips and clipped tilted skirts. Formatting, repo tooling and quick passed with 3,228 native and 430 CAD tests passed, 10 and 3 skipped. A near-limit gasket drop with chin and tilt can finish shorter after clipping. Physical measurements remain outstanding.
- Wave 3 landed through `6f38f123d`. Independent review passed. Formatting, repo tooling and quick passed at `c00d129ca` (3,283 native and 430 CAD passed, 10 and 3 skipped). Review follow-up added active-board switch access to Sandwich fit, provisional battery guidance and placement history coverage (391 focused tests passed, 3 skipped). Fixed daughterboards use the separate attachment path.
- Wave 4 started with the fixed 5 mm offset control in `mutations.json`. Running `scripts/mutation-check.py` with `--only restore-fixed-mcu-standoff --command "cargo test -p boardstudio-footprints --test footprints_integration wave1_bundled_mcu_models_carry_only_the_pcb_origin_offset"` passed the baseline, killed the mutant and restored the original file.

- Wave 4 prepared USB and skirt DFM merged at `d25399e4e`. The same mutation runner with `--only omit-top-usb-share --command "cargo test -p boardstudio-core-mechanical --lib overlapping_usb_prepared_passage_verifies_clear_and_omitted_cuts_block"` passed the baseline and caught remaining top-case stock at 0–3.5 mm. Restoration succeeded.

**Base commit:** `b63b76be2` (`dev`)  
**Originating planning thread:** Astra High (`gpt-6.3-astra`, `reasoningEffort: "high"`) — `thread:delegated-task:command%3Amcp%3A454e62e5-3155-414a-a2d7-5c1e562782b9%3Adelegate-task%3Aplan-mcu-sockets-usb-cutout-overlapping-case-astra-high-02`  
**Implementation routing:** Top-level coordinator on `codex` / `gpt-6.3-astra` (`reasoningEffort: "low"`) delegating parallel wave lanes (`isolation: "worktree"`) to **Spark 1.3 Max via Muse** (`muse` / `muse-spark-1.3`, `reasoningEffort: "max"`).

---

## Executive Recommendation

Resolve the socketed MCU as a single physical assembly across arbitrary pin layouts (`SocketLayout` + `SocketKind`), derive pluggable USB-C cable access from that resolved assembly (adding live upper-bezel height control and USB roof fit assistance for Sandwich enclosures), and introduce an orthogonal overlapping/telescoping two-piece shell option that preserves existing suspension and closure mechanisms. All preview, interference, clearance, BOM, KiCad, and CAD B-rep consumers must share these resolved datums and geometry.

---

## 1. Findings & Root Causes

### Workstream A — MCU Mounting & Sockets

| Finding | Source |
|---|---|
| `SocketKind` defines only vertical displacement (`Direct = 0`, `MillMaxLow = 2.5`, `PinHeader = 5.0`); no paired PCB/MCU hardware is modeled. | `contracts/rust/src/case.rs:894` |
| Library defaults and per-instance overrides already have separate storage (`mechanical_profile.socket` vs `properties["socket"]`). | `core/crates/model/src/model/components/parts.rs:109`, `:185` |
| Stack resolution reads the override before the definition default, supports nested stacks, and detects cycles; an unset socket defaults to `0.0 mm`. | `core/crates/mechanical-base/src/mechanical/part_stack.rs:85-194` |
| Both bundled MCU generators independently hardcode a **5 mm socket stack** when positioning the STEP model. | `footprints/src/generators/ceoloide/mcu_nice_nano.rs:82`, `mcu_supermini_nrf52840.rs:87` |
| The shared ProMicro generator defines two plated pin rows at `X ±7.62 mm` (`mcu_promicro.rs:188-203`) plus jumper vias; its 3D model emission only adds the MCU body (`mcu_promicro.rs:459`), while `mcu_nice_nano.rs:103` also emits optional/reversible pads. | `footprints/src/generators/ceoloide/mcu_promicro.rs:188-203`, `:459`; `mcu_nice_nano.rs:103` |
| Synthesized controller volumes receive the stack offset, while authored clearance volumes follow a separate transform that currently omits it. | `core/crates/mechanical-base/src/mechanical/part_geometry.rs:294-324`, `:493-545` |
| The Case inspector collects mounting rows, but its socket selector and patch helpers are test-only (no production Case control emits `SetSocket`, while Parts only exposes legacy choices). | `web/crates/case/src/mechanical_settings/part_mounting.rs:23-69`, `state/source.rs:137`, `web/crates/parts/src/parts/mechanical_profile.rs:536` |

- **Prior geometry reference:** `ergogen/library/scripts/assembleNanoSockets.py:8-28` and `ergogen/library/manifest/kicad.json:33` position two KiCad 1×12 socket strips against nominal ProMicro holes and provide a reference for verification (though production hardware must be generated parametrically for arbitrary pin layouts).

### Workstream B — USB-C Cable Opening (Image 1 Reference)

Visual defect (user Image 1): the USB-C receptacle sits misaligned against the upper edge / parting seam, clipped by the bezel with no clearance for a USB-C plug boot/overmold.

- The hardcoded `5 mm` MCU 3D model offset disagrees with the resolved mechanical Z datum (`0 mm` when unset) by up to `5 mm`.
- `mcu_nice_nano.rs:58-73` and `mcu_supermini_nrf52840.rs:58-73` declare a tight `10 × 4.5 mm` receptacle-only opening (`z_bottom = 1.5 mm`), with no cable boot / overmold geometry or insertion depth.
- `core/crates/mechanical-base/src/mechanical/ports.rs:328-439` adds socket elevation, side reversal, process clearance, and gasket travel, but models no plug overmold envelope.
- `ports.rs:522-550` uses three rays and each body's broad exterior contours to compute wall reach.
- `ports.rs:646-685` clips cuts across multiple bodies, while thin-film elimination (`ports.rs:878-922`) only runs for single-body cuts.
- `ports.rs:593-644` rounds the horizontal XY corridor prior to vertical extrusion rather than producing a rounded aperture perpendicular to the cable axis.
- `core/crates/mechanical-compilers/src/compilers/two_piece.rs:691-730` copies top-case openings onto upward alignment tongues, but does not ensure an unobstructed insertion path across arbitrary overlapping walls or roofs.
- `core/crates/mechanical-compilers/src/compilers/top_windows.rs:71-84` handles top-facing windows without guaranteeing pluggable roof/bezel clearance above edge connectors.

### Workstream C — Non-Sandwich Overlapping Two-Piece Case & Sandwich Top Height (Images 2–5 References)

User reference images establish four key requirements for non-sandwich two-piece cases:
- **Image 2 (2D gasket cross-section):** Bottom inner skeleton holds the PCB/plate gasket shelf and bottom-entry closure screws; top case outer skirt drops outside the bottom perimeter walls, receiving screws from beneath.
- **Image 3 (3D tilted wedge cross-section):** Structural wedge bottom tray carries components/battery/gaskets; top case drops a perimeter shroud over the outside walls with an optional silicone gasket at the step seam.
- **Image 4 (exploded custom case):** Bottom skeleton carries internal ribs, standoffs, battery/silicone pockets, gasket ledges, and mounting bosses; top shell wraps over the exterior of the bottom skeleton.
- **Image 5 (exploded wrap-around two-piece case):** Shallow exposed bottom skeleton tray (weights, cavity, locators) + deep overlapping top shroud with rear USB notch slipping over the bottom skeleton with variable drop coverage.

Codebase findings:
- `core/crates/mechanical-compilers/src/compilers/two_piece.rs:253-320` derives both shells from one shared outer perimeter; its existing skirt runs *upward* from the parting seam to the plate rather than downward around the bottom skeleton.
- `core/crates/mechanical-compilers/src/gasket/internal/assembly.rs:729-775` builds bottom tub and top band from the same `self.outer` perimeter, and `assembly.rs:563-596` can add an implicit magnetic alignment step. Both `two_piece` and `gasket` compilers must share the overlapping shell geometry.
- **Sandwich top-case height:** Currently fixed at `3 mm` default upper bezel (`web/crates/case/src/mechanical_settings/architecture.rs:79-109`), editable only awkwardly in generic layer tables (`architecture.rs:920-933`), with diverging upper wall elevation paths across `core/crates/mechanical-base/src/mechanical/battery_fit.rs:562-584` and `datums.rs:144`, `:610`.

---

## 2. Workstream A — Universal MCU Socket Mounting & Parametric Hardware

### A1. Separating Pin Layout (`SocketLayout`) from Mounting Style (`SocketKind`)
- Extend `SocketKind` (backward-compatible v10 serialization; retain `Direct`, `MillMaxLow`, `PinHeader`, and `Custom` unchanged) with a paired assembly variant specifying:
  - **PCB-side socket preset:**
    - **Mill-Max 315 series** (`315-43-112-41-003000` / `315-93-112-41-003000` class: `2.54 mm` pitch, `1.80 mm` insulator, **`2.41 mm` (`0.095 in`)** proposed nominal above-board seating datum pending physical measurement verification)
    - **4.5 mm low-profile machined sockets** (`4.5 mm` nominal, compatible with thin batteries such as 301230 between rows)
    - **Standard 2.54 mm female pin headers** ( paired with square male pin header strip + retained plastic carrier)
    - **Configurable custom socket assembly** (explicit housing height, pin style, and seating datum)
  - **MCU-side mating pin preset:** individual machined round pins (Mill-Max 3302/3320 or cut 0.6 mm round pins), bare/diode-leg pins, standard square male pin header with retained carrier, spring pins, or direct solder.
- Keep persistence in existing `properties["socket"]`, `mechanical_profile.socket`, and `PartMountingChange::SetSocket` pathways (do not invent a second socket property):
  - Unset instance inherits definition default.
  - Explicit `Direct` overrides a socketed definition to 0 mm without adding hardware.
  - Legacy saved values retain exact Z datums and add no unrequested hardware.

### A2. Universal Contact-Group Geometry (`SocketLayout`)
Do **not** hardcode 2×12 ProMicro assumptions (`±7.62 mm` max):
- Introduce `SocketLayout` in `contracts/rust/src/part_types.rs` describing arbitrary mounting contact groups independently of `SocketKind`:
  - Actual mounting pad IDs / XY coordinates on the part footprint
  - Pitch, row orientation, and spacing
  - Populated position count
  - Construction mode (continuous strip vs individual socket receptacles)
  - Requirement flag (`required` vs `optional`, e.g., extra center/debug/battery pads)
- **Known MCU generators (`footprints/src/registry.rs` & `ceoloide/*`):** Declare exact socket contact groups explicitly so jumper vias and optional reversible pads (e.g., `mcu_promicro.rs:188`, `mcu_nice_nano.rs:103`) are excluded unless opted in.
- **Imported / custom footprints (`core/crates/model/src/model/components/parts.rs` & `web/crates/parts/src/parts/mechanical_profile.rs`):** Auto-group suitable through-hole mounting pads into candidate contact groups, with manual group selection/editing/toggle in the Parts editor.

### A3. One Unified `ResolvedPartMount` & Under-MCU Occupancy
- Introduce a pure resolver returning `ResolvedPartMount`:
  - Mounting face, recursive parent stack via `part_stack.rs` (handling `reverse_mount`, reversible SuperMini flags, mirrored split halves, and separate 1.6 mm PCB origin offset vs socket elevation), and final MCU board Z datum.
  - Individual per-group PCB socket housing bands, solder tails, and contact positions.
  - Individual per-group MCU pin bodies, retained header plastic carriers, and solder protrusions.
  - Controller PCB/component envelope and USB-C receptacle center Z datum.
- Emit **separate** occupancy volumes per socket strip/pin group rather than one solid block under the MCU, keeping the corridor between rows usable for discrete components or an explicit `BatteryPlacement::UnderController { part_id }` mode (checking actual XY corridor between rows + underside height + lead clearance without deepening the bottom case for above-PCB conflicts).

### A4. Parametric 3D Hardware, BOM, KiCad & UI
- **Parametric generation:** Generate continuous plastic strips, female socket contacts, mating round/square/bare pins, and split strips for any `(pitch, row count, pin count, gap)` without per-pin-count static STEP files (treat existing 2×12 `assembleNanoSockets.py` STEP as a verification reference only).
- **Separate explosion & ownership:** Attach PCB-side socket strips to the PCB group and MCU-side pins/headers to the MCU group; emit **zero duplicate electrical footprints/pads/nets**. Preserve explicit custom model transforms and disabled model flags.
- **Mechanical assembly BOM:** Add typed electronic mounting BOM items (populated strip counts, strip lengths/positions, pin counts, part descriptions) separate from fabricated case bodies.
- **UI (`Case` & `Parts`):** Expose **MCU mounting** in the Case inspector alongside Parts presets: socket style, mating pin style, resolved seating height, automatic per-group summary (e.g., `Left socket: 12`, `Right socket: 12`, `Additional: 3 optional`), total populated pins, calculated under-MCU clearance, and calculated USB-C center Z.

---

## 3. Workstream B — Pluggable USB-C Cable Access (All 2-Piece, Overlapping & Sandwich Cases)

### B1. Cable Access Volume (`PortInterface`)
- Keep `PortInterface` as connector datum and add an optional typed cable access spec:
  - Receptacle center & mating axis
  - Plug nose width/height and **overmold/boot** width/height (`12.35 × 6.5 mm` USB-IF Type-C Rev 1.2 compliance reference -> **`13.35 × 7.5 mm`** practical default with `0.5 mm`/side clearance before gasket travel, plus optional custom cable overmold override)
  - Seating offset from receptacle face to overmold shoulder and max permitted recess depth.
- Retain existing behavior for TRRS, switches, and custom non-USB ports; recognize MCU USB interfaces via generator metadata / stable interface IDs.

### B2. Swept Insertion Path & Multi-Body Compilation
- Derive connector center Z directly from `ResolvedPartMount`.
- Apply `effective_gasket_travel` (`downward_travel + upward_travel + tolerance`) **exactly once** to moving board/plate hardware (never to fixed case-mounted daughterboards).
- Carry the larger overmold envelope inward whenever wall recess depth exceeds exposed plug nose length so a USB-C boot actually seats.
- Stage 1 (pre-placement): reserve complete access corridor + required DFM web in `KeepoutMap` (including any perimeter bezel expansion).
- Stage 2 (post-shell/attachment): intersect the swept corridor independently with every encountered body/band (bottom tub, alignment tongue, upper bezel, descending skirt, side panels, inserts), applying thin-film elimination on **every** body, removing obstructed alignment tongue segments, creating intentional open-top/open-bottom notches when the corridor breaches a shell edge, and cutting through-apertures in port inserts (or marking blanks).
- Use conservative rectangular `SubtractPrism` cuts first so every planar/B-rep consumer stays aligned; optionally add an aperture-normal rounded rectangle operation only if added end-to-end across contracts, readers, body preview, B-rep, and DFM.

### B3. Independent Verification & DFM
- Reuse prepared geometry motion-validation solids to verify zero remaining stock inside the swept plug corridor at both gasket travel extremes across seam, tongue, bezel, and exterior skirt.
- Emit actionable blocking Case diagnostics when a port cannot fit safely (excessive recess, missing structural roof, insert clash, blocked DFM bridge/CNC tool reach) rather than silently clipping the connector.

---

## 4. Workstream C — Adjustable Sandwich Top Case & Non-Sandwich Overlapping Two-Piece Enclosure

### C1. Adjustable Sandwich Top-Case Height & USB Clearance Assistance
- Expose dedicated controls in **Construction** (`web/crates/case/src/mechanical_settings/architecture.rs`) backed by the authoritative v10 Sandwich layer list:
  - **Top case height** slider + numeric input measured above the switch plate (edits standard Sandwich upper bezel thickness directly, or designated upper frame in custom multilayer Sandwich stacks without shifting PCB/plate/bottom plate/battery).
  - **Top case wall thickness**, **Top case elevation**, **USB-C clearance**, **Minimum recommended height**, and **Fit to components** action.
- Unify Sandwich upper wall elevation across `battery_fit.rs:562-584`, `datums.rs:144`, `:610`, `sandwich.rs`, and `preview.rs`.
- When the resolved USB-C envelope requires more headroom above the plate than current upper bezel height provides, offer explicit choices:
  - **Raise top case to fit** (preserves a DFM-valid enclosed roof above USB-C)
  - **Open USB notch to top edge** (keeps lower top profile where structurally sound)
- Validate switch access, keycap travel, bezel surrounding clearance, and through-bolt length automatically.

### C2. Overlapping Two-Piece Construction (`ShellOverlapSpec`)
- Keep `EnclosureArchitecture` as single authority (`ADR-0043`). Add optional `overlap: Option<ShellOverlapSpec>` (`None` = existing flush seam, omitted in v10 JSON) to `TwoPieceSpec`, supporting `TwoPiece`, `TopMount`, `BottomMount`, `IntegratedPlate`, and `Gasket { two_piece: Some(...) }`:
  ```rust
  pub struct ShellOverlapSpec {
      pub drop_mm: f64,
      pub skirt_thickness_mm: f64,
      pub radial_clearance_mm: f64,
      pub edge_clearance_mm: f64,
      pub seam_gasket: Option<SeamGasketSpec>,
  }
  ```
- Resolve a shared `ShellSection`:
  - `bottom_outer` = structural perimeter required by interior cavity, closure bosses, and suspension ledges (preserved unchanged so interior fit/gasket geometry never shrinks).
  - `skirt_inner = offset(bottom_outer, radial_clearance)`
  - `skirt_outer = offset(skirt_inner, skirt_thickness)`
  - `skirt_lower_z = structural_parting_z - drop` (clipped cleanly along tilted wedge underside profiles to respect `edge_clearance_mm` at partial or near-full coverage).
- **Bottom skeleton & top shroud:**
  - Bottom keeps floor, battery pocket (flat-floor and tilted wedge), perpendicular stock checks, bosses/ribs, and lower gasket shelves.
  - Top integrates upper gasket seats, bezel, reinforced blind screw receivers, descending exterior skirt, and full-depth USB-C cutouts/notches.
- **Closures & seam gasket:**
  - Keep bottom-up screw installation (`grip length`, blind roof, driver clearance vs skirt).
  - Keep magnetic rails on opposing structural mating lands; suppress redundant automatic magnetic alignment lips when telescoping skirt walls register the shells.
  - Optional `SeamGasketSpec` (off by default) sits cleanly at the outer step seam without altering plate/PCB suspension preload.
- **UI & Live Placement (`architecture.rs`, `LivePlacementContext`):**
  - Split `LivePlacementContext` into structural perimeter (mounts/lands/battery boundary — excluding sliding gap!) vs exterior shroud perimeter (overall dimensions & USB reach).
  - Fix `architecture.rs:195-202` so Gasket two-piece architectures share the **Exterior joint (`Flush` / `Overlapping`)** UI with drop/thickness/clearance/seam-gasket sliders and vertical section visualization.

---

## 5. Cross-Workstream Data Flow

```text
MCU SocketKind + universal SocketLayout (contact groups)
  ↓
ResolvedPartMount (board datum, parametric strip/pin geometry & occupancy, USB center Z)
  ↓
USB swept cable corridor (overmold + travel + recess depth) & Sandwich upper height assistance
  ↓
Battery fit (UnderController | flat-floor pocket | wedge), gasket supports & closure placement
  ↓
ShellSection (structural bottom skeleton + Flush or Overlapping exterior top skirt / Sandwich top bezel)
  ↓
Multi-body USB cutouts, seam relief, thin-film elimination & prepared-geometry validation
  ↓
Live 3D preview, DFM, STEP/STL bodies + reference hardware, KiCad PCB (no dup copper), & BOM
```

---

## 6. Revised 6-Stage / Phased Wave Implementation Plan

Execution follows the revised 6-stage dependency order across Waves 0–4:
1. Universal MCU socket layouts
2. Parametric mounting hardware & under-MCU clearance/BOM
3. USB-C cable access & multi-body relief
4. Adjustable Sandwich top case & USB fit assistance
5. Overlapping two-piece construction (rigid & gasket + wedge/pocket integration)
6. Integrated validation across CAD, renderer, interference, KiCad, BOM, DFM, and UI

### Wave 0 — Contracts & Baseline Regressions (Stage 0)
- `contracts/rust/src/case.rs`, `contracts/rust/src/part_types.rs`
- `core/crates/model/src/model.rs`, `model/components/parts.rs`, `model/mechanical.rs`, `model/enclosure.rs`
- `core/crates/model/src/mechanical/change.rs`
- `core/crates/mechanical/src/mechanical/edit/{changes/construction.rs, metadata.rs, tests.rs}`
- `core/crates/mechanical-base/src/mechanical/ports/tests.rs`
- `core/crates/mechanical-compilers/src/compilers/two_piece/tests.rs`
- **Exit gate:** Existing v10 files round-trip bit-identically; regression tests reproduce the 5 mm MCU offset mismatch, undersized USB corridor, seam thin-film bug, fixed Sandwich upper limit, and flush-only two-piece construction.

### Wave 1 — Universal MCU Layouts, Parametric Hardware & USB-C Access (Stages 1–3)
- **Lane A (MCU layout & parametric hardware):**
  - `+ core/crates/mechanical-base/src/mechanical/part_mount.rs`
  - `core/crates/mechanical-base/src/mechanical.rs`, `part_stack.rs`, `part_geometry.rs`, `keepouts.rs`, `clearance.rs`, `resolver.rs`, `profiles.rs`
  - `footprints/src/registry.rs`, `footprints/src/generators/ceoloide/{mcu_promicro.rs, mcu_nice_nano.rs, mcu_supermini_nrf52840.rs}`
  - `core/crates/mechanical/src/mechanical/tests/clearance_tests.rs`
- **Lane B (USB-C cable access & top-window relief):**
  - `+ core/crates/mechanical-base/src/mechanical/ports/access.rs`
  - `core/crates/mechanical-base/src/mechanical/{ports.rs, ports/tests.rs, outline_prep.rs, datums.rs}`
  - `core/crates/mechanical-compilers/src/compilers/{top_windows.rs, top_windows/tests.rs, attachments/daughterboard.rs, attachments/port_inserts.rs}`
- **Exit gate:** Arbitrary contact groups (2×12, 2×14, 2×20, asymmetric 1×10+1×12, +optional pins) resolve exact PCB sockets + MCU pins and one unified USB-C datum across front/back/flipped/mirrored/stacked boards, with verified swept USB-C cable openings and negative DFM controls.

### Wave 2 — Adjustable Sandwich Top, Overlapping Two-Piece Case & Battery/Wedge (Stages 4–5)
- **Lane C (Sandwich adjustable upper bezel & Overlapping shells):**
  - `+ core/crates/mechanical-compilers/src/compilers/overlap.rs`
  - `core/crates/mechanical-compilers/src/compilers.rs`, `shared.rs`, `sandwich.rs`, `two_piece.rs`, `two_piece/{profile.rs, shells.rs, tests.rs}`, `rigid.rs`
  - `core/crates/mechanical-base/src/mechanical/{shell_builder.rs, rules.rs, stack.rs, datums.rs}`
- **Lane D (Gasket & closure integration):**
  - `core/crates/mechanical-compilers/src/compilers/gasket.rs`
  - `core/crates/mechanical-compilers/src/gasket/internal/{assembly.rs, envelope.rs, closures.rs, magnetic_rails.rs, planning.rs, motion/validation.rs}`
  - `core/crates/mechanical-base/src/mechanical/{joints.rs, placement.rs}`
  - `core/crates/mechanical/src/mechanical/tests/{gasket_tests.rs, gasket_motion_tests.rs}`
- **Lane E (Battery `UnderController`, flat-floor pocket & wedge integration):**
  - `core/crates/mechanical-base/src/mechanical/{battery.rs, battery_fit.rs, battery_height_map.rs, battery_search.rs, tilt.rs}`
  - `core/crates/mechanical-compilers/src/compilers/sculpting.rs`, `sculpting/wedge.rs`
  - `core/crates/mechanical/src/mechanical/edit/{changes/battery.rs, battery_tests.rs}`
- Coordinator integrates shared contracts, `datums.rs`, and `resolve.rs`.
- **Exit gate:** Adjustable Sandwich upper height (`Raise top case` vs `Open USB notch`), Flush + Overlapping shells across partial/deep skirt drops, screws/magnetic rails, optional seam gasket, wedge tilt, flat-floor pocket, and `UnderController` battery fit all pass with unchanged gasket compression.

### Wave 3 — Parametric 3D Models, BOM/KiCad Export, Live Placement & UI Controls
- **Lane F (Parametric hardware models, KiCad & BOM):**
  - `footprints/src/models.rs`
  - `core/crates/artifact/src/artifact/kicad.rs`, `kicad/{planning.rs, generation.rs, output.rs}`
  - `core/crates/kicad-source/src/preview.rs`
  - `web/crates/runtime/src/{bundled_models.rs, case_preview.rs, model_delivery.rs, pcb_handoff.rs, mechanical_package.rs, runtime/mechanical_export.rs}`
  - `ergogen/library/manifest/{kicad.json, default-models.json, sources.json}`
- **Lane G (Live interference, preview & Case/Parts UI):**
  - `core/crates/mechanical-compilers/src/preview.rs`
  - `core/crates/mechanical/src/mechanical/live_interference/{snapshot.rs, lowering.rs, placement_draft.rs, battery_section.rs}`
  - `web/crates/case/src/mechanical_settings.rs`, `mechanical_settings/{architecture.rs, gasket.rs, part_mounting.rs, battery_section.rs, sections.rs, state.rs, state/source.rs, tests.rs}`
  - `web/crates/parts/src/parts/mechanical_profile.rs`
  - `web/crates/ui-shared/src/viewport_3d/{assembly_projection.rs, assembly_layers.rs}`
- **Exit gate:** Committed socket, Sandwich height, and overlap skirt edits survive undo/redo and save/reload; Case & Parts inspectors update 3D hardware occurrences, section view, BOM, KiCad output (zero duplicate copper/nets), and live interference cleanly.

### Wave 4 — DFM, CAD B-Rep Parity & Integrated Acceptance (Stage 6)
- `core/crates/mechanical-compilers/src/{resolve.rs, stages.rs, construction.rs}`
- `core/crates/mechanical-base/src/mechanical/{dfm.rs, dfm/rules.rs, dfm/tests.rs}`
- `core/crates/kernel/src/case/readers.rs`, `core/crates/body-preview/src/bands.rs`
- `cad/core/src/layered/{build.rs, validation.rs, tests/prepared_geometry.rs, tests/oracle.rs}`
- `core/tests/gasket_features.rs`, `web/crates/workspaces/src/demo_projects/tests.rs`
- **Exit gate:** Prepared IR, body preview, exact CAD STEP/STL sections, DFM, mutation controls (e.g., reverting the 5 mm offset or omitting a skirt/top-shell USB cut must fail tests), CAD test suite, and full `scripts/check.py --with-case-live` pass cleanly.

---

## 7. Recommended Defaults & Final Caveat

- **MCU presets:** Mill-Max 315 (`2.41 mm` proposed nominal, pending physical measurement verification), `4.5 mm` machined sockets, standard `2.54 mm` female/male headers, and `Custom` (plus `Direct`).
- **USB-C opening:** Auto-size to USB-IF overmold + clearance (`13.35 × 7.5 mm` before gasket travel), with optional custom boot override.
- **Sandwich upper bezel:** Live height slider above plate + `Fit to components`, offering `Raise top case to fit` vs `Open USB notch to top edge`.
- **Two-piece joint:** `Flush` default for existing v10 files; `Overlapping` preserves interior cavity dimensions and expands exterior (`radial_clearance + skirt_thickness`) with adjustable drop and off-by-default optional `seam_gasket`.
- **Physical verification note:** Geometric checks validate nominal CAD clearance and DFM rules only; final mechanical tolerance verification requires measuring the seated height and USB connector datum on a representative printed/assembled hardware sample.

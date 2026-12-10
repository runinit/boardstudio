---
status: accepted
touches:
  - core/crates/mechanical-base/
  - core/crates/mechanical-compilers/
---

# Build Case previews from incomplete boards and verify manufacturing exports

## Mechanical configuration ownership

- **Auto** applies when `mechanical == None && !mechanical_disabled`. Case
  resolution synthesizes a default configuration from the current board at
  read time, for both the project-level board and physical instance targets.
- **Authored** applies when `mechanical == Some(configuration)`. An explicit
  mechanical edit to an Auto target seeds its changes from the synthesized
  configuration and persists the result in one undoable edit.
- **Disabled** applies when `mechanical == None && mechanical_disabled`.
  Removing the stack records this intent so saved manual Case bodies can
  still be used without restarting synthesis.

Reading a document or opening Case leaves the accepted document and its revision
untouched. Edits resolve against the accepted document at execution time under
[ADR-0005](0005-resolve-queued-edits-at-execution.md) and preserve the single
writable authority in [ADR-0014](0014-document-authority-and-captured-lifetimes.md).
The additive fields keep existing format v8 documents readable.

## Case-only outline fallback

Case resolution first uses the current usable board contour. When it is absent
or blocked by PCB-only outline rules, eligible placed components can seed a
temporary Case envelope. Utility parts and parts excluded from outline generation
cannot seed the fallback. Case emits a warning identifying that the envelope is
provisional. A board needs a usable contour or an eligible component to enter
mechanical preparation. Saving, routing readiness and missing electrical
connections have their own gates.

The envelope belongs to resolved Case inputs. Both fixed and linked PCB outlines
retain their geometry and ownership under
[ADR-0001](0001-fixed-edited-outlines.md) and
[ADR-0002](0002-linked-outline-refinements.md). PCB export still uses the board's
active outline and its PCB validation rules.

## Preview and manufacturing verification

**Preview Buildable** means the current Case inputs can produce geometry for
inspection. **JLCPCB DFM Verified** requires passing the checks for the selected
JLCPCB process profiles on the exported bodies. Export-grade binary STL also
requires watertight, consistently oriented two-manifold topology after
quantization to `f32`, positive signed volume, and outward normals recomputed
from the quantized triangles. The verification report records triangle count,
bounds, volume, topology results and tessellation deflection.

`Runtime::generate_current` retains `CadOperation::Exact` verification.
Manufacturing exports use captured inputs and can run before the Case viewport
has opened, preserving [ADR-0015](0015-exact-generated-cad-and-mesh-preview-scope.md)
and [ADR-0016](0016-export-ownership-is-separate-from-preview-currency.md).

See the [implementation plan](../plans/auto-case-and-jlcpcb-dfm/plan.md) for the
profile baselines and delivery waves.

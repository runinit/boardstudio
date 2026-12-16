# Architecture decisions

Accepted decisions, oldest first. Read one when you change the area in its last column. A new ADR
gets the next number and a row here; `scripts/check-adr-index.py` (part of
`python3 scripts/check.py repo`) fails for an ADR that is not listed.

| ADR | Decision | Read when you change |
|---|---|---|
| [0001](0001-fixed-edited-outlines.md) | An edited board outline is a separate copy and stays fixed when components move. | outline edits |
| [0002](0002-linked-outline-refinements.md) | An accepted outline refinement stays linked to its components; Freeze makes a fixed copy. | outline suggestions and refinements |
| [0003](0003-rust-footprint-generators-in-core.md) | Footprint generators are Rust inside Core; the JavaScript is gone. | footprint generators |
| [0005](0005-resolve-queued-edits-at-execution.md) | A commit is an intent; Core resolves each queued edit against the accepted document when it runs. | edit queuing and resolvers |
| [0006](0006-replace-document-for-import-and-recovery.md) | Whole-document replacement is reserved for import and recovery. | `ReplaceDocument` or an edit resolver |
| [0007](0007-matrix-gestures-edit-named-parameters.md) | Matrix gestures edit named placement parameters through Core. | matrix placement, stagger, splay |
| [0008](0008-linked-halves-stay-linked.md) | A mechanical pair keeps everything linked; exceptions are explicit. | mechanical features of a pair |
| [0009](0009-generator-parameters-checked-in-core.md) | Core checks generator parameter types and names. | generator parameters |
| [0010](0010-mirrored-half-is-a-core-maintained-reflection.md) | A mirrored half is a Core-maintained reflection with explicit exceptions. | mirrored halves, correspondences |
| [0013](0013-save-before-publication-and-explicit-recovery.md) | Publish the accepted document only after saving; retry retained results without replaying edits and recover explicitly after unknown outcomes. | saving, accepted state and recovery |
| [0014](0014-document-authority-and-captured-lifetimes.md) | Keep one writable document authority and operation-specific lifetimes; preview recovery respects automatic-preview mode with bounded retry. | application ownership, scope changes, asynchronous results and preview recovery |
| [0015](0015-exact-generated-cad-and-mesh-preview-scope.md) | Generate exact case/PCB output from accepted inputs; keep keycap and vendor preview meshes distinct from manufacturing authority. | CAD construction, STEP export and preview geometry |
| [0016](0016-export-ownership-is-separate-from-preview-currency.md) | Keep exports independent of disposable previews; distinguish active-work ownership from final delivery checks. | export capture, cancellation and delivery |
| [0017](0017-forgiving-vendor-previews-with-preserved-source.md) | Allow repaired and partial vendor previews with explicit diagnostics; preserve originals and do not infer whole-model clearance from incomplete geometry. | vendor STEP import, repair admission and preview errors |
| [0018](0018-distinguish-collision-observations-from-clearance-guarantees.md) | Show approximate collision findings with limitations; reserve clearance conclusions for supported accuracy. | collision checks, measurements and uncertainty reporting |
| [0019](0019-reject-stale-saves-and-reclaim-assets-conservatively.md) | Reject stale multi-tab saves and defer automatic asset cleanup when references or editor lifetimes are uncertain. | save conflicts, recovery and asset reclamation |
| [0020](0020-validate-portable-project-packages-in-core.md) | Validate portable project packages and asset integrity in Core under bounded resource use. | project archive import, export and integrity checks |
| [0021](0021-test-real-workflows-natively-and-browser-behavior-mounted.md) | Test real Session/Core workflows natively with shared controls; retain targeted mounted browser coverage. | workflow test adapters, test doubles and browser coverage |
| [0022](0022-static-local-first-rust-application-with-worker-execution.md) | Keep core workflows local in a static Rust-owned browser app; isolate heavy work and preserve active offline clients during updates. | hosting, execution placement and offline updates |
| [0023](0023-distinguish-mounted-daughterboards-from-embedded-circuits.md) | Keep mounted daughterboard circuitry separate from host-owned embedded copies and require explicit electrical joins. | module mounting, circuit embedding and host electrical ownership |
| [0024](0024-share-reversible-pcb-routing-not-half-firmware-configuration.md) | Share reversible PCB routing while resolving each half's firmware key positions and MCU mapping from its actual assembly and jumpers. | reversible boards, jumper configurations and per-half firmware |
| [0025](0025-delete-a-removed-halfs-exclusive-pcb-design.md) | Delete a removed half's exclusive PCB design and accessories in one undoable edit; preserve shared and surviving data. | topology reduction, PCB deletion and shared-design ownership |
| [0026](0026-decouple-firmware-role-from-physical-side.md) | Allow either physical half to be central where supported; keep firmware role independent of left/right and keymap position. | split firmware roles, target selection and side ordering |
| [0027](0027-save-incomplete-split-designs-with-output-specific-readiness.md) | Allow unfinished split designs to save and remain editable; gate only outputs requiring missing hardware. | incomplete hardware, saving and output readiness |
| [0028](0028-convert-reversibility-explicitly-without-merging-designs.md) | Convert reversibility explicitly: require prior half deletion before sharing a design; create an unrouted mirrored design when separating it. | reversibility controls, design conversion and routing preservation |
| [0030](0030-export-firmware-as-an-editable-repository-template.md) | Export an editable firmware repository template; disclose unfinished optional peripherals without blocking an otherwise valid handoff. | firmware package contents, build ownership and export expectations |
| [0031](0031-preserve-pcb-handoff-protection-across-undo.md) | Preserve established PCB handoff pin-assignment protection across Undo/Redo; require explicit reviewed remapping. | PCB handoff protection, pin remapping and edit history |
| [0032](0032-recreated-inputs-start-unassigned.md) | Recreated inputs do not inherit removed inputs' bindings, even when coordinates or IDs are reused. | key deletion/recreation, matrix shrink/regrow and binding cleanup |
| [0033](0033-include-license-information-in-exported-packages.md) | Include `license.md` in exported packages so known licence and attribution information travels with their contents. | package export/import, attribution and source notices |
| [0034](0034-adopt-rust-ui-components-with-two-themes.md) | Take workbench control styling from copied rust-ui source with Original and shadcn Themes, keep `dioxus-primitives` for behaviour, and drop the `Board*` wrappers. | shared controls, theming, frontend migration |
| [0035](0035-rebuild-the-workbench-shell-on-rust-ui-patterns.md) | Rebuild the header, docks, menus and narrow-screen behaviour on rust-ui patterns; drop dock auto-hide. | workbench shell, docks, header, command palette |
| [0036](0036-matrices-follow-ergogen-point-layout.md) | Matrices follow ergogen's point-layout model with deliberate exceptions; saved projects are not migrated. | matrix layout parameters, ergogen parity, format version |
| [0040](0040-part-anchoring-column-vocabulary.md) | Independent parts anchor to a key of their own layout with Follow plus carried Spread/Stagger/Splay and local Offset/Rotation; mirrors share values through a mapped target. | part anchor, anchored part, counterpart key, carried values |
| [0041](0041-auto-buildable-case-and-process-dfm.md) | Synthesize Case inputs for incomplete boards and verify exports against process and mesh requirements. | Case lifecycle, fallback outlines, DFM and STL export |
| [0042](0042-extensible-enclosure-ir-and-format-v9.md) | Adopt typed enclosure/body/feature IR and format v9; retire legacy `OuterGasket` and manual `case_bodies`. | Mechanical IR, Case bodies, DFM semantics, format version |
| [0043](0043-enclosure-architecture-only-and-format-v10.md) | Make `EnclosureArchitecture` the only construction authority, type closure mounts, drop legacy pair ownership, and bump to format v10. | Mechanical configuration, split-pair construction, closure mounts, format version |
| [0044](0044-single-bodyop-case-ir.md) | Make the `BodyOp` IR the only case representation: single-`Extrude` ops sources move into `cad/core`, authored `pcb_source` stays exact, and legacy region writers move to `BodyOp`. | Case IR, body ops, CAD build routing, PCB source exactness |
| [0045](0045-canonical-mirrored-pairs-and-part-overrides.md) | Consolidate same-board Layout mirroring on canonical `MirroredPair` (`mirrored_pairs`), retire omitted-matrix handling, and preserve Local matrix poses across Unlink/Undo/Redo via `LAYOUT_OVERRIDE`. | mirrored pairs, layout mirror rejection, matrix unlink, part overrides |
| [0046](0046-pre-release-compatibility.md) | Support only the current BoardStudio schema before first release. | document versions, internal protocols, compatibility paths |

## Superseded and deprecated records

| ADR | Disposition | Read when you change |
|---|---|---|
| [0004](0004-document-format-version-and-id-rename.md) | Superseded by [ADR-0036](0036-matrices-follow-ergogen-point-layout.md); format v7 refuses older documents without migration. | historical format v1–v6 notes |
| [0011](0011-part-offset-is-its-own-constraint-kind.md) | Superseded by [ADR-0036](0036-matrices-follow-ergogen-point-layout.md) and [ADR-0040](0040-part-anchoring-column-vocabulary.md). | legacy constraint format compatibility |
| [0012](0012-bounded-outline-validation.md) | Retired; the 0.001 mm grid and 1024-point path budget live in code and tests. | outline validation constants |
| [0029](0029-constrain-geometry-scripts-and-apply-results-atomically.md) | Deprecated; user-authored `rhai` geometry scripting is out of product scope and has been removed from the workspace. | saved-script deserialization compatibility |
| [0037](0037-split-half-frame-and-stored-gap.md) | Superseded by [ADR-0045](0045-canonical-mirrored-pairs-and-part-overrides.md); persisted `layout.mirror_link` is rejected. | legacy split-gap notes |
| [0038](0038-adaptive-split-spacing-on-commit.md) | Superseded by [ADR-0045](0045-canonical-mirrored-pairs-and-part-overrides.md); persisted `LayoutMirrorLink` spacing is retired. | legacy spacing notes |
| [0039](0039-half-frame-parts-mirrored-controller.md) | Superseded by [ADR-0040](0040-part-anchoring-column-vocabulary.md) and derived bilateral symmetry work. | legacy substitute-pin controller mirroring |

## Notes

- Number 0003 was used twice. The first ADR 0003, "Rust application ownership and browser trial
  boundaries" (accepted 2026-10-01), was removed with the migration machinery in `3cdeb2ac2`
  and the number was reassigned on 2026-10-05. Read the original with
  `git show 3cdeb2ac2^:docs/adr/0003-rust-application-ownership.md`. Numbers are not reused.

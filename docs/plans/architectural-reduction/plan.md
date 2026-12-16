# Architectural reduction

Start on local dev at `11eae8aed`, including the methodology change. The [audit](../../investigations/2026-12-15-architectural-reduction.md) supplies candidates and counterexamples. Its gross estimates and the former two batches are not implementation targets.

## Sequence and stop conditions

1. Trace Layout and PCB Apply through the shared position inspector. Protect transaction identity, membership, delta and no-op handling there. Prove a wrong ID fails, restore and rerun before removing the unused optional-axis resolver. Keep typed-axis and nudge controls in Layout.
2. Share the linked, local and omitted pair construction inside the two Case peer tests. Keep poses, clearance inputs, mounted state and outcome assertions in the callers.
3. Compare closure adoption with replacement through real edits. Check wrong kinds, rails, absent and explicit empty collections, pins and rejection atomicity. Separate characterization from any acceptance change. Keep append and live versus saved magnet recovery independent.
4. Trace one Core draft comparison through materialization, partner effects, edit generation and preview. Share only equivalent decisions on the current base. Preserve asymmetric peers, removals, pins, exact spans, unrelated edits and Undo. Reassess before widening to battery inputs.

Hold the rail, mirror exceptions, pair review and firmware surfaces pending product evidence. Cache eviction, asynchronous settlement and renderer or CAD work need separate lifecycle and performance evidence.

## Verification

Use the shared lock, compare matching nextest discovery, run affected tests and inspect mutation failures and byte restoration. Review each bounded diff and run integration gates against the combined changes. Count production, tests including helpers, and scripts from the baseline, reporting correctness separately. Stop a refactor if controls weaken, ownership becomes unclear or total code grows. Retain logs under `.evidence/reduction-11eae8aed/`.

## Results on dev

- **Layout** (`7e6faa0a2`). Layout and PCB Apply and Enter call the shared `move_parts_resolver`. The scoped commit reaches Runtime and Session, which preserves a nonempty transaction ID. All three old resolver calls were in two mixed tests. Before deletion the shared delta test passed, failed on `wrong-tx` versus `tx` under `mutation-check.py`, restored byte for byte and passed again. The shared path checks matrix retirement, board membership, locks, no-op and exact multi-part movement. Typed X/Y and nudge checks stay in Layout.
- **Case peers** (`9c42c28bc`). Only the linked, local and omitted mount pair construction moved. Both named tests retain their own poses, battery and clearance inputs, controller setup and distinct immediate and deferred outcomes.
- **Closure correctness** (`b76b2d405`). Direct Core edits demonstrated that adoption accepted a rigid screw under gasket screws and magnetic rails, pruning a pin where replacement rejected the edit. Adoption keeps its gasket guard and now uses replacement validation before writing. Both commands preserve the document, pins and revision on rejection. An absent collection becomes explicitly empty on clear, and a repeated clear is unchanged. Append is independent. The regression failed on adoption before the fix. No malformed UI suggestion was needed to reproduce the writer defect.
- **Core draft** (`b5bae0283`). Materialization, partner checks and edits borrow committed mounts for each comparison. Preview shares the unordered comparison with its own snapshot and pending item. Pin filtering, removal by ID, reverse membership during lowering and floor-dependent spans remain distinct. Ignoring the last removal failed the partner assertion. The restored test passed.
- **Unused paths** (`84ab1184e`, `1f76e368a`, `38b8816ea`, `606ccadfc`). Retained mode-aware spans, accepted snapshot resolution, cached inputs and cached export readiness. Ignoring document identity failed the transferred stale-scope assertion and the restored test passed. History (`08195ada9`) and the live Parts editor confirm the Case profile callback and projections had lost their consumer. The retired profile-target assertion exited on a missing board. Manufacturing and stabilizer assertions remain.

### Discovery and size

Matching nextest lists retained 397 Layout and shared tests. The two renamed controls were `locked_driven_or_departed_parts_retire_position_nudge_and_commit_edits` → `locked_driven_or_departed_parts_retire_position_and_nudge_edits` and `nudges_and_old_inspector_commits_move_from_the_accepted_positions` → `nudges_move_from_the_accepted_positions`. Case retained 237, Case with Parts retained 285, and mechanical-base with Runtime and UI model retained 445. Core added only `closure_writers_preserve_empty_collections_and_reject_hidden_mounts` for 1,129 passing tests. The five ignored probes and benchmarks are separate. These groups overlap.

| Net code lines from `11eae8aed` | Production Rust | Tests and support | Scripts | Total |
| --- | ---: | ---: | ---: | ---: |
| Refactors | −334 | −145 | 0 | −479 |
| Closure correctness | −1 | +51 | 0 | +50 |
| Review coverage | 0 | +6 | 0 | +6 |
| Delivered | −335 | −88 | 0 | −423 |

The reduction checker excludes blank lines, comments and documentation from these code totals. All 13 checked obsolete Rust symbols were absent. Formatting, repository tooling, focused native and WASM checks and `quick --base 11eae8aed` passed (3,329 native passes, 11 skipped).

### Independent review and holds

Read-only review of `11eae8aed..606ccadfc` found no introduced regression. The full gate including Case live and placement passed. Review identified a missing control in the migrated test. In `c47bda8e5` the same physical instance succeeds for its own board and returns `Stale` for another existing board. Disabling that guard failed the new assertion. Exact restoration, the focused rerun and all 445 tests passed with unchanged discovery.

The post-review `python3 scripts/check.py --with-case-live` passed with 3,329 native passes and 11 skips, including successful browser runs for Case live and placement. See `review-full.log` and `board-mutation/` in the evidence directory.

Profile-related diagnostics still request a Case focus target that was absent before this campaign. Decide how those findings should open the Parts editor before changing navigation. The battery sampling hold required independent proof of temporary geometry, obstacle inputs and allocation costs. See B2 below. Live magnet admission and saved recovery still need a product decision on tolerance. The Layout rail remains untouched.

## Case settings regression checks from `915746b54`

- `6231366e6` folded `construction_changes_move_the_draft_fingerprint` into `construction_fingerprint_detects_magnetic_closure_and_rail_pin_changes`. The production fingerprint stays equal on unchanged inputs and changes from tray to gasket. Ignoring architecture failed that assertion. Stale Apply after Undo and regeneration remain separate.
- `150cceeaf` moved `disc_array_rail_slide_keeps_disc_pitch` from settings to `case_gesture_math::tests`. A real slide moves the middle of three discs from x = 60 to 58 mm. Recomputing at 7 mm failed the exact 8 mm spacing check. The 6 mm move and resize scenario and Core seat and BOM test remain independent.
- `c196c34a6` shared the two settings fixtures' board setup, target and evaluator. Hardware inputs and controller lifetimes stay local. The reduction gate measured −75 test and support lines including helpers, 0 production, 0 scripts, −75 total.

Matching Case nextest discovery went from 237 to 236 with only the two transfers above. All 236 passed, as did the focused Core disc test and `check.py quick --files` for the three Rust files. Both mutations passed baseline, failed at the intended assertion, restored byte for byte and passed again before deletion. Logs are in `.evidence/reduction-11eae8aed/case-settings-915746b54/`, including `mount/`, `pitch/` and `after-diff.log`.

## Core placement draft fixtures from `05eeac125`

`9a8f08c41` through `0bdcca027` replaced `split_pair_doc` with the validated rigid fixture. It sets the wall before deriving pair construction. Tests share linked mounts, per-half resolution, magnetic inputs and screw setup. Local IDs, asymmetric cells, opposite-half mapping, compiled spans and edit histories stay in their scenarios. The reduction gate measured −456 test and support lines, 0 production, 0 scripts, −456 total.

All 418 mechanical test IDs and 570 assertion expressions with their enclosing functions matched. All 418 tests and seven engine integration checks passed. Before and after consolidation, forcing a 2 mm wall failed equal-floor clearance and using the left snapshot for the right failed the floor comparison. Both mutations restored exactly and the reruns passed. Scoped quick passed with 2,274 native passes, seven skips and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/core-draft-05eeac125/`.

## Gasket fixtures from `508aec498`

`f3c4c69be` shared switch rows, split contours, gasket inputs, pinned supports, rail pairs, openings and seam setup. Plateless O-ring cases still replace the entire mechanical configuration. Overlap cases retain the rectangle stack and change only its architecture before scenario-specific edits. The reduction gate measured −315 test and support lines including helpers, 0 production, 0 scripts, −315 total.

All 418 selected mechanical tests passed before and after with identical IDs, including 46 gasket tests. All 374 gasket assertions stayed in their original functions. Input traces matched byte for byte across 99 resolutions and two instance projections. Independent geometry review found no issues. Scoped quick passed with 2,274 native passes, seven skips and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/gasket-508aec498/`.

## Port geometry from `9f6587aa4`

`9683fb924` through `689ce7689` shared housings, automatic cuts and board opening fixtures. Each row in `apply_ports_snaps_only_thin_films_on_single_body_ports` requires one upper cut, no findings and an unchanged lower shell. The two-port and attachment cases remain separate.

| Retired test | Row | Expected Z and height (mm) |
| --- | --- | --- |
| `apply_ports_merges_a_single_body_port_a_film_above_the_seam_into_the_seam` | Near seam | 3.5, 4.1 |
| `apply_ports_merges_a_single_body_port_a_film_below_the_top_face_into_it` | Near roof | 6.9, 4.1 |
| `apply_ports_keeps_a_single_body_port_with_a_printable_floor` | Printable floor | 4.5, 4.0 |

Before retirement the table caught missed snaps at each face, over-snapping, a lower cut, a second upper cut and a spurious finding. Restoration was byte-exact and the rerun passed. All 212 mechanical-base tests passed before and 210 after (45 to 43 port IDs). Fixture traces matched across 36 calls to `apply_ports` and 29 to `openings`. Scoped quick passed with 2,729 native passes, eight skips and 51 browser tests observed. The gate measured −430 test and support lines, 0 production, 0 scripts, −430 total. Logs are in `.evidence/reduction-11eae8aed/ports-9f6587aa4/`.

## Case viewport fixtures from `e502b0312`

`6a6ed356d` and `53aa06166` shared board setup, exact scenes and viewer identity across five gestures. Four placement tests reuse mounted entry and dispatch. Each keeps its own DOM, bridge registration and signals. Immediate drag retains its settings host and single-revision commit. The gate measured −344 test and support lines, 0 production, 0 scripts, −344 total.

All 236 Case IDs and 89 viewport assertions matched with their original owners. All 236 passed before and after, and scoped quick passed. A wrong prepared revision, releasing instead of cancelling and dropping the instant commit each failed the intended checks. All three mutations restored byte for byte and the 11 viewport tests passed again. Logs are in `.evidence/reduction-11eae8aed/case-viewport-e502b0312/`.

## Runtime export lifecycle from `a092ac959`

`4a634fb53` shared recording worker installation and seven scheduled exports. Cancelling 201 evicts the worker, fails 201 and 202 retryably and allows 203 on a fresh worker. Cancelling 302 leaves 301 pending until release on the same worker. Serialization events, epoch and close checks, and the two distinct waiter drops stay local. The gate measured −65 test and support lines including helpers, 0 production, 0 scripts, −65 total.

All 173 Runtime IDs and 138 assertion expressions matched. All 173 passed before and after. Both versions caught ignored active cancellation, eviction on waiter cancellation, missing retry errors for each role and a stalled queue after dropping a granted waiter. Each mutation restored byte for byte and all 15 reliability tests passed again. Scoped quick passed with 1,006 native passes, one skip and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/runtime-export-a092ac959/`.

## Split 42 battery presets from `98a9edd7d`

`bf3f2cdff` reused `build_demo` and removed the filter wrapper and duplicate selection logic (−14 test lines). `f380b74c8` bound the three independently runnable tests and the visit counts to the same selections (+3 correctness lines). Net including helpers was −11 tests and support, 0 production, 0 scripts, −11 total.

Registering part2 again for part3 passed the old check and failed the new one with counts repeating 1, 2, 0. Restoration was byte-exact and the reruns passed. All 64 Workspaces IDs and 36 ordered preset outcomes matched. Workspaces before and after and scoped quick each passed 63 with one ignored benchmark export. Logs are in `.evidence/reduction-11eae8aed/split42-98a9edd7d/`.

## Magnetic browser tour from `5c3e2d7fe`

`6bd8a0914` shared rail selection, resizing and length reads (−27 script lines). `06945a380` replaced both Python source lookups with tour failures for a stationary camera before Escape and leaked or unavailable idle picks (+6 including setup). The dispatched prefix and exact-ID lists cover the former constant checks. The gate measured 0 production, 0 Rust test/support, −21 scripts and −21 total. No product change.

All 34 Python IDs passed before and after. Commenting out either guard survived the old tests and failed the replacements before and after cutover. Both restored byte for byte and reruns passed. Repo/tooling and scoped quick passed. On rebuilt fast assets, mounted `case-placement` passed all 39 checkpoints including rail Fill, Apply, Undo and Escape restoration. Logs are in `.evidence/reduction-11eae8aed/tour-5c3e2d7fe/`.

## Workspace benchmark observer from `ca31fd5d1`

Boot and action setup share one buffered observer installer. Boot retains entries and timing data. Action setup clears marks, measures and existing entries in place. Generated executable JavaScript matched, and all 10 Python IDs passed before and after. The gate measured 0 production, 0 tests and support, −39 scripts and −39 total.

On the rebuilt release site, both revisions passed fresh and reused observer checks and produced 14 Split 42 rows through the warm tabs with 100 ms settles. Both full `all` runs then failed to locate `[title="3D view"]` in Layout. Logs are in `.evidence/reduction-11eae8aed/observer-ca31fd5d1/`.

## B2 live battery fit from `eb237dbfe`

`439025c89` shared borrowed fit inputs and mount splitting. Drag keeps controller dispatch. Search and sampling keep retired-hardware filtering. `3d37f3339` shared reversible floor, stack, shell and tower changes. Drag alone swaps the cell and keepout. Sampling saves datums once per batch and restores them and the mounts after each sample. Net code was −101 production, 0 tests and support, 0 scripts, −101 total.

Baseline and both changes matched across six search rounds and 1,202 samples in 94 batches, including 71 tower moves. Each sample retained two solves and identical allocation counts and bytes. The 37° compiler comparison, move back, sloped collision, exact map and blocked finalist checks passed. All 804 selected IDs passed before and after with two manual benchmarks skipped. WASM and scoped quick passed with 2,274 native passes, seven skips and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/b2-eb237dbfe/`.

## B3 flat-floor battery pockets from `5354113bd`

`d149c6404` shared solver cells, CNC setup and attachment fixtures. `24fad2602` reused compiler trays, gasket positions and the clean CNC document. Solver stock and gain remain independent of emitted cuts, shell heights and DFM. Four duplicate generation checks now use `assert_prepares` on the same gasket, wide weight, badge and DFM-clear assemblies. The gate measured −196 test and support lines, 0 production, 0 scripts, −196 total.

All 386 IDs passed before and after. Inputs and results matched byte for byte across 23 solves and 26 resolutions. Moving the fasteners out of the pocket and the badge outside the arc tripped the solver checks. All four forced blocks and the misplaced badge failed at the intended compiler checks before and after retirement. Each mutation restored exactly and reruns passed. Direct geometry review found no issues. Scoped quick passed with 2,729 native passes, eight skips and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/b3-5354113bd/`.

## Battery fit compiler parity from `a029e8420`

`9a69b50e0` removed the discarded configuration-only solve. `7e08b6c5d` shared live fit inputs at nine call sites. Obstacle maps, gasket mode, mount and contour overrides and independent compiled geometry checks stay local. Net code was −165 tests and support including the helper, 0 production, 0 scripts, −165 total.

All 176 compiler IDs passed before and after. All 110 assertions kept their owners. Traces matched byte for byte for 34 surviving solves and 76 direct resolutions. Omitting only the corridor at cable exit (68, 35) failed the exact `ObstacleIntersection` check for `PortAccessCorridor` before removal and after each change. Each mutation restored exactly and reruns passed. Direct geometry review found no issues. Scoped quick passed with 2,519 native passes, eight skips and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/fit-a029e8420/`.

## B3 Core battery edits from `a37521c38`

`5c5b35e96`, `edf49bb30` and `a59b97818` shared flat-floor refits, cap edits, split and controller fixtures, and placement setup. The 1.8 mm gain, full and partial repairs, rejection, tolerance and reopen checks remain in Core. The gate measured −594 test and support lines including helpers, 0 production, 0 scripts, −594 total.

All 418 selected IDs passed before and after with two manual benchmarks skipped. All 137 assertions kept their owners. Traces matched across 103 accepted edits, 33 atomic rejections and 39 resolutions. A thinner slab, lost recess choice, two local halves and a legacy socket failed the intended checks. Changing only Right to local survived both versions, so mixed ownership remains unproven. All mutations restored exactly and reruns passed. Direct geometry review found no issues. Scoped quick passed with 2,274 native passes, seven skips and 51 browser tests observed. Logs are in `.evidence/reduction-11eae8aed/edit-a37521c38/`.

## B3 Case battery proposals and previews from `2dac0096a`

`20248a14d` through `8809911cc` shared project entry, SW9 fixtures, compiler probes and live frames (−255 test and support lines). The compiler keeps its original cable exit Y. Each mounted scenario owns its DOM, signals and cache. Resetting the peer before Apply survived the original test. `cc9caad73` checks pins and the peer through Apply and Undo, panel and ghost dismissal via the controller, and stale search cleanup (+35 coverage lines). Net was −220 tests and support, 0 production, 0 scripts, −220 total.

All 236 Case IDs passed before and after. All 114 original assertions retained their owners and 25 trace records matched byte for byte. Seven mutations failed at the intended checks with exact restoration and passing reruns. Direct geometry review and scoped quick passed. Logs are in `.evidence/reduction-11eae8aed/case-battery-2dac0096a/`.

## Workspace benchmark navigation from `5a674c2cb`

The baseline failed on the missing Layout title after warm tabs. `62a837d08` uses each workspace’s View menu, PCB Nets and the selected Board key. Page timing starts at the mode item for standalone changes and at the tab for combined switches. Boot buffering, resets, paint, post-paint and settle windows remain intact. This correctness fix adds 31 script lines, 0 production and 0 test or support lines, +31 total with no refactor savings.

Release `all` with open and 100 ms settles passed all 24 Split 42 rows and 22 Studio 60 rows. Studio had zero nets and no gasket editor. All 10 Python IDs passed before and after. Both missing View and canvas nudge mutations failed as intended, restored exactly and passed on rerun. Repo, tooling and scoped quick passed. This clears the observer navigation hold without a performance claim.

Pointer clicks on Split 42 exposed a separate product issue. Keycaps 3D → PCB 3D → View → 2D trapped in WASM with `unreachable` and no 2D stage appeared. The standard run enters PCB in 2D. Logs are in `.evidence/reduction-11eae8aed/navigation-5a674c2cb/`, including `pcb-real-pointer.log`.

## Workspace renders from `ba27c1962`

`aa6f7a7e5` and `653567707` removed the frame, second owner lookup, reveal flag and duplicate PCB source. Owner identity uses the supplied scope and snapshot. Canvas reads preview and selection directly and peeks camera. The four frame callers went from two full clones each to one in Layout and zero in PCB and both key stages. Layout shares its model across selection, inspectors, delete and overlays. Live callback guards remain. The diff removes 17 production model clone sites net. The refactor measured −140 production, +14 tests and support, 0 scripts, −126 total.

Fresh Split 42 → Keycaps 3D → PCB 3D → View → 2D reproduced the release trap on base. Supplying layers skipped a context hook in WorkspaceChrome. `20a753a61` uses a hook-free lookup while still observing presence. The mount regression failed before and passed after. This repair added 32 test lines, 0 production and 0 scripts, giving −94 combined.

Discovery retained 611 passing IDs and added the PCB regression, with one benchmark ignored. All three mutations failed as intended, restored exactly and passed on rerun. Scoped quick passed 851 native tests and 51 browser tests. Page WASM passed. Trusted clicks reached active PCB 2D and expanded PCB layers without page errors. Three fresh release runs per demo matched all 24 Split 42 and 22 Studio 60 rows with open and 100 ms settles. No speed claim. Logs are in `.evidence/reduction-11eae8aed/workspace-ba27c1962/`.

## Layout preview delivery from `1b7dff177`

`c3ede99dc` extended the handoff test. `22b8d5c1e` put delivery under the published Layout lease, removing the sibling owner tag, three paired clears and a capture clone. One extra `Rc` per publication lets retained geometry outlive Runtime’s rows. Geometry still publishes first. Module-only delivery waits, cancellation stays pending and a current batch failure reports its cause and settles empty. The gate measured −14 production, +9 tests and support, 0 scripts, −5 total.

All 345 IDs passed before and after. Five mutations before and six after failed at the intended assertions with exact restoration and passing reruns. Temporary probes checked notifications, retirement, scope change, close and warm adoption after a live drag. Scoped quick passed 1,007 native tests with one ignored benchmark and 51 browser tests. Page WASM and mounted drag and 3D handoff passed. Three release runs per board matched all 24 Split 42 and 22 Studio 60 actions with open and 100 ms settles. Warm returns and pans submitted no scenes. No speed claim. Logs are in `.evidence/reduction-11eae8aed/layout-preview-1b7dff177/`.

## Project open completion from `56b3f1a7a`

`75716cf1f` replaced both polling loops and the UI settlement classifier with one awaitable Session outcome per operation. The shell owns New through menu dismissal. Replacement keeps a 30-second deadline. The change measured −128 production and +69 tests and support. `e2d90cd67` prevented recovery over a newer project and `713301a68` kept the selected preset through inspector dismissal. Including both repairs, the gate measured −122 production, +107 tests and support, 0 scripts, −15 total.

Affected passes went from 660 to 662 with one manual export skipped. Runtime now checks the retired guide test’s absent, wrong, pending and saved cases. Four base and ten replacement mutations failed as intended, restored exactly and passed on rerun. Isolated IndexedDB probes confirmed abort and retry, supersession, one reveal per saved keyboard, replacement commit before delete, no delete after timeout or late completion, and north-facing cells only on the variant.

The shell paths selected no WASM tests directly. Scoped quick through the page entry point passed 1,009 native and 51 browser tests. Page WASM, repo, tooling and release passed. Three runs per demo covered all 24 Split 42 and 22 Studio 60 actions. No speed claim. Logs are in `.evidence/reduction-11eae8aed/open-56b3f1a7a/`.

## Layout snapping from `19fa235e1`

`abcd3e1d2` moved port and gap priority to `SnapPlan`. An angled port must beat the nearest axis port strictly. Placement and drag retain separate non-port edge rules. Drag owns sliding and latch release. The gate measured −26 production, 0 tests and support, 0 scripts, −26 total.

All 129 application and Layout IDs passed before and after. Temporary probes matched 3,063 traces byte for byte, including the 1.875 mm tie, competing gaps, guide order and latch state. Four base and five replacement mutations failed as intended, restored exactly and passed on rerun. WASM and scoped quick passed with 1,040 native passes, one ignored export and 51 browser passes. On rebuilt fast assets, controller placement and drag each undid to the prior saved document. Logs are in `.evidence/reduction-11eae8aed/snap-19fa235e1/`.

## Case selection and navigation from `efd8123a2`

`176228ced` fixed the assembly tree clearing Right’s selected layer when picking Left. The regression failed before the scoped clear and passed after (+41 test lines). `b0a55bd85` removed the four duplicate layer operations and the conversion back to `CaseTargetSelection`. Case keeps display storage and mechanical target resolution. The refactor measured −39 production, −11 tests and support, 0 scripts, −50 total. Including the repair gives −9 total.

All 530 active IDs passed before and after, plus the tree regression after, with one manual export skipped. Mounted probes covered supplied and fallback signals, stack and gasket focus, ordinary picks, stale jumps and the live navigator. Four mutations on each implementation failed as intended, restored exactly and passed on rerun. The router had no listed WASM tests. Scoped quick through the page entry point passed 237 native and 51 browser tests. Page WASM passed. On rebuilt fast assets, Keycaps opened Plate in Case, an untargeted warning kept it selected, and tree picks, assembly clear and the gasket lifecycle passed. Logs are in `.evidence/reduction-11eae8aed/selection-efd8123a2/`.

## Case input cache from `faadc8b15` — held

Publish Left for three live pairs and revisit the first pair. Both halves still hit. Inserting the same six inputs in pair order into the direct FIFO loses both. Four paired assemblies and four other direct reads kept 12 locations warm. In a separate run across five live snapshots, the fifth assembly evicted the oldest Right while a separately computed Left survived. Evicting a direct input can also reveal an equal worker value with a different `Rc`.

Removing the assembly scan would require tracking independent eviction and publication order to preserve these hits and identities. No simpler owner met the reduction gate. All 441 selected native IDs passed before and after the temporary probe was removed. See `controls.log` and `retention-final.log` in `.evidence/reduction-11eae8aed/case-input-faadc8b15/`.

## D1 CAD exact-model cache from `a115b6abe`

`16c6249fb` covered cold analysis followed by preview in the empty scope. Only tessellation runs, the same model survives and the warm hit shares the mesh. `eaf73a69d` made `Rc<ExactModel>` mandatory, replacing model-presence checks and mesh-only promotion. Real WASM checks the cold and warm `exact` flags. Manufacturing prefers shared models and keeps cold exports in its own cache. Net code was −106 production, 0 Rust tests and support, +4 browser script lines, −102 total.

All 125 active provider IDs remained and the new one passed. Four mutations before and six after failed as intended, restored byte for byte and passed on rerun. Scoped quick passed 439 CAD tests with three skips. The 39 focused export tests, 365 binding checks, packaged provider suites, 24 native and 16 browser worker tests and CAD worker WASM check passed. Logs are in `.evidence/reduction-11eae8aed/d1-a115b6abe/`.

## D2 binary preview reader from `1d5b42f68`

`f26054441` removed the parametric decoder and repeated mixed-body fixture. Both worker tests use the page reader. The accepted frame rejects a bad last body after a good one. The parametric frame still withholds delivery on a real mesh failure. CAD keeps its mesh import and shared buffers. Net code was −3 production, −12 tests and support, 0 scripts, −15 total.

No IDs retired. The literal BSPV check took combined from 33 to 34. It and the existing packet and accepted-frame checks took mechanical from 9 to 12. CAD stayed at 24, featureless at 2 and Runtime at 175. All passed. The partial-scene mutation failed both checks before consolidation and the survivor afterward. All 17 final mutations failed as intended, restored exactly and passed on rerun.

Worker and page WASM, scoped quick (1,098 native passes, one skip and 51 browser passes) and 49 Case checkpoints passed. On both base and D2, Skirt drop 4 → 4.5 mm delivered BSPV before JSON and reached page decode without a commit. The unblocked preview produced no observed renderer submission in 12 seconds. Logs are in `.evidence/reduction-11eae8aed/d2-1d5b42f68/`.

### Mounted preview correctness from `8001f1279`

The slider and stage shared the workspace controller. The viewport rejected the overlay as a loading draft because exact CAD had the same token. Case now identifies the overlay and the viewport checks that its exact base is still retained. The extended draft test failed before the fix. All 409 Case and shared UI tests passed with unchanged discovery.

Mounted `patchBodies` accepted every position float from the changed Skirt drop and Sandwich top height meshes before commit. Escape restored the original scene, Enter saved one revision, exact CAD took over and one Undo restored each fixture. This fix adds 8 production lines, 15 tests and support, 0 scripts, 23 total, separate from D2 savings. See `.evidence/reduction-11eae8aed/d2-preview-8001f1279/`.

## D3 renderer edge reuse from `a6078b930`

`6302e6efa` shared the unbatched upload check and transfer of compatible feature edges. Full scenes consume the last matching candidate once. Patches keep slot order. Across 16 submissions per path, edge endpoints and GPU reuse matched the base with 11 mesh and 9 edge uploads per test body. Net code was −12 production, 0 tests and support, 0 scripts, −12 total.

All 492 native and 39 renderer Chrome IDs matched and passed. Three mutations before and nine after failed as intended, restored exactly and passed on rerun. Scoped quick and 49 mounted Case checkpoints passed. Both sliders delivered changed worker positions through `patchBodies` before commit and preserved Escape, single-revision Enter, exact takeover and Undo. Logs are in `.evidence/reduction-11eae8aed/d3-a6078b930/`.

## D4 contact shadows from `61d94ead6`

`4e505d8a3` shared cap validation, range checks, face ordering, weights and triangle reads. Typed and raw entry points keep their own full-mesh fallback. Net code was −147 production, 0 tests and support, 0 scripts, −147 total.

All 409 grids and finished textures matched the base bit for bit, including 273 full-raster comparisons. The optimized package fell from 1,086,524 to 1,086,203 bytes. Across eight Chrome sessions, starting with the 400-hole raw board cost 2.1% more and starting with a small raw board put the same dense case 2.4% below baseline. The largest increase was 23 µs on a small U8 fixture after warming another source. These timings isolate cap accumulation and grid reset.

All 492 native and 39 renderer Chrome IDs matched and passed. Three mutations before and six after failed as intended, restored exactly and passed on rerun. Scoped quick, 51 page tests and 49 mounted Case checkpoints passed. See `.evidence/reduction-11eae8aed/d4-61d94ead6/`.

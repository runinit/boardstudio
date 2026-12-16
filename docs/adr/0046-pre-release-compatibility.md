---
status: accepted
touches:
  - core/crates/model/src/document_format.rs
  - core/crates/model/src/model/
  - core/crates/engine/src/archive.rs
  - core/crates/engine/src/dispatch.rs
  - web/crates/host/src/host/storage.rs
  - web/crates/worker-host/src/
---

# Pre-release compatibility policy

## Context

BoardStudio has not shipped publicly. Maintaining old internal representations adds
parallel decisions to editing, storage and testing even when admission already rejects
earlier document versions.

## Decision

BoardStudio supports only the current canonical application schema. Breaking internal
document and protocol changes are permitted during pre-release development.

When replacing a representation, update all producers, consumers, bundled examples,
fixtures and tests in the same change. Remove superseded representations, adapters,
migration paths and compatibility-specific tests.

Reject unsupported document versions explicitly. Do not introduce migration code,
compatibility aliases, fallback readers, dual writers or historical defaulting solely
to preserve previously generated BoardStudio data.

Preserve supported external interoperability, current functionality, data-integrity
checks and safe failure behavior.

## Consequences

Earlier development builds may produce projects that newer builds refuse to open.
Keep rejection checks and leave unsupported stored data intact. A field that current
writers legitimately omit still needs defined behavior.

Revisit this policy before the first public release.

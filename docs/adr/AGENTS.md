# Architecture Decision Records

Every architecture decision record lives in this directory and is indexed in
[README.md](README.md) (verified by `scripts/check-adr-index.py` in `python3 scripts/check.py repo`).

## Conventions

- **Index entry required:** Add a row to [README.md](README.md) whenever adding or renaming an ADR (`NNNN-slug.md`).
- **Valid `touches:` anchors:** When an accepted ADR declares `touches:` paths in YAML frontmatter, every listed path must exist in the repository; update moved anchors or mark superseded ADRs `status: superseded` rather than mutating accepted decisions.
- **Supersede, never rewrite:** Write a new ADR to supersede an accepted decision whose architecture changed.

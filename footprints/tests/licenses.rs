//! Every ported generator keeps the licence and attribution of its source.
use std::fs;
use std::path::Path;

use boardstudio_footprints::bundled;

const ALLOWED: [&str; 2] = ["MIT", "CC-BY-NC-SA-4.0"];

#[test]
fn declared_licences_match_the_file_headers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generators");
    let notice =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("NOTICE.md")).unwrap();
    for spec in bundled().specs() {
        let module = spec.source.replace('-', "_");
        let text = fs::read_to_string(root.join(format!("{module}.rs")))
            .unwrap_or_else(|error| panic!("{}: {error}", spec.source));
        assert!(text.starts_with(&format!("//! `{}`", spec.source)));
        let declaration = text.split_once("GeneratorSpec::bundled(").unwrap().1;
        assert!(
            declaration
                .trim_start()
                .starts_with(&format!("\"{}\",", spec.source))
        );
        assert!(
            text.lines().any(|line| {
                line.strip_prefix("//! Author: ")
                    .or_else(|| line.strip_prefix("//! Authors: "))
                    == Some(spec.license.author)
            }),
            "{}: author mismatch",
            spec.source
        );
        if spec.source.starts_with("boardstudio/") {
            assert_eq!(
                spec.license.spdx, "MIT OR Apache-2.0",
                "{}: {}",
                spec.source, spec.license.spdx
            );
        } else {
            assert!(
                ALLOWED.contains(&spec.license.spdx),
                "{}: {}",
                spec.source,
                spec.license.spdx
            );
        }
        assert!(
            !spec.license.author.is_empty(),
            "{} has no author",
            spec.source
        );
        assert!(
            text.contains(&format!("SPDX-License-Identifier: {}", spec.license.spdx)),
            "{}: header does not state {}",
            spec.source,
            spec.license.spdx
        );
        assert!(
            notice.contains(&format!("| `{}` | {} |", spec.source, spec.license.spdx)),
            "{} missing from NOTICE.md",
            spec.source
        );
        // Everything under the infused-kim library is NonCommercial.
        if spec.source.starts_with("infused-kim/") {
            assert_eq!(spec.license.spdx, "CC-BY-NC-SA-4.0", "{}", spec.source);
        }
    }
    assert_eq!(bundled().specs().len(), 37);
}

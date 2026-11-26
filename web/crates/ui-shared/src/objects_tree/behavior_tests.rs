use super::*;

fn scope(board: &str) -> DisclosureScope {
    (SessionEpoch(1), "doc".into(), board.into())
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn disclosure_keeps_stored_expansion_only_for_the_scope_it_was_stored_in() {
    let disclosure = TreeDisclosure {
        scope: scope("a"),
        defaults: set(&["root"]),
        extra: Some(set(&["forced"])),
    };
    let same_scope = (scope("a"), set(&["stored"]));
    assert_eq!(
        expanded_for_render(&same_scope, &disclosure),
        set(&["root", "stored", "forced"])
    );
    let other_scope = (scope("b"), set(&["stored"]));
    assert_eq!(
        expanded_for_render(&other_scope, &disclosure),
        set(&["root", "forced"]),
        "an expansion from another board does not leak in"
    );
    let plain = TreeDisclosure {
        extra: None,
        ..disclosure
    };
    assert_eq!(expanded_for_render(&other_scope, &plain), set(&["root"]));
}

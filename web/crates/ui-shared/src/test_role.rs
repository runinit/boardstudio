//! Finds controls by accessible role and name, so browser tests do not depend on `.m1-*` or
//! `.board-*` classes or on tag names. Test-support only, like [`crate::test_wait`].
//!
//! shortcut: names cover ARIA labels, native `label[for]` and text content (no `title` or
//! `alt`), and hidden controls are not excluded from lookup; extend
//! it when a migrated test needs more.
use crate::dom::{self, ChildNode, Element};

/// CSS selector for the elements whose role is `role`: the explicit attribute, plus the native
/// elements that carry the role implicitly.
fn role_selector(role: &str) -> String {
    let implicit = match role {
        "button" => ", button, input[type=button], input[type=submit]",
        "link" => ", a[href]",
        "checkbox" => ", input[type=checkbox]",
        "textbox" => ", input:not([type]), input[type=text], textarea",
        "searchbox" => ", input[type=search]",
        "combobox" => ", select",
        "spinbutton" => ", input[type=number]",
        _ => "",
    };
    format!("[role={role}]{implicit}")
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn content_text(element: &Element) -> String {
    if dom::get_attribute(element, "aria-hidden").as_deref() == Some("true") {
        return String::new();
    }
    dom::child_nodes(element)
        .iter()
        .map(|child| match child {
            ChildNode::Text(text) => text.clone(),
            ChildNode::Element(child) => content_text(child),
        })
        .collect()
}

/// The accessible name of `element`.
pub fn accessible_name(element: &Element) -> String {
    if let Some(label) = dom::get_attribute(element, "aria-label") {
        return collapse(&label);
    }
    if let Some(ids) = dom::get_attribute(element, "aria-labelledby") {
        let names: Vec<String> = ids
            .split_whitespace()
            .filter_map(dom::get_element_by_id)
            .map(|labelling| collapse(&dom::text_content(&labelling).unwrap_or_default()))
            .collect();
        return names.join(" ");
    }
    if let Some(id) = dom::get_attribute(element, "id") {
        let names: Vec<_> = dom::query_all("label[for]")
            .iter()
            .filter(|label| dom::get_attribute(label, "for").as_ref() == Some(&id))
            .map(|label| collapse(&content_text(label)))
            .collect();
        if !names.is_empty() {
            return names.join(" ");
        }
    }
    collapse(&content_text(element))
}

/// The elements under `root` with `role` whose accessible name is exactly `name`.
pub fn all_by_role_name(root: &Element, role: &str, name: &str) -> Vec<Element> {
    dom::query_all_in(root, &role_selector(role))
        .into_iter()
        .filter(|element| accessible_name(element) == name)
        .collect()
}

/// The only element under `root` with `role` and `name`; `None` when there is none yet, so a test
/// can wait for it. Panics when the role and name are ambiguous.
pub fn by_role_name(root: &Element, role: &str, name: &str) -> Option<Element> {
    let mut found = all_by_role_name(root, role, name);
    assert!(
        found.len() <= 1,
        "{} elements have role {role:?} and name {name:?}",
        found.len()
    );
    found.pop()
}

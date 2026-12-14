use dioxus::core::{
    AttributeValue, DynamicNode, Mutation, ScopeId, TemplateAttribute, TemplateNode, VNode,
    VirtualDom,
};

pub(crate) fn component(
    dom: &VirtualDom,
    node: &VNode,
    name: &str,
) -> Option<(Option<String>, ScopeId)> {
    node.dynamic_nodes
        .iter()
        .enumerate()
        .find_map(|(index, child)| match child {
            DynamicNode::Component(child) => {
                let scope = child.mounted_scope(index, node, dom)?;
                if child.name.rsplit("::").next() == Some(name) {
                    Some((node.key.clone(), scope.id()))
                } else {
                    component(dom, scope.root_node(), name)
                }
            }
            DynamicNode::Fragment(nodes) => {
                nodes.iter().find_map(|node| component(dom, node, name))
            }
            _ => None,
        })
}

pub(crate) fn publishes_text(dom: &mut VirtualDom, expected: &str) -> bool {
    dom.render_immediate_to_vec()
        .edits
        .iter()
        .any(|change| match change {
            Mutation::CreateTextNode { value, .. } | Mutation::SetText { value, .. } => {
                value == expected
            }
            _ => false,
        })
}

pub(crate) fn attribute_values(edits: &[Mutation], name: &str) -> Vec<String> {
    edits
        .iter()
        .filter_map(|edit| match edit {
            Mutation::SetAttribute {
                name: actual,
                value: AttributeValue::Text(value),
                ..
            } if actual == &name => Some(value.clone()),
            _ => None,
        })
        .collect()
}

pub(crate) fn element_attr(
    node: &VNode,
    attrs: &[TemplateAttribute],
    name: &str,
) -> Option<String> {
    attrs.iter().find_map(|attr| match attr {
        TemplateAttribute::Static {
            name: actual,
            value,
            ..
        } if *actual == name => Some((*value).to_owned()),
        TemplateAttribute::Dynamic { id } => node.dynamic_attrs.get(*id)?.iter().find_map(|attr| {
            (attr.name == name).then(|| match &attr.value {
                AttributeValue::Text(value) => Some(value.clone()),
                _ => None,
            })?
        }),
        _ => None,
    })
}

pub(crate) fn visit_rendered_texts(
    dom: &VirtualDom,
    node: &VNode,
    roots: &[TemplateNode],
    visit: &mut impl FnMut(&str) -> bool,
) -> bool {
    for root in roots {
        match root {
            TemplateNode::Element { children, .. } => {
                if visit_rendered_texts(dom, node, children, visit) {
                    return true;
                }
            }
            TemplateNode::Text { text } => {
                if visit(text) {
                    return true;
                }
            }
            TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                DynamicNode::Text(text) => {
                    if visit(&text.value) {
                        return true;
                    }
                }
                DynamicNode::Fragment(nodes) => {
                    for child in nodes {
                        if visit_rendered_texts(dom, child, child.template.roots, visit) {
                            return true;
                        }
                    }
                }
                DynamicNode::Component(child) => {
                    if let Some(scope) = child.mounted_scope(*id, node, dom) {
                        let root = scope.root_node();
                        if visit_rendered_texts(dom, root, root.template.roots, visit) {
                            return true;
                        }
                    }
                }
                DynamicNode::Placeholder(_) => {}
            },
        }
    }
    false
}

pub(crate) fn collect_texts(
    dom: &VirtualDom,
    node: &VNode,
    roots: &[TemplateNode],
    out: &mut Vec<String>,
) {
    visit_rendered_texts(dom, node, roots, &mut |text| {
        out.push(text.to_owned());
        false
    });
}

pub(crate) fn contains_rendered_text(dom: &VirtualDom, expected: &str) -> bool {
    let root = dom.base_scope().root_node();
    visit_rendered_texts(dom, root, root.template.roots, &mut |text| text == expected)
}

pub(crate) fn contains_rendered_substring(dom: &VirtualDom, substring: &str) -> bool {
    let root = dom.base_scope().root_node();
    visit_rendered_texts(dom, root, root.template.roots, &mut |text| {
        text.contains(substring)
    })
}

fn visit_rendered_attr(
    dom: &VirtualDom,
    node: &VNode,
    roots: &[TemplateNode],
    attr_name: &str,
    expected: &str,
) -> bool {
    for root in roots {
        match root {
            TemplateNode::Element {
                attrs, children, ..
            } => {
                if element_attr(node, attrs, attr_name).as_deref() == Some(expected)
                    || visit_rendered_attr(dom, node, children, attr_name, expected)
                {
                    return true;
                }
            }
            TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                DynamicNode::Fragment(nodes) => {
                    for child in nodes {
                        if visit_rendered_attr(
                            dom,
                            child,
                            child.template.roots,
                            attr_name,
                            expected,
                        ) {
                            return true;
                        }
                    }
                }
                DynamicNode::Component(child) => {
                    if let Some(scope) = child.mounted_scope(*id, node, dom) {
                        let root = scope.root_node();
                        if visit_rendered_attr(dom, root, root.template.roots, attr_name, expected)
                        {
                            return true;
                        }
                    }
                }
                _ => {}
            },
            TemplateNode::Text { .. } => {}
        }
    }
    false
}

pub(crate) fn has_rendered_attr(dom: &VirtualDom, attr_name: &str, expected: &str) -> bool {
    let root = dom.base_scope().root_node();
    visit_rendered_attr(dom, root, root.template.roots, attr_name, expected)
}

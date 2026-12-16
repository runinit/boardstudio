//! The rail tools and their activation rules. Plain logic: compiled natively for tests.
use super::layout_selection_kind::LayoutSelectionKind;
use crate::{matrix_transform_operation::MatrixTransformField, part_rail::PartRailFacts};
use boardstudio_web_ui_model::tree::TreeContext;

/// The rail tools. Matrix selections offer the placement tools; an independent part offers Move,
/// Rotate, Spread and Stagger; both end in the Anchor pick token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutTransformTool {
    Stagger,
    Spread,
    Offset,
    /// Carries one row or key sideways through its running frame.
    Shift,
    /// Turns one row's or one key's running frame, in degrees.
    Bend,
    Splay,
    Origin,
    /// Moves the selected matrix (or independent part) through its Origin.
    Move,
    /// Turns the selected matrix (or independent part).
    Rotate,
    /// Arms canvas Anchor pick mode; the token toggles and never starts a drag.
    Anchor,
}

impl From<crate::part_rail::PartRailTool> for LayoutTransformTool {
    fn from(tool: crate::part_rail::PartRailTool) -> Self {
        use crate::part_rail::PartRailTool as P;
        match tool {
            P::Move => Self::Move,
            P::Rotate => Self::Rotate,
            P::Spread => Self::Spread,
            P::Stagger => Self::Stagger,
            P::Anchor => Self::Anchor,
        }
    }
}

impl LayoutTransformTool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stagger => "Stagger",
            Self::Spread => "Spread",
            Self::Offset => "Offset",
            Self::Shift => "Shift",
            Self::Bend => "Bend",
            Self::Splay => "Splay",
            Self::Origin => "Origin",
            Self::Move => "Move",
            Self::Rotate => "Rotate",
            Self::Anchor => "Anchor",
        }
    }

    /// The Inspector field whose amber preview shows this token's movers, if the tool moves any.
    pub fn preview_field(self, context: &TreeContext) -> Option<MatrixTransformField> {
        use MatrixTransformField as F;
        match (self, context) {
            (Self::Stagger, TreeContext::Column { .. }) => Some(F::ColumnStagger),
            (Self::Spread, _) => Some(F::ColumnSpread),
            (Self::Splay, _) => Some(F::ColumnSplay),
            (Self::Offset, TreeContext::Row { .. }) => Some(F::RowOffsetX),
            (Self::Offset, _) => Some(F::ColumnOffsetX),
            (Self::Shift, TreeContext::Row { .. }) => Some(F::RowShiftX),
            (Self::Shift, TreeContext::Key { .. }) => Some(F::KeyShiftX),
            (Self::Bend, TreeContext::Row { .. }) => Some(F::RowBend),
            (Self::Bend, TreeContext::Key { .. }) => Some(F::KeyBend),
            (Self::Move, _) => Some(F::OriginX),
            (Self::Rotate, _) => Some(F::MatrixRotation),
            _ => None,
        }
    }
}

/// What choosing a menu tool does: the tool that is active afterwards and the selection kind to
/// switch to. Choosing the active tool again turns it off. Offset keeps a Row selection; Shift and
/// Bend keep a Row or Key; Move, Rotate and Anchor keep the selection; everything else becomes the
/// selection's Column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolActivation {
    pub active: Option<LayoutTransformTool>,
    pub selection_kind: Option<LayoutSelectionKind>,
}

pub fn activate_transform_tool(
    active: Option<LayoutTransformTool>,
    tool: LayoutTransformTool,
    context: &TreeContext,
) -> ToolActivation {
    use LayoutSelectionKind as Kind;
    use LayoutTransformTool as Tool;
    if active == Some(tool) {
        return ToolActivation {
            active: None,
            selection_kind: None,
        };
    }
    let selection_kind = match (tool, context) {
        (Tool::Move | Tool::Rotate | Tool::Anchor, _) => None,
        (Tool::Offset | Tool::Shift | Tool::Bend, TreeContext::Row { .. }) => Some(Kind::Row),
        (Tool::Shift | Tool::Bend, TreeContext::Key { .. }) => Some(Kind::Key),
        _ => Some(Kind::Column),
    };
    ToolActivation {
        active: Some(tool),
        selection_kind,
    }
}

/// Ticket 07: `part` carries the mount site's part-rail facts for an
/// independent part selection (a `Component` with a part id and no matrix).
/// Matrix members and companions name themselves in the facts and keep their
/// matrix's tools.
pub fn transform_tools(
    context: &TreeContext,
    active: Option<LayoutTransformTool>,
    handles_visible: bool,
    part: Option<PartRailFacts>,
) -> Vec<LayoutTransformTool> {
    use crate::part_rail::part_rail_tools;
    use LayoutTransformTool as Tool;
    let part_tools = |facts: PartRailFacts| {
        part_rail_tools(facts)
            .into_iter()
            .map(Tool::from)
            .collect::<Vec<_>>()
    };
    if !handles_visible {
        // View-only: every passive handle hides, but the active tool keeps
        // the handle its gesture requires. Origin and Splay expose their
        // origin through the active overlay itself, so no extra overlay is
        // needed. With no active tool nothing draws.
        return match (context, active) {
            (TreeContext::Column { .. }, Some(tool))
            | (TreeContext::Row { .. }, Some(tool @ (Tool::Offset | Tool::Shift | Tool::Bend)))
            | (TreeContext::Key { .. }, Some(tool @ (Tool::Shift | Tool::Bend)))
            | (TreeContext::Matrix { .. }, Some(tool @ (Tool::Move | Tool::Rotate))) => vec![tool],
            // Ticket 07: a hidden part rail keeps only its active tool.
            (TreeContext::Component { .. }, Some(tool)) => part
                .filter(|facts| part_tools(*facts).contains(&tool))
                .map_or_else(Vec::new, |_| vec![tool]),
            _ => Vec::new(),
        };
    }
    match context {
        TreeContext::Column { .. } => {
            vec![
                Tool::Stagger,
                Tool::Offset,
                Tool::Spread,
                Tool::Splay,
                Tool::Origin,
            ]
        }
        TreeContext::Row { .. } => vec![Tool::Offset, Tool::Shift, Tool::Bend],
        TreeContext::Key { .. } => vec![Tool::Shift, Tool::Bend],
        // Ticket 08: the rail of a matrix ends in the Anchor token. The
        // mount site only mounts it while the matrix is anchored (the
        // projection arms no pick without an anchor to retarget).
        TreeContext::Matrix { .. } => vec![Tool::Move, Tool::Rotate, Tool::Anchor],
        // Ticket 07: an independent part gets its own rail; without facts
        // (a member or companion) nothing draws.
        TreeContext::Component { .. } => part.map_or_else(Vec::new, part_tools),
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LayoutSelectionKind as Kind;
    use LayoutTransformTool as Tool;

    fn context_of(kind: &str) -> TreeContext {
        let matrix_id = "matrix".to_owned();
        match kind {
            "row" => TreeContext::Row { matrix_id, row: 1 },
            "column" => TreeContext::Column {
                matrix_id,
                column: 2,
            },
            "key" => TreeContext::Key {
                matrix_id,
                row: 1,
                column: 2,
            },
            "part" => TreeContext::Component {
                part_id: Some("mcu".into()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            },
            _ => TreeContext::Matrix { matrix_id },
        }
    }

    #[test]
    fn activation_changes_the_selection_kind_per_tool() {
        for (tool, selection, expected) in [
            // Offset keeps a Row and turns the rest into their Column.
            (Tool::Offset, "row", Kind::Row),
            (Tool::Offset, "key", Kind::Column),
            (Tool::Offset, "matrix", Kind::Column),
            // Shift and Bend keep a Row or a Key and turn the rest into their Column.
            (Tool::Shift, "row", Kind::Row),
            (Tool::Shift, "key", Kind::Key),
            (Tool::Bend, "column", Kind::Column),
            // Stagger is a column parameter, so every selection asks for a Column.
            (Tool::Stagger, "row", Kind::Column),
            (Tool::Splay, "row", Kind::Column),
            (Tool::Origin, "key", Kind::Column),
        ] {
            assert_eq!(
                activate_transform_tool(None, tool, &context_of(selection)),
                ToolActivation {
                    active: Some(tool),
                    selection_kind: Some(expected)
                },
                "{tool:?} on a {selection} selection"
            );
        }
        // Move, Rotate and Anchor edit or retarget the selection itself, so no selection change is requested.
        for tool in [Tool::Move, Tool::Rotate, Tool::Anchor] {
            for selection in ["row", "column", "key", "matrix"] {
                assert_eq!(
                    activate_transform_tool(None, tool, &context_of(selection)),
                    ToolActivation {
                        active: Some(tool),
                        selection_kind: None
                    }
                );
            }
        }
        // Choosing the active tool again turns it off; switching replaces it.
        assert_eq!(
            activate_transform_tool(Some(Tool::Offset), Tool::Offset, &context_of("row")),
            ToolActivation {
                active: None,
                selection_kind: None
            }
        );
        assert_eq!(
            activate_transform_tool(Some(Tool::Stagger), Tool::Offset, &context_of("row")).active,
            Some(Tool::Offset)
        );
    }

    #[test]
    fn rail_tokens_preview_the_inspector_field_with_the_same_movers() {
        use MatrixTransformField as Field;
        for (tool, selection, expected) in [
            (Tool::Stagger, "column", Some(Field::ColumnStagger)),
            (Tool::Stagger, "row", None),
            (Tool::Offset, "row", Some(Field::RowOffsetX)),
            (Tool::Offset, "key", Some(Field::ColumnOffsetX)),
            (Tool::Shift, "key", Some(Field::KeyShiftX)),
            (Tool::Shift, "column", None),
            (Tool::Bend, "row", Some(Field::RowBend)),
            (Tool::Move, "matrix", Some(Field::OriginX)),
            (Tool::Rotate, "matrix", Some(Field::MatrixRotation)),
            (Tool::Origin, "column", None),
            (Tool::Anchor, "matrix", None),
        ] {
            assert_eq!(
                tool.preview_field(&context_of(selection)),
                expected,
                "{tool:?} on a {selection} selection"
            );
        }
    }

    const ANCHORED: PartRailFacts = PartRailFacts {
        anchored: true,
        anchor_column: 1,
        locked: false,
        member_or_companion: false,
    };
    const DETACHED: PartRailFacts = PartRailFacts {
        anchored: false,
        anchor_column: 0,
        ..ANCHORED
    };

    #[test]
    fn explicit_offset_and_origin_activate_the_named_canvas_handle() {
        use Tool::{Anchor, Bend, Move, Offset, Origin, Rotate, Shift, Splay, Spread, Stagger};
        let column = context_of("column");
        for active in [Some(Offset), Some(Origin), None] {
            assert_eq!(
                transform_tools(&column, active, true, None),
                vec![Stagger, Offset, Spread, Splay, Origin],
                "column with {active:?}"
            );
        }
        // Ticket 05: a Row keeps its shipped Offset next to Shift and Bend;
        // a Key offers Shift and Bend.
        let row = context_of("row");
        for active in [Some(Stagger), None] {
            assert_eq!(
                transform_tools(&row, active, true, None),
                vec![Offset, Shift, Bend]
            );
        }
        let key = context_of("key");
        assert_eq!(transform_tools(&key, None, true, None), vec![Shift, Bend]);
        let matrix = context_of("matrix");
        for active in [None, Some(Move)] {
            assert_eq!(
                transform_tools(&matrix, active, true, None),
                vec![Move, Rotate, Anchor]
            );
        }
        assert_eq!(
            transform_tools(&matrix, Some(Move), false, None),
            vec![Move]
        );

        // Ticket 07: an independent part gets its own rail from the mount
        // site's facts; without facts (a member or companion) nothing draws.
        let part = context_of("part");
        let tools = |facts| transform_tools(&part, None, true, Some(facts));
        let first_column = PartRailFacts {
            anchor_column: 0,
            ..ANCHORED
        };
        assert_eq!(tools(ANCHORED), vec![Move, Rotate, Spread, Stagger, Anchor]);
        assert_eq!(tools(first_column), vec![Move, Rotate, Stagger, Anchor]);
        assert_eq!(tools(DETACHED), vec![Move, Rotate, Anchor]);
        assert_eq!(
            tools(PartRailFacts {
                locked: true,
                ..ANCHORED
            }),
            Vec::new()
        );
        assert_eq!(transform_tools(&part, None, true, None), Vec::new());
        // A matrix member or companion names itself in the facts and draws no
        // part rail.
        let member = PartRailFacts {
            member_or_companion: true,
            ..ANCHORED
        };
        assert_eq!(tools(member), Vec::new());
        // A matrix member keeps its matrix's key tools, never the part rail.
        assert_eq!(
            transform_tools(&key, None, true, Some(ANCHORED)),
            vec![Shift, Bend]
        );
    }

    /// Ticket 23: the Handles toggle is view-only. Hidden handles drop every
    /// passive overlay but keep the active tool's required handle; with no
    /// active tool nothing draws.
    #[test]
    fn hidden_handles_keep_only_the_active_tool() {
        use Tool::{Bend, Move, Offset, Origin, Shift, Spread, Stagger};
        for (selection, tools) in [
            ("column", &[Stagger, Spread, Origin][..]),
            ("row", &[Offset, Shift, Bend]),
            ("key", &[Shift, Bend]),
        ] {
            let context = context_of(selection);
            assert_eq!(transform_tools(&context, None, false, None), Vec::new());
            for &tool in tools {
                assert_eq!(
                    transform_tools(&context, Some(tool), false, None),
                    vec![tool],
                    "{tool:?} on a {selection} selection"
                );
            }
        }
        // Row and Key selections never draw a Stagger handle, even hidden.
        for selection in ["row", "key"] {
            assert_eq!(
                transform_tools(&context_of(selection), Some(Stagger), false, None),
                Vec::new()
            );
        }
        // Ticket 07: a hidden part rail keeps only its active tool.
        let part = context_of("part");
        let hidden = |active, facts| transform_tools(&part, active, false, Some(facts));
        assert_eq!(hidden(None, ANCHORED), Vec::new());
        assert_eq!(hidden(Some(Spread), ANCHORED), vec![Spread]);
        assert_eq!(hidden(Some(Move), DETACHED), vec![Move]);
        // Spread is not in the detached rail, even hidden.
        assert_eq!(hidden(Some(Spread), DETACHED), Vec::new());
    }
}

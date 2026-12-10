use super::helpers::{is_false, is_zero_f64, is_zero_vec2};
use boardstudio_contracts::{Side, Vec2};
use serde::{Deserialize, Serialize};

/// Ticket 13: an independent part's placement in the column vocabulary. The
/// part follows the anchor key's pose through the Follow subset; Spread,
/// Stagger and Splay carry in the anchor frame, then Offset and Rotation
/// apply for the part alone. `matrix_id` names the anchor key's matrix, which
/// must live in the part's own layout.
///
/// Slice 2 adds the optional [`EdgeAnchor`] arm for PCB gasket tabs: while
/// `edge` is `Some`, the column fields above are inert and evaluation derives
/// the pose from the named board edge instead. The arm is `#[serde(default)]`
/// with no `deny_unknown_fields` on this struct, so documents saved before it
/// (and old binaries reading new documents) keep working with no
/// `formatVersion` bump.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PartAnchor {
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
    pub follow: Follow,
    pub spread: f64,
    pub stagger: f64,
    pub splay: f64,
    pub offset: Vec2,
    pub rotation: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<EdgeAnchor>,
}

impl PartAnchor {
    /// Whether the anchor derives its pose from a board edge (Slice 2) rather
    /// than the column vocabulary (ticket 13).
    pub fn is_edge(&self) -> bool {
        self.edge.is_some()
    }
}

/// Slice 2: an edge-relative anchor for an auto-placed PCB gasket tab.
///
/// The tab sits at `fraction` along the board-edge segment matching
/// (`reference`, `outward`, `edge_length`) on the `region` ring of `board_id`,
/// with its rotation derived from the edge's own outward normal, so outline
/// edits, split-gap changes and `PartEnvelope` margin changes move the tab
/// with its edge. `reference`/`outward`/`edge_length` are the placement-time
/// fingerprint: evaluation re-resolves the current edge geometrically (nearest
/// segment to `reference` with a compatible outward on the region ring), and
/// falls back to the stored pose when the edge is gone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EdgeAnchor {
    pub board_id: String,
    pub region: String,
    pub fraction: f64,
    pub reference: Vec2,
    pub outward: Vec2,
    pub edge_length: f64,
}

/// Ticket 13: one typed edit to an anchored part's carried or local values.
/// Spread/Stagger/Splay carry from the anchor; Offset/Rotation are the part's
/// own. Anchor retargets, Follow changes and Detach are separate operations
/// because they re-solve the values to keep the pose.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
pub enum PartAnchorValueChange {
    Spread(f64),
    Stagger(f64),
    Splay(f64),
    Offset(Vec2),
    Rotation(f64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Matrix {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub rows: u32,
    pub columns: u32,
    pub pitch: Vec2,
    pub origin: Vec2,
    #[serde(rename = "definitionId")]
    pub definition_id: String,
    #[serde(rename = "partIds")]
    pub part_ids: Vec<String>,
    #[serde(rename = "boardId", skip_serializing_if = "Option::is_none")]
    pub board_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Mirror>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(rename = "edgeGap", skip_serializing_if = "Option::is_none")]
    pub edge_gap: Option<Vec2>,
    #[serde(rename = "diodeDirection", skip_serializing_if = "Option::is_none")]
    pub diode_direction: Option<DiodeDirection>,
    #[serde(
        rename = "columnLayout",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub column_layout: Vec<ColumnLayout>,
    #[serde(rename = "rowLayout", default, skip_serializing_if = "Vec::is_empty")]
    pub row_layout: Vec<RowLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<MatrixAnchor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<MatrixCell>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatrixCell {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<Vec2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<f64>,
    /// Removed slots have neither generated members nor snapping geometry.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    pub row: u32,
    pub column: u32,
    pub enabled: bool,
    #[serde(rename = "definitionId", skip_serializing_if = "Option::is_none")]
    pub definition_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<Vec2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assemblies: Vec<MatrixAssembly>,
    #[serde(
        rename = "assembliesLocal",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub assemblies_local: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ColumnLayout {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub stagger: f64,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub splay: f64,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub rotation: f64,
    #[serde(skip_serializing_if = "is_zero_vec2")]
    pub splay_origin: Vec2,
    #[serde(skip_serializing_if = "is_zero_vec2")]
    pub offset: Vec2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RowLayout {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding: Option<f64>,
    #[serde(skip_serializing_if = "is_zero_vec2")]
    pub shift: Vec2,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub bend: f64,
    #[serde(skip_serializing_if = "is_zero_vec2")]
    pub offset: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<FollowComponent>", into = "Vec<FollowComponent>")]
pub struct Follow {
    pub x: bool,
    pub y: bool,
    pub rotation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FollowComponent {
    X,
    Y,
    Rotation,
}

impl TryFrom<Vec<FollowComponent>> for Follow {
    type Error = &'static str;
    fn try_from(values: Vec<FollowComponent>) -> Result<Self, Self::Error> {
        for (index, value) in values.iter().enumerate() {
            if values[..index].contains(value) {
                return Err("Follow components must be unique");
            }
        }
        Ok(Self {
            x: values.contains(&FollowComponent::X),
            y: values.contains(&FollowComponent::Y),
            rotation: values.contains(&FollowComponent::Rotation),
        })
    }
}

impl From<Follow> for Vec<FollowComponent> {
    fn from(follow: Follow) -> Self {
        [
            (follow.x, FollowComponent::X),
            (follow.y, FollowComponent::Y),
            (follow.rotation, FollowComponent::Rotation),
        ]
        .into_iter()
        .filter_map(|(enabled, component)| enabled.then_some(component))
        .collect()
    }
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            x: true,
            y: true,
            rotation: true,
        }
    }
}

/// Stored anchor target: the `single | aggregate` union from ticket 28
/// (`anchor.target: { single: {matrixId,row,column} } | { aggregate: {...} }`
/// with top-level `follow` unchanged). The untagged document grammar keeps
/// the flat shape so saved single-key anchors open byte-identical: a bare
/// `{matrixId,row,column,follow}` document is the single arm, a
/// `{follow,aggregate}` document is the aggregate arm, and a document naming
/// both arms is refused at admission, matching upstream's ref+aggregate
/// throw. The arms are matched explicitly (rather than with an untagged
/// enum) so each arm's inner refusal — e.g. the unknown aggregate method —
/// keeps its own error instead of collapsing into an untagged mismatch.
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixAnchor {
    /// Single-key target. Inert while the aggregate arm is present: the
    /// admission grammar never populates both arms, so in-memory single
    /// fields on an aggregate anchor stay empty/zero and `targets()` never
    /// reads them. Inert fields are also omitted when an aggregate anchor
    /// serializes, so saved aggregate anchors reopen.
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
    pub follow: Follow,
    /// Aggregate arm (average / intersection over single-key parts). When
    /// present, evaluation resolves every part and combines the poses before
    /// Origin/Rotation and Follow apply; the single-key fields above are
    /// ignored. Parts are single-key refs only: nesting is unrepresentable.
    pub aggregate: Option<AggregateAnchor>,
}

impl serde::Serialize for MatrixAnchor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        match &self.aggregate {
            None => {
                let mut anchor = serializer.serialize_struct("MatrixAnchor", 4)?;
                anchor.serialize_field("matrixId", &self.matrix_id)?;
                anchor.serialize_field("row", &self.row)?;
                anchor.serialize_field("column", &self.column)?;
                anchor.serialize_field("follow", &self.follow)?;
                anchor.end()
            }
            Some(aggregate) => {
                let mut anchor = serializer.serialize_struct("MatrixAnchor", 2)?;
                anchor.serialize_field("follow", &self.follow)?;
                anchor.serialize_field("aggregate", aggregate)?;
                anchor.end()
            }
        }
    }
}

impl<'de> serde::Deserialize<'de> for MatrixAnchor {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(AnchorUnionVisitor)
    }
}

struct AnchorUnionVisitor;

impl<'de> serde::de::Visitor<'de> for AnchorUnionVisitor {
    type Value = MatrixAnchor;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str(
            "a single-key anchor {matrixId, row, column, follow} or an aggregate anchor {follow, aggregate}",
        )
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<MatrixAnchor, A::Error> {
        use serde::de::Error;
        let mut matrix_id: Option<String> = None;
        let mut row: Option<u32> = None;
        let mut column: Option<u32> = None;
        let mut follow = Follow::default();
        let mut follow_seen = false;
        let mut aggregate: Option<AggregateAnchor> = None;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "matrixId" => {
                    if matrix_id.is_some() {
                        return Err(A::Error::duplicate_field("matrixId"));
                    }
                    matrix_id = Some(map.next_value()?);
                }
                "row" => {
                    if row.is_some() {
                        return Err(A::Error::duplicate_field("row"));
                    }
                    row = Some(map.next_value()?);
                }
                "column" => {
                    if column.is_some() {
                        return Err(A::Error::duplicate_field("column"));
                    }
                    column = Some(map.next_value()?);
                }
                "follow" => {
                    if follow_seen {
                        return Err(A::Error::duplicate_field("follow"));
                    }
                    follow_seen = true;
                    follow = map.next_value()?;
                }
                "aggregate" => {
                    if aggregate.is_some() {
                        return Err(A::Error::duplicate_field("aggregate"));
                    }
                    aggregate = Some(map.next_value()?);
                }
                other => {
                    return Err(A::Error::unknown_field(
                        other,
                        &["matrixId", "row", "column", "follow", "aggregate"],
                    ));
                }
            }
        }
        if aggregate.is_some() && (matrix_id.is_some() || row.is_some() || column.is_some()) {
            return Err(A::Error::custom(
                "Matrix anchor cannot combine a single-key target (matrixId/row/column) with an aggregate arm; name one target",
            ));
        }
        Ok(MatrixAnchor {
            matrix_id: matrix_id.unwrap_or_default(),
            row: row.unwrap_or_default(),
            column: column.unwrap_or_default(),
            follow,
            aggregate,
        })
    }
}

impl MatrixAnchor {
    /// Every single-key target this anchor resolves: the single key, or each
    /// aggregate part in order. Evaluation order, cycle walks and part-aware
    /// guards consume this so aggregates never fall back to the inert
    /// single-key fields.
    pub fn targets(&self) -> Vec<AnchorPart> {
        match &self.aggregate {
            None => vec![AnchorPart {
                matrix_id: self.matrix_id.clone(),
                row: self.row,
                column: self.column,
            }],
            Some(aggregate) => aggregate.parts.clone(),
        }
    }
}

/// Aggregate anchor target: one combined pose from N single-key parts.
/// Unknown methods are refused at admission; the default is upstream's
/// `average`. An empty part list parses but refuses at evaluation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AggregateAnchor {
    #[serde(default)]
    pub method: AggregateMethod,
    #[serde(default)]
    pub parts: Vec<AnchorPart>,
}

/// Upstream Ergogen aggregators, nothing else. Deserializing any other
/// method name fails, which is the unknown-method refusal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AggregateMethod {
    #[default]
    Average,
    Intersect,
}

/// One single-key part reference. There is no nested-anchor arm here, so
/// aggregates cannot nest by construction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnchorPart {
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixAssembly {
    pub id: String,
    #[serde(rename = "definitionId")]
    pub definition_id: String,
    pub offset: Vec2,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mirror {
    None,
    X,
    Y,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiodeDirection {
    Row2col,
    Col2row,
}

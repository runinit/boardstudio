use serde::{Deserialize, Serialize};

/// Serialize an `Rc<[f32]>` mesh buffer as a plain number array (serde's
/// `rc` feature stays off so the web feature graph is unchanged).
fn serialize_rc_f32s<S: serde::Serializer>(
    values: &std::rc::Rc<[f32]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = serializer.serialize_seq(Some(values.len()))?;
    for value in values.iter() {
        seq.serialize_element(value)?;
    }
    seq.end()
}

fn deserialize_rc_f32s<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::rc::Rc<[f32]>, D::Error> {
    Vec::<f32>::deserialize(deserializer).map(std::rc::Rc::from)
}

fn serialize_opt_rc_f32s<S: serde::Serializer>(
    values: &Option<std::rc::Rc<[f32]>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match values {
        Some(values) => serialize_rc_f32s(values, serializer),
        None => serializer.serialize_none(),
    }
}

fn deserialize_opt_rc_f32s<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<std::rc::Rc<[f32]>>, D::Error> {
    Option::<Vec<f32>>::deserialize(deserializer).map(|values| values.map(std::rc::Rc::from))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CadBodyMesh {
    pub id: String,
    pub name: String,
    /// Shared immutable buffers: clones are O(1) and pass straight into
    /// `SceneMeshBuffers`/`Float32Array` without copying floats.
    #[serde(
        serialize_with = "serialize_rc_f32s",
        deserialize_with = "deserialize_rc_f32s"
    )]
    pub positions: std::rc::Rc<[f32]>,
    #[serde(
        serialize_with = "serialize_rc_f32s",
        deserialize_with = "deserialize_rc_f32s"
    )]
    pub normals: std::rc::Rc<[f32]>,
    /// Precomputed split feature edges (`3 * N` floats each), matching
    /// `BodyInput.edgeStarts`/`edgeEnds`. Both present together or both
    /// omitted; an empty pair means "precomputed: 0 feature edges".
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_opt_rc_f32s",
        deserialize_with = "deserialize_opt_rc_f32s"
    )]
    pub edge_starts: Option<std::rc::Rc<[f32]>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_opt_rc_f32s",
        deserialize_with = "deserialize_opt_rc_f32s"
    )]
    pub edge_ends: Option<std::rc::Rc<[f32]>>,
}

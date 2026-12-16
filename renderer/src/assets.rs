use three_d::{Mat4, Vec3, Vec4};

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors: Option<Vec<f32>>,
}

pub(crate) const MAX_MODEL_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_MODEL_POSITION_FLOATS: usize = 18_000_000;
use three_d_asset::{
    Geometry, InnerSpace, Matrix, Positions, Scene, SquareMatrix, TriMesh, io::deserialize,
};

pub fn decode_stl(bytes: &[u8]) -> Result<ModelMesh, String> {
    check_size(bytes)?;
    let scene: Scene = deserialize("model.stl", bytes.to_vec())
        .map_err(|error| format!("STL preview failed: {error}"))?;
    let mut mesh = ModelMesh::default();
    for node in &scene.children {
        append_scene_node(&scene, node, Mat4::identity(), &mut mesh)?;
    }
    mesh.finish("STL")
}

pub(crate) fn check_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_MODEL_BYTES {
        return Err("Model must be between 1 byte and 32 MiB".to_owned());
    }
    Ok(())
}

pub(crate) fn append_geometry(
    triangles: &TriMesh,
    transform: Mat4,
    color: [f32; 3],
    vertex_colors: Option<&[[f32; 3]]>,
    result: &mut ModelMesh,
) -> Result<(), String> {
    let vertex_count = match &triangles.positions {
        Positions::F32(values) => values.len(),
        Positions::F64(values) => values.len(),
    };
    let indices = triangles.indices.to_u32();
    let count = indices.as_ref().map_or(vertex_count, Vec::len);
    if !count.is_multiple_of(3) {
        return Err("Model has incomplete triangles".to_owned());
    }

    if result.positions.len() + count * 3 > MAX_MODEL_POSITION_FLOATS {
        return Err("Model exceeds preview triangle limits".to_owned());
    }
    let normals = triangles
        .normals
        .as_deref()
        .filter(|values| values.len() == vertex_count);
    if result.colors.is_none() && (vertex_colors.is_some() || triangles.colors.is_some()) {
        result.colors = Some([0.72, 0.75, 0.78].repeat(result.positions.len() / 3));
    }
    let vertex_colors = vertex_colors.filter(|values| values.len() == vertex_count);
    let colors = triangles
        .colors
        .as_deref()
        .filter(|values| values.len() == vertex_count);
    let position = |index: usize| match &triangles.positions {
        Positions::F32(values) => values[index].into(),
        Positions::F64(values) => {
            let p = values[index];
            [p.x as f32, p.y as f32, p.z as f32]
        }
    };
    for start in (0..count).step_by(3) {
        let ids = [start, start + 1, start + 2]
            .map(|i| indices.as_ref().map_or(i, |values| values[i] as usize));
        if ids.iter().any(|index| *index >= vertex_count) {
            return Err("Model contains an invalid triangle index".to_owned());
        }
        let points = ids.map(position);
        let face_normal = normal_from_points(points);
        for (index, point) in ids.into_iter().zip(points) {
            let point = crate::transform_point(transform, point);
            let normal = normals
                .map(|values| transform_normal(transform, values[index].into()))
                .unwrap_or(face_normal);
            result.positions.extend_from_slice(&point);
            result.normals.extend_from_slice(&normal);
            if let Some(output) = &mut result.colors {
                let vertex_color = vertex_colors
                    .map(|values| values[index])
                    .or_else(|| colors.map(|values| rgb(values[index])))
                    .unwrap_or(color);
                output.extend_from_slice(&vertex_color);
            }
        }
    }
    Ok(())
}

fn append_scene_node(
    scene: &Scene,
    node: &three_d_asset::Node,
    transform: Mat4,
    result: &mut ModelMesh,
) -> Result<(), String> {
    let combined = transform * node.transformation;
    if let Some(Geometry::Triangles(triangles)) = &node.geometry {
        let material = node
            .material_index
            .and_then(|index| scene.materials.get(index));
        let color = material.map_or([0.72, 0.75, 0.78], |material| rgb(material.albedo));
        append_geometry(triangles, combined, color, None, result)?;
    }
    for child in &node.children {
        append_scene_node(scene, child, combined, result)?;
    }
    Ok(())
}

fn rgb(color: three_d::Srgba) -> [f32; 3] {
    [color.r, color.g, color.b].map(|channel| f32::from(channel) / 255.0)
}

fn normal_from_points([a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let a = Vec3::from(a);
    unit_normal((Vec3::from(b) - a).cross(Vec3::from(c) - a))
}

fn transform_normal(transform: Mat4, normal: [f32; 3]) -> [f32; 3] {
    let matrix = transform.invert().map(|matrix| matrix.transpose());
    let value = matrix.map_or(Vec3::new(normal[0], normal[1], normal[2]), |matrix| {
        (matrix * Vec4::new(normal[0], normal[1], normal[2], 0.0)).truncate()
    });
    unit_normal(value)
}

fn unit_normal(value: Vec3) -> [f32; 3] {
    let length = value.magnitude();
    if length > 0.0 {
        [value.x / length, value.y / length, value.z / length]
    } else {
        [0.0, 0.0, 1.0]
    }
}

impl ModelMesh {
    pub(crate) fn finish(mut self, format: &str) -> Result<Self, String> {
        if self.positions.is_empty()
            || !self.positions.len().is_multiple_of(9)
            || self
                .positions
                .iter()
                .chain(self.normals.iter())
                .chain(self.colors.iter().flatten())
                .any(|value| !value.is_finite())
        {
            return Err(format!("{format} model has no finite triangles"));
        }
        if self
            .colors
            .as_ref()
            .is_some_and(|colors| colors.len() != self.positions.len())
        {
            self.colors = None;
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_oversized_stl_before_parsing() {
        assert!(decode_stl(&[]).is_err());
        assert!(decode_stl(&vec![0u8; 33 * 1024 * 1024]).is_err());
    }

    #[test]
    fn rejects_garbage_stl_bytes() {
        let error = decode_stl(b"not a model").unwrap_err();
        assert!(error.starts_with("STL preview failed"), "{error}");
    }
}

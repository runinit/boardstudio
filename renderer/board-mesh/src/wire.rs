//! Board-local mesh packet shared by the worker and renderer.

use crate::BoardLocalGeometry;
use crate::board::flat_normal_bits;
#[cfg(any(test, feature = "test-support"))]
use crate::{BoardBodyGeometry, BoardPrintLayerGeometry, BoardSelectionStrokeGeometry};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardMeshKey {
    pub key: String,
    /// Input fingerprint used by the renderer's surface-based mesh path as well.
    pub fingerprint: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Section {
    offset: u32,
    count: u32,
}

#[derive(Serialize, Deserialize)]
struct Mesh {
    positions: Section,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    normals: Option<Section>,
    indices: Option<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aabb: Option<[[f32; 3]; 2]>,
}

#[derive(Serialize, Deserialize)]
struct PrintLayer {
    kind: String,
    layer: String,
    color: [u8; 4],
    roughness: f32,
    metallic: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flat_normal: Option<[f32; 3]>,
    mesh: Mesh,
}

#[derive(Serialize, Deserialize)]
pub struct BoardMeshHeader {
    #[serde(flatten)]
    pub key: BoardMeshKey,
    body: Mesh,
    colors: Section,
    #[serde(default)]
    cap_index_count: u32,
    print_layers: Vec<PrintLayer>,
    selection_strokes: Vec<Mesh>,
    feature_edge_starts: Section,
    feature_edge_ends: Section,
    holes: Vec<Section>,
}

trait WireElement: Sized {
    const WIDTH: usize;
    fn write(&self, out: &mut Vec<u8>);
    #[cfg(any(test, feature = "test-support"))]
    fn read(bytes: &[u8]) -> Self;
}

macro_rules! scalar {
    ($ty:ty, $size:expr) => {
        impl WireElement for $ty {
            const WIDTH: usize = $size;
            fn write(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            #[cfg(any(test, feature = "test-support"))]
            fn read(bytes: &[u8]) -> Self {
                let mut value = [0; $size];
                value.copy_from_slice(bytes);
                Self::from_le_bytes(value)
            }
        }
    };
}
scalar!(f32, 4);
scalar!(u32, 4);
scalar!(u8, 1);

impl<T: WireElement, const N: usize> WireElement for [T; N] {
    const WIDTH: usize = N * T::WIDTH;
    fn write(&self, out: &mut Vec<u8>) {
        for value in self {
            value.write(out);
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    fn read(bytes: &[u8]) -> Self {
        std::array::from_fn(|i| T::read(&bytes[i * T::WIDTH..(i + 1) * T::WIDTH]))
    }
}

#[derive(Default)]
struct Payload(Vec<u8>);

fn wire_bytes<T: WireElement>(values: &[T]) -> usize {
    values.len().saturating_mul(T::WIDTH)
}

fn mesh_bytes(
    positions: &[impl WireElement],
    normals: &[impl WireElement],
    indices: Option<&[u32]>,
) -> usize {
    wire_bytes(positions)
        .saturating_add(wire_bytes(normals))
        .saturating_add(indices.map_or(0, wire_bytes))
}

impl Payload {
    fn with_capacity(bytes: usize) -> Self {
        Self(Vec::with_capacity(bytes))
    }

    fn section<T: WireElement>(&mut self, values: &[T]) -> Section {
        let section = Section {
            offset: self.0.len() as u32,
            count: values.len() as u32,
        };
        for value in values {
            value.write(&mut self.0);
        }
        section
    }

    fn mesh(
        &mut self,
        positions: &[[f32; 3]],
        normals: Option<&[[f32; 3]]>,
        indices: Option<&[u32]>,
        aabb: Option<[[f32; 3]; 2]>,
    ) -> Mesh {
        Mesh {
            positions: self.section(positions),
            normals: normals.map(|normals| self.section(normals)),
            indices: indices.map(|indices| self.section(indices)),
            aabb,
        }
    }
}

pub fn encode_board_local_geometry(
    key: BoardMeshKey,
    geometry: &BoardLocalGeometry,
) -> Result<Vec<u8>, String> {
    // Pre-size the payload exactly: a 625-key board writes ~66 MiB, and
    // growing from empty re-copies every byte ~2x. Capacity never affects
    // the encoded bytes.
    let mut bytes = mesh_bytes(
        &geometry.body.positions,
        &geometry.body.normals,
        geometry.body.indices.as_deref(),
    )
    .saturating_add(wire_bytes(&geometry.body.colors));
    for layer in &geometry.print_layers {
        let flat_normal = layer
            .flat_normal
            .or_else(|| flat_normal_bits(&layer.normals));
        let layer_normals: &[[f32; 3]] = if flat_normal.is_some() {
            &[]
        } else {
            &layer.normals
        };
        bytes = bytes.saturating_add(mesh_bytes(
            &layer.positions,
            layer_normals,
            layer.indices.as_deref(),
        ));
    }
    for stroke in &geometry.selection_strokes {
        bytes = bytes.saturating_add(mesh_bytes(
            &stroke.positions,
            &stroke.normals,
            stroke.indices.as_deref(),
        ));
    }
    bytes = bytes
        .saturating_add(wire_bytes(&geometry.feature_edge_starts))
        .saturating_add(wire_bytes(&geometry.feature_edge_ends));
    for hole in &geometry.holes {
        bytes = bytes.saturating_add(wire_bytes(hole));
    }
    let mut payload = Payload::with_capacity(bytes);
    let header = BoardMeshHeader {
        key,
        body: payload.mesh(
            &geometry.body.positions,
            Some(&geometry.body.normals),
            geometry.body.indices.as_deref(),
            geometry.body.aabb,
        ),
        colors: payload.section(&geometry.body.colors),
        cap_index_count: geometry.body.cap_index_count,
        print_layers: geometry
            .print_layers
            .iter()
            .map(|layer| {
                let flat_normal = layer
                    .flat_normal
                    .or_else(|| flat_normal_bits(&layer.normals));
                let normals = flat_normal.is_none().then_some(layer.normals.as_slice());
                PrintLayer {
                    kind: layer.kind.clone(),
                    layer: layer.layer.clone(),
                    color: layer.color,
                    roughness: layer.roughness,
                    metallic: layer.metallic,
                    flat_normal,
                    mesh: payload.mesh(
                        &layer.positions,
                        normals,
                        layer.indices.as_deref(),
                        layer.aabb,
                    ),
                }
            })
            .collect(),
        selection_strokes: geometry
            .selection_strokes
            .iter()
            .map(|mesh| {
                payload.mesh(
                    &mesh.positions,
                    Some(&mesh.normals),
                    mesh.indices.as_deref(),
                    mesh.aabb,
                )
            })
            .collect(),
        feature_edge_starts: payload.section(&geometry.feature_edge_starts),
        feature_edge_ends: payload.section(&geometry.feature_edge_ends),
        holes: geometry
            .holes
            .iter()
            .map(|hole| payload.section(hole))
            .collect(),
    };
    let header = serde_json::to_vec(&header)
        .map_err(|error| format!("Could not encode board mesh header: {error}"))?;
    let start = (4 + header.len()).next_multiple_of(4);
    let mut packet = Vec::with_capacity(start + payload.0.len());
    packet.extend_from_slice(&(header.len() as u32).to_le_bytes());
    packet.extend_from_slice(&header);
    packet.resize(start, 0);
    packet.extend(payload.0);
    Ok(packet)
}

pub fn board_mesh_header_bounds(prefix: [u8; 4], len: usize) -> Result<(usize, usize), String> {
    let end = 4usize
        .checked_add(u32::from_le_bytes(prefix) as usize)
        .ok_or("Invalid board mesh header length")?;
    let payload = end
        .checked_next_multiple_of(4)
        .ok_or("Invalid board mesh padding")?;
    if payload > len {
        return Err("Truncated board mesh header".into());
    }
    Ok((end, payload))
}

/// A reader operating on a checked payload range. Browser readers can copy from
/// typed-array views without staging the full packet in WASM.
pub trait BoardMeshSections {
    fn payload_len(&self) -> usize;
    fn f32<const N: usize>(&self, offset: usize, count: usize) -> Vec<[f32; N]>;
    fn u32(&self, offset: usize, count: usize) -> Vec<u32>;
    fn colors(&self, offset: usize, count: usize) -> Vec<[u8; 4]>;
}

impl Section {
    #[cfg(any(test, feature = "test-support"))]
    fn read<T>(
        &self,
        len: usize,
        width: usize,
        copy: impl FnOnce(usize, usize) -> Vec<T>,
    ) -> Result<Vec<T>, String> {
        let offset = self.offset as usize;
        let count = self.count as usize;
        if !offset.is_multiple_of(4) || offset > len || count > (len - offset) / width {
            return Err("Invalid board mesh section".into());
        }
        Ok(copy(offset, count))
    }

    #[cfg(any(test, feature = "test-support"))]
    fn floats<const N: usize>(
        &self,
        source: &impl BoardMeshSections,
    ) -> Result<Vec<[f32; N]>, String> {
        self.read(source.payload_len(), N * 4, |offset, count| {
            source.f32(offset, count)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    fn indices(&self, source: &impl BoardMeshSections) -> Result<Vec<u32>, String> {
        self.read(source.payload_len(), 4, |offset, count| {
            source.u32(offset, count)
        })
    }
}

impl Mesh {
    #[cfg(any(test, feature = "test-support"))]
    fn decode(
        self,
        source: &impl BoardMeshSections,
        flat_normal: Option<[f32; 3]>,
    ) -> Result<BoardSelectionStrokeGeometry, String> {
        let positions = self.positions.floats(source)?;
        if let Some([min, max]) = self.aabb
            && (positions.is_empty()
                || !min.iter().chain(&max).all(|v| v.is_finite())
                || min[0] > max[0]
                || min[1] > max[1]
                || min[2] > max[2]
                || positions.iter().any(|&p| !point_in_aabb(p, min, max)))
        {
            return Err("Invalid board mesh bounds".into());
        }
        let normals = if let Some(flat) = flat_normal {
            if !flat.iter().all(|v| v.is_finite()) {
                return Err("Invalid board mesh flat normal".into());
            }
            if let Some(section) = self.normals {
                let decoded = section.floats::<3>(source)?;
                if !decoded.is_empty() {
                    return Err("Invalid board mesh normals".into());
                }
            }
            Vec::new()
        } else {
            let normals = self
                .normals
                .map(|section| section.floats(source))
                .transpose()?
                .unwrap_or_default();
            if positions.len() != normals.len() {
                return Err("Invalid board mesh vertices or indices".into());
            }
            normals
        };
        let indices = self.indices.map(|s| s.indices(source)).transpose()?;
        if indices.as_ref().is_some_and(|indices| {
            !indices.len().is_multiple_of(3)
                || indices.iter().any(|&i| i as usize >= positions.len())
        }) || (indices.is_none() && !positions.len().is_multiple_of(3))
        {
            return Err("Invalid board mesh vertices or indices".into());
        }
        Ok(BoardSelectionStrokeGeometry {
            positions,
            normals,
            indices,
            aabb: self.aabb,
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
fn point_in_aabb(p: [f32; 3], min: [f32; 3], max: [f32; 3]) -> bool {
    p[0] >= min[0]
        && p[0] <= max[0]
        && p[1] >= min[1]
        && p[1] <= max[1]
        && p[2] >= min[2]
        && p[2] <= max[2]
}

#[cfg(any(test, feature = "test-support"))]
/// Fast sequential (zero-random-access) proof for `board_mesh`'s standard layout:
/// - `positions[0..v]` are top-cap vertices at constant finite `top_z`,
/// - `positions[v..2*v]` are bottom-cap vertices at constant finite `bot_z` with
///   identical XY to `positions[0..v]`,
/// - `indices[0..cap]` and `indices[cap..2*cap]` pair triangle `t` with `(i0+v, i1+v, i2+v)`
///   or `(i0+v, i2+v, i1+v)` and all indices `< v`,
/// - `positions[2*v..]` are 4-vertex wall quads `(a, b, c, d)` with `xy(a)==xy(d) && xy(b)==xy(c)`,
/// - `indices[2*cap..]` only form triangles within a single wall quad (pigeonhole guarantees
///   every wall triangle repeats an XY pair and has zero XY area).
fn valid_sequential_board_cap_layout(
    positions: &[[f32; 3]],
    indices: &[u32],
    cap_index_count: usize,
) -> bool {
    let Some(&first_top_idx) = indices.first() else {
        return false;
    };
    let Some(&first_bot_idx) = indices.get(cap_index_count) else {
        return false;
    };
    let Some(v_u32) = first_bot_idx.checked_sub(first_top_idx) else {
        return false;
    };
    let v = v_u32 as usize;
    let Some(two_v) = v.checked_mul(2) else {
        return false;
    };
    if v == 0 || two_v > positions.len() {
        return false;
    }
    let top_verts = &positions[..v];
    let bot_verts = &positions[v..two_v];
    let wall_verts = &positions[two_v..];
    if !wall_verts.len().is_multiple_of(4) {
        return false;
    }
    let top_z = top_verts[0][2];
    let bot_z = bot_verts[0][2];
    if !top_z.is_finite() || !bot_z.is_finite() {
        return false;
    }
    let top_z_bits = top_z.to_bits();
    let bot_z_bits = bot_z.to_bits();
    for (top, bot) in top_verts.iter().zip(bot_verts.iter()) {
        if top[2].to_bits() != top_z_bits
            || bot[2].to_bits() != bot_z_bits
            || top[0].to_bits() != bot[0].to_bits()
            || top[1].to_bits() != bot[1].to_bits()
        {
            return false;
        }
    }
    for (t_tri, b_tri) in indices[..cap_index_count].as_chunks::<3>().0.iter().zip(
        indices[cap_index_count..cap_index_count * 2]
            .as_chunks::<3>()
            .0,
    ) {
        if t_tri[0] >= v_u32 || t_tri[1] >= v_u32 || t_tri[2] >= v_u32 {
            return false;
        }
        let Some(b0) = b_tri[0].checked_sub(v_u32) else {
            return false;
        };
        let Some(b1) = b_tri[1].checked_sub(v_u32) else {
            return false;
        };
        let Some(b2) = b_tri[2].checked_sub(v_u32) else {
            return false;
        };
        if b0 != t_tri[0]
            || !((b1 == t_tri[1] && b2 == t_tri[2]) || (b1 == t_tri[2] && b2 == t_tri[1]))
        {
            return false;
        }
    }
    for quad in wall_verts.as_chunks::<4>().0 {
        if quad[0][0].to_bits() != quad[3][0].to_bits()
            || quad[0][1].to_bits() != quad[3][1].to_bits()
            || quad[1][0].to_bits() != quad[2][0].to_bits()
            || quad[1][1].to_bits() != quad[2][1].to_bits()
        {
            return false;
        }
    }
    let two_v_u32 = two_v as u32;
    for w_tri in indices[cap_index_count * 2..].as_chunks::<3>().0 {
        let (Some(a), Some(b), Some(c)) = (
            w_tri[0].checked_sub(two_v_u32),
            w_tri[1].checked_sub(two_v_u32),
            w_tri[2].checked_sub(two_v_u32),
        ) else {
            return false;
        };
        let qa = a >> 2;
        if (b >> 2) != qa || (c >> 2) != qa {
            return false;
        }
    }
    true
}

#[cfg(any(test, feature = "test-support"))]
/// Verify that a non-zero `cap_index_count` matches `board_mesh`'s exact paired
/// flat-cap + vertical-wall-remainder layout so `accumulate_board_caps` stays
/// bit-identical to full-mesh rasterization even on untrusted external packets.
fn valid_board_cap_layout(
    positions: &[[f32; 3]],
    indices: Option<&[u32]>,
    cap_index_count: usize,
) -> bool {
    if cap_index_count == 0 {
        return true;
    }
    let total_indices = indices.map_or(positions.len(), <[u32]>::len);
    if !cap_index_count.is_multiple_of(3)
        || cap_index_count
            .checked_mul(2)
            .is_none_or(|n| n > total_indices)
    {
        return false;
    }
    if let Some(indices) = indices
        && valid_sequential_board_cap_layout(positions, indices, cap_index_count)
    {
        return true;
    }
    let vertex = |idx: usize| -> Option<[f32; 3]> {
        let pos_idx = match indices {
            Some(indices) => *indices.get(idx)? as usize,
            None => idx,
        };
        positions.get(pos_idx).copied()
    };
    let Some(first_top) = vertex(0) else {
        return false;
    };
    let Some(first_bot) = vertex(cap_index_count) else {
        return false;
    };
    if !first_top[2].is_finite() || !first_bot[2].is_finite() {
        return false;
    }
    let top_z_bits = first_top[2].to_bits();
    let bot_z_bits = first_bot[2].to_bits();
    let xy_bits = |p: [f32; 3]| [p[0].to_bits(), p[1].to_bits()];

    let cap_tris = cap_index_count / 3;
    for t in 0..cap_tris {
        let ti = t * 3;
        let bi = cap_index_count + ti;
        let (Some(ta), Some(tb), Some(tc)) = (vertex(ti), vertex(ti + 1), vertex(ti + 2)) else {
            return false;
        };
        let (Some(ba), Some(bb), Some(bc)) = (vertex(bi), vertex(bi + 1), vertex(bi + 2)) else {
            return false;
        };
        if ta[2].to_bits() != top_z_bits
            || tb[2].to_bits() != top_z_bits
            || tc[2].to_bits() != top_z_bits
            || ba[2].to_bits() != bot_z_bits
            || bb[2].to_bits() != bot_z_bits
            || bc[2].to_bits() != bot_z_bits
        {
            return false;
        }
        let (tx0, tx1, tx2) = (xy_bits(ta), xy_bits(tb), xy_bits(tc));
        let (bx0, bx1, bx2) = (xy_bits(ba), xy_bits(bb), xy_bits(bc));
        if tx0 != bx0 || !((tx1 == bx1 && tx2 == bx2) || (tx1 == bx2 && tx2 == bx1)) {
            return false;
        }
    }

    let wall_start = cap_index_count * 2;
    let wall_tris = (total_indices - wall_start) / 3;
    for t in 0..wall_tris {
        let wi = wall_start + t * 3;
        let (Some(a), Some(b), Some(c)) = (vertex(wi), vertex(wi + 1), vertex(wi + 2)) else {
            return false;
        };
        let (xa, xb, xc) = (xy_bits(a), xy_bits(b), xy_bits(c));
        if xa != xb && xb != xc && xa != xc {
            return false;
        }
    }
    true
}

impl BoardMeshHeader {
    #[cfg(any(test, feature = "test-support"))]
    pub fn decode(
        self,
        source: &impl BoardMeshSections,
    ) -> Result<(BoardMeshKey, BoardLocalGeometry), String> {
        let body = self.body.decode(source, None)?;
        let colors = self.colors.read(source.payload_len(), 4, |offset, count| {
            source.colors(offset, count)
        })?;
        if colors.len() != body.positions.len() {
            return Err("Invalid board mesh colors".into());
        }
        let total_indices = body.indices.as_ref().map_or(body.positions.len(), Vec::len);
        if !self.cap_index_count.is_multiple_of(3)
            || (self.cap_index_count as usize)
                .checked_mul(2)
                .is_none_or(|count| count > total_indices)
            || !valid_board_cap_layout(
                &body.positions,
                body.indices.as_deref(),
                self.cap_index_count as usize,
            )
        {
            return Err("Invalid board mesh cap index count".into());
        }
        let feature_edge_starts = self.feature_edge_starts.floats::<3>(source)?;
        let feature_edge_ends = self.feature_edge_ends.floats::<3>(source)?;
        if feature_edge_starts.len() != feature_edge_ends.len() {
            return Err("Invalid board mesh feature edges".into());
        }
        let print_layers = self
            .print_layers
            .into_iter()
            .map(|layer| {
                let mesh = layer.mesh.decode(source, layer.flat_normal)?;
                Ok::<_, String>(BoardPrintLayerGeometry {
                    kind: layer.kind,
                    layer: layer.layer,
                    color: layer.color,
                    roughness: layer.roughness,
                    metallic: layer.metallic,
                    positions: mesh.positions,
                    normals: mesh.normals,
                    flat_normal: layer.flat_normal,
                    indices: mesh.indices,
                    aabb: mesh.aabb,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok((
            self.key,
            BoardLocalGeometry {
                body: BoardBodyGeometry {
                    positions: body.positions,
                    normals: body.normals,
                    colors,
                    indices: body.indices,
                    cap_index_count: self.cap_index_count,
                    aabb: body.aabb,
                },
                print_layers,
                selection_strokes: self
                    .selection_strokes
                    .into_iter()
                    .map(|mesh| mesh.decode(source, None))
                    .collect::<Result<_, _>>()?,
                feature_edge_starts,
                feature_edge_ends,
                holes: self
                    .holes
                    .iter()
                    .map(|section| section.floats(source))
                    .collect::<Result<_, _>>()?,
            },
        ))
    }
}

#[cfg(any(test, feature = "test-support"))]
struct ByteSections<'a>(&'a [u8]);

#[cfg(any(test, feature = "test-support"))]
impl ByteSections<'_> {
    fn read<T: WireElement>(&self, offset: usize, count: usize) -> Vec<T> {
        (0..count)
            .map(|index| {
                let start = offset + index * T::WIDTH;
                T::read(&self.0[start..start + T::WIDTH])
            })
            .collect()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl BoardMeshSections for ByteSections<'_> {
    fn payload_len(&self) -> usize {
        self.0.len()
    }
    fn f32<const N: usize>(&self, offset: usize, count: usize) -> Vec<[f32; N]> {
        self.read(offset, count)
    }
    fn u32(&self, offset: usize, count: usize) -> Vec<u32> {
        self.read(offset, count)
    }
    fn colors(&self, offset: usize, count: usize) -> Vec<[u8; 4]> {
        self.read(offset, count)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn decode_board_local_geometry(
    packet: &[u8],
) -> Result<(BoardMeshKey, BoardLocalGeometry), String> {
    let prefix = packet
        .first_chunk()
        .ok_or("Missing board mesh header length")?;
    let (end, payload) = board_mesh_header_bounds(*prefix, packet.len())?;
    let header: BoardMeshHeader =
        serde_json::from_slice(&packet[4..end]).map_err(|error| error.to_string())?;
    header.decode(&ByteSections(&packet[payload..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BoardContourInput, BoardGeometryInput, board::filled_surface, build_board_local_geometry,
    };

    fn sample_board_geometry() -> BoardLocalGeometry {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 15.0], [0.0, 15.0]];
        let hole = [[5.0, 5.0], [7.0, 5.0], [7.0, 7.0], [5.0, 7.0]];
        let pad = [[10.0, 6.0], [14.0, 6.0], [14.0, 10.0], [10.0, 10.0]];
        let contours = [BoardContourInput {
            points: &outline,
            hole: false,
        }];
        let surfaces = [filled_surface("F.Cu", &pad)];
        let holes = [hole.to_vec()];
        build_board_local_geometry(
            &BoardGeometryInput {
                thickness: 1.6,
                contours: &contours,
                surfaces: &surfaces,
                holes: &holes,
            },
            "pcb",
            "light",
        )
        .unwrap()
    }

    fn repack_packet_header(packet: &[u8], mutate: impl FnOnce(&mut BoardMeshHeader)) -> Vec<u8> {
        let prefix = *packet.first_chunk::<4>().unwrap();
        let (end, payload) = board_mesh_header_bounds(prefix, packet.len()).unwrap();
        let mut header: BoardMeshHeader = serde_json::from_slice(&packet[4..end]).unwrap();
        mutate(&mut header);
        let new_header = serde_json::to_vec(&header).unwrap();
        let new_payload = (4 + new_header.len()).next_multiple_of(4);
        let mut out = Vec::with_capacity(new_payload + packet.len() - payload);
        out.extend_from_slice(&(new_header.len() as u32).to_le_bytes());
        out.extend_from_slice(&new_header);
        out.resize(new_payload, 0);
        out.extend_from_slice(&packet[payload..]);
        out
    }

    #[test]
    fn wire_roundtrip_preserves_cap_index_count_and_split_feature_edges() {
        let geometry = sample_board_geometry();
        assert!(geometry.body.cap_index_count > 0);
        assert!(!geometry.feature_edge_starts.is_empty());
        assert_eq!(
            geometry.feature_edge_starts.len(),
            geometry.feature_edge_ends.len()
        );

        let packet = encode_board_local_geometry(
            BoardMeshKey {
                key: "board-1".into(),
                fingerprint: 42,
            },
            &geometry,
        )
        .unwrap();
        let (decoded_key, decoded) = decode_board_local_geometry(&packet).unwrap();
        assert_eq!(decoded_key.key, "board-1");
        assert_eq!(decoded_key.fingerprint, 42);
        assert_eq!(decoded, geometry);
    }

    #[test]
    fn wire_decode_defaults_missing_cap_index_count_and_rejects_corrupted_headers() {
        let geometry = sample_board_geometry();
        let packet = encode_board_local_geometry(
            BoardMeshKey {
                key: "board-1".into(),
                fingerprint: 7,
            },
            &geometry,
        )
        .unwrap();

        // Missing `cap_index_count` field in JSON defaults to 0 via `#[serde(default)]`.
        let prefix = *packet.first_chunk::<4>().unwrap();
        let (end, payload) = board_mesh_header_bounds(prefix, packet.len()).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&packet[4..end]).unwrap();
        value.as_object_mut().unwrap().remove("cap_index_count");
        let stripped_header = serde_json::to_vec(&value).unwrap();
        let stripped_payload = (4 + stripped_header.len()).next_multiple_of(4);
        let mut legacy = Vec::with_capacity(stripped_payload + packet.len() - payload);
        legacy.extend_from_slice(&(stripped_header.len() as u32).to_le_bytes());
        legacy.extend_from_slice(&stripped_header);
        legacy.resize(stripped_payload, 0);
        legacy.extend_from_slice(&packet[payload..]);
        let (_, legacy_decoded) = decode_board_local_geometry(&legacy).unwrap();
        assert_eq!(legacy_decoded.body.cap_index_count, 0);

        // Non-multiple-of-3 cap_index_count is rejected.
        let bad_mod = repack_packet_header(&packet, |h| h.cap_index_count += 1);
        assert!(decode_board_local_geometry(&bad_mod).is_err());

        // 2 * cap_index_count > total_indices is rejected.
        let total = geometry
            .body
            .indices
            .as_ref()
            .map_or(geometry.body.positions.len(), Vec::len);
        let too_large = repack_packet_header(&packet, |h| {
            h.cap_index_count = ((total / 2 + 3) / 3 * 3) as u32;
        });
        assert!(decode_board_local_geometry(&too_large).is_err());

        // In-range corrupted cap_index_count (e.g. 3 instead of full cap) is rejected.
        assert!(geometry.body.cap_index_count >= 6);
        let truncated_cap = repack_packet_header(&packet, |h| {
            h.cap_index_count = 3;
        });
        assert!(decode_board_local_geometry(&truncated_cap).is_err());

        // Mismatched feature_edge_starts / feature_edge_ends counts are rejected.
        let mismatched_edges = repack_packet_header(&packet, |h| {
            h.feature_edge_ends.count = h.feature_edge_ends.count.saturating_sub(1);
        });
        assert!(decode_board_local_geometry(&mismatched_edges).is_err());

        // Legacy header omitting `aabb` and `flat_normal` (with explicit print-layer normals) decodes cleanly.
        let mut legacy_geom = geometry.clone();
        legacy_geom.body.aabb = None;
        for layer in &mut legacy_geom.print_layers {
            let n = layer.flat_normal.take().unwrap();
            layer.normals = vec![n; layer.positions.len()];
            layer.aabb = None;
        }
        for stroke in &mut legacy_geom.selection_strokes {
            stroke.aabb = None;
        }
        // Encode via manual legacy-like header (with explicit normals, no flat_normal, no aabb).
        let mut legacy_payload = Payload::default();
        let legacy_header = BoardMeshHeader {
            key: BoardMeshKey {
                key: "legacy".into(),
                fingerprint: 1,
            },
            body: legacy_payload.mesh(
                &legacy_geom.body.positions,
                Some(&legacy_geom.body.normals),
                legacy_geom.body.indices.as_deref(),
                None,
            ),
            colors: legacy_payload.section(&legacy_geom.body.colors),
            cap_index_count: legacy_geom.body.cap_index_count,
            print_layers: legacy_geom
                .print_layers
                .iter()
                .map(|layer| PrintLayer {
                    kind: layer.kind.clone(),
                    layer: layer.layer.clone(),
                    color: layer.color,
                    roughness: layer.roughness,
                    metallic: layer.metallic,
                    flat_normal: None,
                    mesh: legacy_payload.mesh(
                        &layer.positions,
                        Some(&layer.normals),
                        layer.indices.as_deref(),
                        None,
                    ),
                })
                .collect(),
            selection_strokes: legacy_geom
                .selection_strokes
                .iter()
                .map(|s| {
                    legacy_payload.mesh(&s.positions, Some(&s.normals), s.indices.as_deref(), None)
                })
                .collect(),
            feature_edge_starts: legacy_payload.section(&legacy_geom.feature_edge_starts),
            feature_edge_ends: legacy_payload.section(&legacy_geom.feature_edge_ends),
            holes: legacy_geom
                .holes
                .iter()
                .map(|h| legacy_payload.section(h))
                .collect(),
        };
        let lh_bytes = serde_json::to_vec(&legacy_header).unwrap();
        let lp_start = (4 + lh_bytes.len()).next_multiple_of(4);
        let mut legacy_pkt = Vec::with_capacity(lp_start + legacy_payload.0.len());
        legacy_pkt.extend_from_slice(&(lh_bytes.len() as u32).to_le_bytes());
        legacy_pkt.extend_from_slice(&lh_bytes);
        legacy_pkt.resize(lp_start, 0);
        legacy_pkt.extend(legacy_payload.0);
        let (_, decoded_legacy_2) = decode_board_local_geometry(&legacy_pkt).unwrap();
        assert_eq!(decoded_legacy_2, legacy_geom);
        // Flat print-layer optimization omits normal bytes from payload.
        assert!(packet.len() - payload < legacy_pkt.len() - lp_start);
        let parsed_header: BoardMeshHeader = serde_json::from_slice(&packet[4..end]).unwrap();
        assert!(parsed_header.print_layers[0].mesh.normals.is_none());
        assert_eq!(
            parsed_header.print_layers[0].flat_normal,
            Some([0.0, 0.0, 1.0])
        );

        // Validation rejects non-finite flat_normal, non-empty normals alongside flat_normal, and invalid aabb.
        let bad_flat = repack_packet_header(&packet, |h| {
            h.print_layers[0].flat_normal = Some([0.0, 0.0, f32::NAN]);
        });
        assert!(decode_board_local_geometry(&bad_flat).is_err());

        let non_empty_normals_with_flat = repack_packet_header(&packet, |h| {
            h.print_layers[0].mesh.normals = Some(h.print_layers[0].mesh.positions.clone());
        });
        assert!(decode_board_local_geometry(&non_empty_normals_with_flat).is_err());

        let bad_aabb = repack_packet_header(&packet, |h| {
            h.body.aabb = Some([[10.0, 0.0, 0.0], [0.0, 1.0, 1.0]]);
        });
        assert!(decode_board_local_geometry(&bad_aabb).is_err());

        // Finite ordered AABB that excludes decoded vertices must also be rejected.
        let undersized_aabb = repack_packet_header(&packet, |h| {
            h.body.aabb = Some([[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]]);
        });
        assert!(decode_board_local_geometry(&undersized_aabb).is_err());
    }
}

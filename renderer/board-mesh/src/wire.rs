//! Board-local mesh packet shared by the worker and renderer.

use crate::{
    BoardBodyGeometry, BoardLocalGeometry, BoardPrintLayerGeometry, BoardSelectionStrokeGeometry,
    EdgeRibbonGeometry,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardMeshKey {
    pub key: String,
    /// Input fingerprint used by the renderer's surface-based mesh path as well.
    pub fingerprint: u64,
}

#[derive(Serialize, Deserialize)]
struct Section {
    offset: u32,
    count: u32,
}

#[derive(Serialize, Deserialize)]
struct Mesh {
    positions: Section,
    normals: Section,
    indices: Option<Section>,
}

#[derive(Serialize, Deserialize)]
struct PrintLayer {
    kind: String,
    layer: String,
    color: [u8; 4],
    roughness: f32,
    metallic: f32,
    mesh: Mesh,
}

#[derive(Serialize, Deserialize)]
pub struct BoardMeshHeader {
    #[serde(flatten)]
    pub key: BoardMeshKey,
    body: Mesh,
    colors: Section,
    print_layers: Vec<PrintLayer>,
    selection_strokes: Vec<Mesh>,
    feature_edges: Section,
    ribbon: Mesh,
    holes: Vec<Section>,
}

trait WireElement: Sized {
    const WIDTH: usize;
    fn write(&self, out: &mut Vec<u8>);
    fn read(bytes: &[u8]) -> Self;
}

macro_rules! scalar {
    ($ty:ty, $size:expr) => {
        impl WireElement for $ty {
            const WIDTH: usize = $size;
            fn write(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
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
    fn read(bytes: &[u8]) -> Self {
        std::array::from_fn(|i| T::read(&bytes[i * T::WIDTH..(i + 1) * T::WIDTH]))
    }
}

#[derive(Default)]
struct Payload(Vec<u8>);

impl Payload {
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
        normals: &[[f32; 3]],
        indices: Option<&[u32]>,
    ) -> Mesh {
        Mesh {
            positions: self.section(positions),
            normals: self.section(normals),
            indices: indices.map(|indices| self.section(indices)),
        }
    }
}

pub fn encode_board_local_geometry(
    key: BoardMeshKey,
    geometry: &BoardLocalGeometry,
    ribbon: &EdgeRibbonGeometry,
) -> Vec<u8> {
    let mut payload = Payload::default();
    let header = BoardMeshHeader {
        key,
        body: payload.mesh(
            &geometry.body.positions,
            &geometry.body.normals,
            geometry.body.indices.as_deref(),
        ),
        colors: payload.section(&geometry.body.colors),
        print_layers: geometry
            .print_layers
            .iter()
            .map(|layer| PrintLayer {
                kind: layer.kind.clone(),
                layer: layer.layer.clone(),
                color: layer.color,
                roughness: layer.roughness,
                metallic: layer.metallic,
                mesh: payload.mesh(&layer.positions, &layer.normals, layer.indices.as_deref()),
            })
            .collect(),
        selection_strokes: geometry
            .selection_strokes
            .iter()
            .map(|mesh| payload.mesh(&mesh.positions, &mesh.normals, mesh.indices.as_deref()))
            .collect(),
        feature_edges: payload.section(&geometry.feature_edges),
        ribbon: payload.mesh(&ribbon.positions, &ribbon.normals, Some(&ribbon.indices)),
        holes: geometry
            .holes
            .iter()
            .map(|hole| payload.section(hole))
            .collect(),
    };
    // The header contains strings, finite generated material values and bounded section offsets.
    let Ok(header) = serde_json::to_vec(&header) else {
        return Vec::new();
    };
    let start = (4 + header.len()).next_multiple_of(4);
    let mut packet = Vec::with_capacity(start + payload.0.len());
    packet.extend_from_slice(&(header.len() as u32).to_le_bytes());
    packet.extend_from_slice(&header);
    packet.resize(start, 0);
    packet.extend(payload.0);
    packet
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

    fn floats<const N: usize>(
        &self,
        source: &impl BoardMeshSections,
    ) -> Result<Vec<[f32; N]>, String> {
        self.read(source.payload_len(), N * 4, |offset, count| {
            source.f32(offset, count)
        })
    }

    fn indices(&self, source: &impl BoardMeshSections) -> Result<Vec<u32>, String> {
        self.read(source.payload_len(), 4, |offset, count| {
            source.u32(offset, count)
        })
    }
}

impl Mesh {
    fn decode(
        self,
        source: &impl BoardMeshSections,
    ) -> Result<BoardSelectionStrokeGeometry, String> {
        let positions = self.positions.floats(source)?;
        let normals = self.normals.floats(source)?;
        let indices = self.indices.map(|s| s.indices(source)).transpose()?;
        if positions.len() != normals.len()
            || indices.as_ref().is_some_and(|indices| {
                !indices.len().is_multiple_of(3)
                    || indices.iter().any(|&i| i as usize >= positions.len())
            })
            || (indices.is_none() && !positions.len().is_multiple_of(3))
        {
            return Err("Invalid board mesh vertices or indices".into());
        }
        Ok(BoardSelectionStrokeGeometry {
            positions,
            normals,
            indices,
        })
    }
}

impl BoardMeshHeader {
    pub fn decode(
        self,
        source: &impl BoardMeshSections,
    ) -> Result<(BoardMeshKey, BoardLocalGeometry, EdgeRibbonGeometry), String> {
        let body = self.body.decode(source)?;
        let colors = self.colors.read(source.payload_len(), 4, |offset, count| {
            source.colors(offset, count)
        })?;
        if colors.len() != body.positions.len() {
            return Err("Invalid board mesh colors".into());
        }
        let ribbon = self.ribbon.decode(source)?;
        let ribbon = EdgeRibbonGeometry {
            positions: ribbon.positions,
            normals: ribbon.normals,
            indices: ribbon.indices.ok_or("Missing edge ribbon indices")?,
        };
        let feature_edges = self
            .feature_edges
            .floats::<6>(source)?
            .into_iter()
            .map(|[a, b, c, d, e, f]| [[a, b, c], [d, e, f]])
            .collect();
        let print_layers = self
            .print_layers
            .into_iter()
            .map(|layer| {
                let mesh = layer.mesh.decode(source)?;
                Ok::<_, String>(BoardPrintLayerGeometry {
                    kind: layer.kind,
                    layer: layer.layer,
                    color: layer.color,
                    roughness: layer.roughness,
                    metallic: layer.metallic,
                    positions: mesh.positions,
                    normals: mesh.normals,
                    indices: mesh.indices,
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
                },
                print_layers,
                selection_strokes: self
                    .selection_strokes
                    .into_iter()
                    .map(|mesh| mesh.decode(source))
                    .collect::<Result<_, _>>()?,
                feature_edges,
                holes: self
                    .holes
                    .iter()
                    .map(|section| section.floats(source))
                    .collect::<Result<_, _>>()?,
            },
            ribbon,
        ))
    }
}

struct ByteSections<'a>(&'a [u8]);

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

pub fn decode_board_local_geometry(
    packet: &[u8],
) -> Result<(BoardMeshKey, BoardLocalGeometry, EdgeRibbonGeometry), String> {
    let prefix = packet
        .first_chunk()
        .ok_or("Missing board mesh header length")?;
    let (end, payload) = board_mesh_header_bounds(*prefix, packet.len())?;
    let header: BoardMeshHeader =
        serde_json::from_slice(&packet[4..end]).map_err(|error| error.to_string())?;
    header.decode(&ByteSections(&packet[payload..]))
}

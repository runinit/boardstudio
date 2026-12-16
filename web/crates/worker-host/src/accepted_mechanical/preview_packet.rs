//! Binary transferable packet carrying Tier 1 `FastPreview` body meshes from
//! the mechanical worker to the page (no JSON float copies).
//!
//! Layout (little-endian): `b"BSPV"`, `u32` version, `u32` body count, then
//! per body: `id` and `name` as `u32` byte length + UTF-8 (each padded to a
//! 4-byte boundary), then `positions`, `normals`, `edge_starts`, `edge_ends`
//! as `u32` float count + `f32` data. Render-only: never export input.

use boardstudio_body_preview::PreviewMesh;

const MAGIC: &[u8; 4] = b"BSPV";
const VERSION: u32 = 1;

/// Encodes posed Tier 1 meshes with their display names.
pub fn encode<'a>(bodies: impl IntoIterator<Item = (&'a str, &'a PreviewMesh)>) -> Vec<u8> {
    let bodies: Vec<_> = bodies.into_iter().collect();
    let floats: usize = bodies
        .iter()
        .map(|(_, mesh)| {
            mesh.positions.len()
                + mesh.normals.len()
                + mesh.edge_starts.len()
                + mesh.edge_ends.len()
        })
        .sum();
    let mut out = Vec::with_capacity(12 + bodies.len() * 64 + floats * 4);
    out.extend_from_slice(MAGIC);
    push_u32(&mut out, VERSION);
    push_u32(&mut out, len_u32(bodies.len()));
    for (name, mesh) in bodies {
        push_str(&mut out, &mesh.id);
        push_str(&mut out, name);
        for values in [
            &mesh.positions,
            &mesh.normals,
            &mesh.edge_starts,
            &mesh.edge_ends,
        ] {
            push_u32(&mut out, len_u32(values.len()));
            for value in values {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    out
}

fn len_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_str(out: &mut Vec<u8>, value: &str) {
    push_u32(out, len_u32(value.len()));
    out.extend_from_slice(value.as_bytes());
    out.resize(out.len().next_multiple_of(4), 0);
}

#[cfg(any(feature = "cad", test))]
pub use decode::decode;

#[cfg(any(feature = "cad", test))]
mod decode {
    use super::{MAGIC, VERSION};
    use crate::body_mesh::CadBodyMesh;
    use std::rc::Rc;

    struct Reader<'a> {
        bytes: &'a [u8],
        at: usize,
    }

    impl Reader<'_> {
        fn take(&mut self, len: usize) -> Result<&[u8], String> {
            let end = self
                .at
                .checked_add(len)
                .filter(|end| *end <= self.bytes.len())
                .ok_or("truncated preview packet")?;
            let slice = &self.bytes[self.at..end];
            self.at = end;
            Ok(slice)
        }

        fn u32(&mut self) -> Result<u32, String> {
            let bytes: [u8; 4] = self
                .take(4)?
                .try_into()
                .map_err(|_| "truncated preview packet")?;
            Ok(u32::from_le_bytes(bytes))
        }

        fn string(&mut self) -> Result<String, String> {
            let len = self.u32()? as usize;
            let text = std::str::from_utf8(self.take(len)?)
                .map_err(|_| "preview packet string is not UTF-8")?
                .to_owned();
            let pad = len.next_multiple_of(4) - len;
            self.take(pad)?;
            Ok(text)
        }

        fn floats(&mut self) -> Result<Rc<[f32]>, String> {
            let count = self.u32()? as usize;
            let bytes = self.take(count.checked_mul(4).ok_or("preview packet overflow")?)?;
            Ok(bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| f32::from_le_bytes(*chunk))
                .collect())
        }
    }

    /// Decodes a packet from [`super::encode`] into renderer-ready bodies.
    pub fn decode(bytes: &[u8]) -> Result<Vec<CadBodyMesh>, String> {
        let mut reader = Reader { bytes, at: 0 };
        if reader.take(4)? != MAGIC {
            return Err("not a preview packet".into());
        }
        let version = reader.u32()?;
        if version != VERSION {
            return Err(format!("unsupported preview packet version {version}"));
        }
        let count = reader.u32()? as usize;
        let mut bodies = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            let id = reader.string()?;
            let name = reader.string()?;
            let positions = reader.floats()?;
            let normals = reader.floats()?;
            let edge_starts = reader.floats()?;
            let edge_ends = reader.floats()?;
            if positions.len() != normals.len()
                || positions.len() % 9 != 0
                || edge_starts.len() != edge_ends.len()
                || edge_starts.len() % 3 != 0
            {
                return Err(format!("preview packet body {id} has mismatched buffers"));
            }
            bodies.push(CadBodyMesh {
                id,
                name,
                positions,
                normals,
                edge_starts: Some(edge_starts),
                edge_ends: Some(edge_ends),
            });
        }
        if reader.at != bytes.len() {
            return Err("trailing bytes after preview packet".into());
        }
        Ok(bodies)
    }

    #[cfg(test)]
    mod tests {
        use super::super::encode;
        use super::decode;
        use boardstudio_body_preview::PreviewMesh;

        #[test]
        fn bspv_v1_pads_utf8_and_carries_explicit_empty_edges() {
            // Independent wire fixture: é (2 bytes), 底 (3 bytes), one triangle, no edges.
            #[rustfmt::skip]
            let wire = &[
                b'B', b'S', b'P', b'V', 1,0,0,0, 1,0,0,0,
                2,0,0,0, 0xc3,0xa9,0,0, 3,0,0,0, 0xe5,0xba,0x95,0,
                9,0,0,0, 0,0,0,0,    0,0,0,0,    0,0,0,0,
                         0,0,128,63, 0,0,0,0,    0,0,0,0,
                         0,0,0,0,    0,0,128,63, 0,0,0,0,
                9,0,0,0, 0,0,0,0,    0,0,0,0,    0,0,128,63,
                         0,0,0,0,    0,0,0,0,    0,0,128,63,
                         0,0,0,0,    0,0,0,0,    0,0,128,63,
                0,0,0,0, 0,0,0,0,
            ];
            let mesh = PreviewMesh {
                id: "é".into(),
                positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
                normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.],
                ..Default::default()
            };
            assert_eq!(encode([("底", &mesh)]), wire);
            let bodies = decode(wire).unwrap();
            let body = &bodies[0];
            assert_eq!((body.id.as_str(), body.name.as_str()), ("é", "底"));
            assert_eq!(&*body.positions, mesh.positions);
            assert_eq!(&*body.normals, mesh.normals);
            let json = serde_json::to_value(body).unwrap();
            for key in ["edgeStarts", "edgeEnds"] {
                assert_eq!(json[key], serde_json::json!([]));
            }
            for end in 0..wire.len() {
                assert!(decode(&wire[..end]).is_err(), "truncated at {end}");
            }
            let mut trailing = *wire;
            trailing[8] = 0; // No bodies declared, one body left over.
            assert!(decode(&trailing).is_err());
            // Version, body count, ID length, UTF-8, name length and position count.
            for offset in [4, 8, 12, 16, 20, 28] {
                let mut invalid = *wire;
                invalid[offset..offset + 4].fill(0xff);
                assert!(decode(&invalid).is_err(), "offset {offset}");
            }
            // Supply all declared floats so only the buffer shapes are invalid.
            for counts in [[9, 0, 0, 0], [3, 3, 0, 0], [0, 0, 3, 0], [0, 0, 1, 1]] {
                let mut invalid = wire[..28].to_vec();
                for count in counts {
                    invalid.extend([count, 0, 0, 0]);
                    invalid.resize(invalid.len() + usize::from(count) * 4, 0);
                }
                assert!(decode(&invalid).is_err(), "{counts:?}");
            }
        }

        #[test]
        fn round_trips_bodies_and_rejects_corruption() {
            let mesh = PreviewMesh {
                id: "bottom".into(),
                positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.5],
                normals: vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
                edge_starts: vec![0.0, 0.0, 0.0],
                edge_ends: vec![1.0, 0.0, 0.0],
            };
            let empty = PreviewMesh {
                id: "pcb-x".into(),
                ..PreviewMesh::default()
            };
            let bytes = encode([("Bottom case", &mesh), ("", &empty)]);
            assert_eq!(bytes.len() % 4, 0);
            let bodies = decode(&bytes).expect("decode");
            assert_eq!(bodies.len(), 2);
            assert_eq!(bodies[0].id, "bottom");
            assert_eq!(bodies[0].name, "Bottom case");
            assert_eq!(&*bodies[0].positions, &mesh.positions[..]);
            assert_eq!(&*bodies[0].normals, &mesh.normals[..]);
            assert_eq!(
                bodies[0].edge_starts.as_deref(),
                Some(&mesh.edge_starts[..])
            );
            assert_eq!(bodies[0].edge_ends.as_deref(), Some(&mesh.edge_ends[..]));
            assert_eq!(bodies[1].id, "pcb-x");
            assert!(bodies[1].positions.is_empty());

            assert!(decode(&bytes[..bytes.len() - 4]).is_err());
            let mut wrong = bytes.clone();
            wrong[0] = b'X';
            assert!(decode(&wrong).is_err());
            let mut trailing = bytes;
            trailing.extend_from_slice(&[0; 4]);
            assert!(decode(&trailing).is_err());
        }
    }
}

use boardstudio_model::model::{Contour, PcbModel, PcbPreview, Vec2};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

const TAG: &[u8; 4] = b"BSP1";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata<'a> {
    revision: u64,
    thickness: f64,
    contours: Cow<'a, [Contour]>,
    models: Cow<'a, [PcbModel]>,
    diagnostics: Cow<'a, [String]>,
}

/// The first prebuilt-board reply carries its drill rings as little-endian
/// f64 pairs, preserving every coordinate bit. Counts are u32. The remaining
/// metadata follows as JSON. The prebuilt mesh follows in a separate reply.
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub(super) fn encode_preview_metadata(preview: &PcbPreview) -> Result<Vec<u8>, String> {
    fn write_count(bytes: &mut Vec<u8>, count: usize) -> Result<(), String> {
        let count = u32::try_from(count).map_err(|error| error.to_string())?;
        bytes.extend_from_slice(&count.to_le_bytes());
        Ok(())
    }

    let mut bytes = TAG.to_vec();
    write_count(&mut bytes, preview.holes.len())?;
    for hole in &preview.holes {
        write_count(&mut bytes, hole.len())?;
        for point in hole {
            bytes.extend_from_slice(&point.x.to_le_bytes());
            bytes.extend_from_slice(&point.y.to_le_bytes());
        }
    }
    let metadata = Metadata {
        revision: preview.revision,
        thickness: preview.thickness,
        contours: Cow::Borrowed(&preview.contours),
        models: Cow::Borrowed(&preview.models),
        diagnostics: Cow::Borrowed(&preview.diagnostics),
    };
    serde_json::to_writer(&mut bytes, &metadata).map_err(|error| error.to_string())?;
    Ok(bytes)
}

pub fn decode_preview_metadata(bytes: &[u8]) -> Result<PcbPreview, String> {
    fn read_count(bytes: &mut &[u8]) -> Result<usize, String> {
        let (count, rest) = bytes
            .split_first_chunk()
            .ok_or("Truncated PCB preview hole count")?;
        *bytes = rest;
        Ok(u32::from_le_bytes(*count) as usize)
    }

    let mut bytes = bytes
        .strip_prefix(TAG)
        .ok_or("Invalid PCB preview metadata tag")?;
    let hole_count = read_count(&mut bytes)?;
    if hole_count > bytes.len() / size_of::<u32>() {
        return Err("Invalid PCB preview hole count".into());
    }
    let mut holes = Vec::new();
    holes
        .try_reserve_exact(hole_count)
        .map_err(|_| "PCB preview hole count exceeds memory limit".to_owned())?;
    for _ in 0..hole_count {
        let count = read_count(&mut bytes)?;
        const POINT_BYTES: usize = 2 * size_of::<f64>();
        if count > bytes.len() / POINT_BYTES {
            return Err("Truncated PCB preview hole coordinates".into());
        }
        let (points, rest) = bytes.split_at(count * POINT_BYTES);
        bytes = rest;
        let mut ring = Vec::new();
        ring.try_reserve_exact(count)
            .map_err(|_| "PCB preview hole point count exceeds memory limit".to_owned())?;
        for point in points.as_chunks::<POINT_BYTES>().0 {
            let (coordinates, _) = point.as_chunks::<{ size_of::<f64>() }>();
            let x = f64::from_le_bytes(coordinates[0]);
            let y = f64::from_le_bytes(coordinates[1]);
            if !x.is_finite() || !y.is_finite() {
                return Err("Non-finite PCB preview hole coordinate".into());
            }
            ring.push(Vec2 { x, y });
        }
        holes.push(ring);
    }
    let metadata: Metadata<'_> =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    Ok(PcbPreview {
        revision: metadata.revision,
        thickness: metadata.thickness,
        contours: metadata.contours.into_owned(),
        surfaces: Vec::new(),
        holes,
        models: metadata.models.into_owned(),
        diagnostics: metadata.diagnostics.into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drill_points_keep_their_bits_and_incomplete_frames_fail() {
        let preview = PcbPreview {
            revision: u64::MAX,
            thickness: 1.6,
            contours: Vec::new(),
            surfaces: Vec::new(),
            holes: vec![
                Vec::new(),
                vec![Vec2 {
                    x: -0.0,
                    y: f64::from_bits(1),
                }],
                vec![Vec2 {
                    x: 3.0_f64.next_up(),
                    y: -19.05,
                }],
            ],
            models: Vec::new(),
            diagnostics: vec!["Via α".into()],
        };
        let frame = encode_preview_metadata(&preview).unwrap();
        let decoded = decode_preview_metadata(&frame).unwrap();
        assert_eq!(preview, decoded);
        for (before, after) in preview
            .holes
            .iter()
            .flatten()
            .zip(decoded.holes.iter().flatten())
        {
            assert_eq!(before.x.to_bits(), after.x.to_bits());
            assert_eq!(before.y.to_bits(), after.y.to_bits());
        }
        for end in 0..frame.len() {
            assert!(decode_preview_metadata(&frame[..end]).is_err(), "{end}");
        }
        let mut invalid_count = frame;
        invalid_count[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_preview_metadata(&invalid_count).is_err());

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut non_finite = preview.clone();
            non_finite.holes[1][0].x = bad;
            let frame = encode_preview_metadata(&non_finite).unwrap();
            assert!(
                decode_preview_metadata(&frame).is_err(),
                "non-finite hole coordinate {bad:?} must be rejected"
            );
        }
    }
}

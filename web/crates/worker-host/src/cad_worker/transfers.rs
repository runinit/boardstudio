use super::types::{MAX_COLLISION_BYTES, js_message};
use crate::cad_jobs::{CadCollisionMeshPair, CadOperation, validate_collision_mesh_pair};
use js_sys::{Array, Float32Array, Float64Array, Reflect, Uint8Array, Uint32Array};
use wasm_bindgen::{JsCast, JsValue};

pub(super) fn decode_query_buffers(data: &JsValue) -> Result<CadCollisionMeshPair, String> {
    let mut buffers = Vec::new();
    let mut bytes = 0_usize;
    for (name, width) in [
        ("leftPositions", 8),
        ("leftTags", 4),
        ("rightPositions", 8),
        ("rightTags", 4),
    ] {
        let value = Reflect::get(data, &name.into()).map_err(js_message)?;
        let buffer = value
            .dyn_into::<js_sys::ArrayBuffer>()
            .map_err(|_| format!("{name} requires an owned ArrayBuffer"))?;
        let length = buffer.byte_length() as usize;
        if length == 0 || !length.is_multiple_of(width) {
            return Err(format!("{name} is detached, empty or misaligned"));
        }
        bytes = bytes.saturating_add(length);
        buffers.push(buffer);
    }
    if bytes > MAX_COLLISION_BYTES {
        return Err("collision pair exceeds 64 MiB".into());
    }
    let meshes = CadCollisionMeshPair {
        left_positions_mm_f64: Float64Array::new(&buffers[0]).to_vec(),
        left_triangle_face_occurrence_indices: Uint32Array::new(&buffers[1]).to_vec(),
        right_positions_mm_f64: Float64Array::new(&buffers[2]).to_vec(),
        right_triangle_face_occurrence_indices: Uint32Array::new(&buffers[3]).to_vec(),
    };
    validate_collision_mesh_pair(&meshes)?;
    Ok(meshes)
}

pub fn result_transfers(operation: &CadOperation, result: &JsValue) -> Result<Array, JsValue> {
    let transfers = Array::new();
    match operation {
        CadOperation::AnalyzeGeneratedBody => {
            let analysis = Reflect::get(result, &"generatedAnalysis".into())?;
            for field in ["surfacePositionsMmF64", "triangleFaceOccurrenceIndices"] {
                add_buffer_transfer(&transfers, &Reflect::get(&analysis, &field.into())?)?;
            }
        }
        CadOperation::Preview | CadOperation::PrintKeycaps => {
            let bodies = Array::from(&Reflect::get(result, &"bodies".into())?);
            for body in bodies.iter() {
                add_mesh_transfers(&transfers, &body)?;
            }
        }
        CadOperation::Exact => {
            add_buffer_transfer(&transfers, &Reflect::get(result, &"step".into())?)?;
            add_mesh_transfers(&transfers, &Reflect::get(result, &"mesh".into())?)?;
            let bodies = Array::from(&Reflect::get(result, &"bodies".into())?);
            for body in bodies.iter() {
                add_mesh_transfers(&transfers, &body)?;
            }
        }
        CadOperation::ExportStep => {
            add_buffer_transfer(&transfers, &Reflect::get(result, &"step".into())?)?
        }
        CadOperation::ExportStl => {
            let stl = Reflect::get(result, &"stl".into())?;
            let array = stl
                .dyn_ref::<Uint8Array>()
                .ok_or_else(|| JsValue::from_str("CAD STL export requires Uint8Array"))?;
            transfers.push(&array.buffer());
        }
        CadOperation::ReadStep => {
            add_mesh_transfers(&transfers, &Reflect::get(result, &"mesh".into())?)?;
            let vendor_step = Reflect::get(result, &"vendorStep".into())?;
            if !vendor_step.is_null() && !vendor_step.is_undefined() {
                for field in [
                    "surfacePositionsMmF64",
                    "triangleFaceOccurrenceIndices",
                    "lineSegmentsMmF64",
                    "lineRenderPositions",
                    "segmentLineOccurrenceIndices",
                ] {
                    let value = Reflect::get(&vendor_step, &field.into())?;
                    add_buffer_transfer(&transfers, &value)?;
                }
                let occurrences = Reflect::get(&vendor_step, &"lineOccurrences".into())?;
                if Array::is_array(&occurrences) {
                    for item in Array::from(&occurrences).iter() {
                        let placement = Reflect::get(&item, &"placementF64".into())?;
                        add_buffer_transfer(&transfers, &placement)?;
                    }
                }
            }
        }
        CadOperation::CollisionQuery => {}
    }
    Ok(transfers)
}

fn add_mesh_transfers(transfers: &Array, mesh: &JsValue) -> Result<(), JsValue> {
    for field in ["positions", "normals"] {
        let value = Reflect::get(mesh, &field.into())?;
        add_buffer_transfer(transfers, &value)?;
    }
    // Precomputed edges travel with exact bodies; keycaps and vendor STEP
    // omit them, which skips silently.
    for field in ["edgeStarts", "edgeEnds"] {
        let value = Reflect::get(mesh, &field.into())?;
        if value.is_undefined() || value.is_null() {
            continue;
        }
        add_buffer_transfer(transfers, &value)?;
    }
    Ok(())
}

fn add_buffer_transfer(transfers: &Array, value: &JsValue) -> Result<(), JsValue> {
    let buffer = if value.is_instance_of::<Uint8Array>() {
        value.unchecked_ref::<Uint8Array>().buffer()
    } else if value.is_instance_of::<Float64Array>() {
        value.unchecked_ref::<Float64Array>().buffer()
    } else if value.is_instance_of::<Uint32Array>() {
        value.unchecked_ref::<Uint32Array>().buffer()
    } else if value.is_instance_of::<Float32Array>() {
        value.unchecked_ref::<Float32Array>().buffer()
    } else {
        return Err(JsValue::from_str(
            "CAD result transfer requires a typed array",
        ));
    };
    transfers.push(&buffer);
    Ok(())
}

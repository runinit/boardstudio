use super::*;

pub(super) fn parse_assembly_roles(
    raw: &std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, render::AssemblyClass> {
    raw.iter()
        .filter_map(|(id, role)| {
            render::AssemblyClass::parse(role).map(|class| (id.clone(), class))
        })
        .collect()
}

pub(super) fn parse_half_transform(matrix: Option<&[f32]>) -> Result<Mat4, JsValue> {
    let Some(values) = matrix.filter(|values| !values.is_empty()) else {
        return Ok(Mat4::identity());
    };
    if values.len() != 16 || values.iter().any(|v| !v.is_finite()) {
        return Err(JsValue::from_str(
            "Half transform must be 16 finite floats in column-major order",
        ));
    }
    let mat = Mat4::from_cols(
        Vec4::new(values[0], values[1], values[2], values[3]),
        Vec4::new(values[4], values[5], values[6], values[7]),
        Vec4::new(values[8], values[9], values[10], values[11]),
        Vec4::new(values[12], values[13], values[14], values[15]),
    );
    if mat.determinant().abs() < 1e-6 {
        return Err(JsValue::from_str(
            "Half transform matrix must be invertible",
        ));
    }
    Ok(mat)
}

fn flip_tri_slice<T>(slice: &mut [T]) {
    for tri in slice.as_chunks_mut::<3>().0 {
        tri.swap(1, 2);
    }
}

fn flip_cpu_mesh_winding(mesh: &mut CpuMesh) {
    match &mut mesh.indices {
        Indices::U8(indices) => flip_tri_slice(indices),
        Indices::U16(indices) => flip_tri_slice(indices),
        Indices::U32(indices) => flip_tri_slice(indices),
        Indices::None => {
            if let Positions::F32(positions) = &mut mesh.positions {
                flip_tri_slice(positions);
            }
            if let Some(normals) = &mut mesh.normals {
                flip_tri_slice(normals);
            }
            if let Some(colors) = &mut mesh.colors {
                flip_tri_slice(colors);
            }
        }
    }
}

fn flip_raw_mesh_winding(raw: &mut scene::RawBoardMesh) {
    if let Some(indices) = &mut raw.indices {
        flip_tri_slice(indices);
    } else {
        flip_tri_slice(&mut raw.positions);
        flip_tri_slice(&mut raw.normals);
        if let Some(colors) = &mut raw.colors {
            flip_tri_slice(colors);
        }
    }
}

pub(super) fn build_scene_with_halves(
    mut input: SceneInput,
) -> Result<
    (
        BuiltScene,
        std::collections::HashMap<String, render::AssemblyClass>,
    ),
    JsValue,
> {
    let mut roles = parse_assembly_roles(&input.assembly_roles);
    let halves = std::mem::take(&mut input.halves);
    let revision = input.revision;
    let theme = input.theme.clone();
    let board_style = input.board_style.clone();
    let mut primary = build_scene(input)?;
    for mut half in halves {
        if half.half_id.trim().is_empty() {
            return Err(JsValue::from_str(
                "Companion half requires a non-empty halfId",
            ));
        }
        let half_id = half.half_id.clone();
        let half_transform = parse_half_transform(half.transform.as_deref())?;
        let flip_winding = half_transform.determinant() < 0.0;
        let half_roles = parse_assembly_roles(&half.assembly_roles);
        for (raw_id, class) in half_roles {
            roles.insert(render::half_object_id(&half_id, &raw_id), class);
        }
        if half.theme.is_empty() {
            half.theme = theme.clone();
        }
        if half.board_style.is_empty() {
            half.board_style = board_style.clone();
        }
        half.revision = revision;
        half.halves = Vec::new();
        let mut companion = build_scene(half)?;
        let half_group = format!("half:{half_id}");
        for mut obj in companion.objects {
            let raw_id = obj.id.clone();
            let scoped_id = render::half_object_id(&half_id, &raw_id);
            for group in &mut obj.groups {
                if *group == raw_id {
                    *group = scoped_id.clone();
                }
            }
            for extra in [half_group.as_str(), "__companion_half__"] {
                if !obj.groups.iter().any(|g| g == extra) {
                    obj.groups.push(extra.to_owned());
                }
            }
            obj.id = scoped_id;
            obj.base_transform = half_transform * obj.base_transform;
            if flip_winding {
                flip_cpu_mesh_winding(Rc::make_mut(&mut obj.mesh));
                if let Some(raw) = &mut obj.raw_mesh {
                    flip_raw_mesh_winding(Rc::make_mut(raw));
                }
                // Detach shared template reference so batching and standalone upload
                // use the flipped `obj.mesh` rather than the unmirrored template.
                obj.template = None;
            }
            primary.objects.push(obj);
        }
        if primary.legend_decals.is_none() {
            primary.legend_decals = companion.legend_decals.take();
        }
        if primary.legend_atlas.is_none() {
            primary.legend_atlas = companion.legend_atlas.take();
        }
    }
    Ok((primary, roles))
}

impl Renderer {
    pub(super) fn submit_scene(
        &mut self,
        value: JsValue,
        retain_models: bool,
    ) -> Result<bool, JsValue> {
        let _span = PerfSpan::new("bs:set_scene");
        let input: SceneInput = {
            let _span = PerfSpan::new("bs:set_scene_deserialize");
            serde_wasm_bindgen::from_value(value)
                .map_err(|error| JsValue::from_str(&format!("Invalid 3D scene: {error}")))?
        };
        if is_stale_scene_revision(self.scene.revision, input.revision) {
            return Ok(false);
        }
        let requested = input.models.iter().filter(|model| model.retain).count();
        if !retain_models && requested != 0 {
            return Ok(false);
        }
        let (scene, assembly_roles) = {
            let _span = PerfSpan::new("bs:build_scene");
            build_scene_with_halves(input)?
        };
        if requested != 0
            && scene
                .objects
                .iter()
                .filter(|item| item.retain_model)
                .count()
                != requested
        {
            return Ok(false);
        }
        self.scene.assembly_roles = assembly_roles;
        let _span = PerfSpan::new("bs:accept_scene");
        self.accept_scene(scene)
    }

    pub(super) fn patch_bodies_impl(&mut self, value: JsValue) -> Result<bool, JsValue> {
        let _span = PerfSpan::new("bs:patch_bodies");
        let input: BodyPatchInput = serde_wasm_bindgen::from_value(value)
            .map_err(|error| JsValue::from_str(&format!("Invalid 3D body patch: {error}")))?;
        if is_stale_scene_revision(self.scene.revision, input.revision) {
            return Ok(false);
        }
        self.accept_body_patch(input)
    }
}

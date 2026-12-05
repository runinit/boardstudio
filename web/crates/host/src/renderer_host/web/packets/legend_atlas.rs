use crate::renderer_host::{LegendDecal, parse_css_color};
use js_sys::{Array, Float32Array, Object, Promise, Reflect, Uint32Array};
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r##"
const legendFont = '600 52px "Inter Variable", Inter, system-ui, sans-serif';
let legendFontLoaded = false;
let cachedAtlasKey = "";
let cachedAtlas = null;

// The shell mounts workbench-base.css after the page module starts. Start
// loading the same bundled face here so a cold 3D mount can await it in
// parallel with the renderer module and rasterize with Inter on first frame.
const legendFontPromise = (() => {
    if (!(globalThis.document?.fonts && typeof FontFace === "function")) {
        return Promise.resolve();
    }
    const url = new URL("assets/fonts/inter-latin-variable.woff2", document.baseURI);
    const face = new FontFace("Inter Variable", `url("${url.href}")`, { weight: "100 900" });
    document.fonts.add(face);
    const load = face.load().then(
        () => {
            legendFontLoaded = true;
            cachedAtlasKey = "";
            cachedAtlas = null;
        },
        () => {
            document.fonts.delete(face);
        },
    );
    const timeout = new Promise(resolve => setTimeout(resolve, 150));
    return Promise.race([load, timeout]);
})();

export function bsLegendFontReady() {
    return legendFontPromise;
}

export function bsRasterizeLegendAtlas(labels) {
    const key = `${legendFontLoaded ? "1" : "0"}\u0000${labels.join("\u0000")}`;
    if (cachedAtlas && cachedAtlasKey === key) {
        return cachedAtlas;
    }
    const powerOfTwo = n => 2 ** Math.ceil(Math.log2(n));
    // WebGL2 guarantees at least 2048 in each dimension. Keep 64px cells
    // through 1024 distinct labels and reduce the cell size on larger boards.
    const size = powerOfTwo(Math.ceil(Math.sqrt(labels.length)));
    const cell = Math.min(64, 2048 / size);
    const width = size * cell;
    const height = powerOfTwo(Math.ceil(labels.length / size)) * cell;
    const canvas = typeof OffscreenCanvas === "function"
        ? new OffscreenCanvas(width, height)
        : Object.assign(document.createElement("canvas"), { width, height });
    // Force software 2D rasterization so `getImageData` stays a fast CPU copy
    // instead of stalling the GPU pipeline (~20-30 ms) on every cold 3D mount.
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) throw new Error("Keycap legend atlas requires a 2D canvas context");
    ctx.font = legendFont;
    ctx.fillStyle = "#fff";
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    for (let i = 0; i < labels.length; i++) {
        const label = labels[i];
        const m = ctx.measureText(label);
        const inkWidth = m.actualBoundingBoxLeft + m.actualBoundingBoxRight;
        const inkHeight = m.actualBoundingBoxAscent + m.actualBoundingBoxDescent;
        if (!(inkWidth > 0 && inkHeight > 0)) continue;
        // Leave transparent gutters even after bilinear filtering. Scale the
        // measured ink about its own centre, including bearings and descenders.
        const padding = Math.max(1, cell / 12);
        const scale = Math.min(cell / 64, (cell - 2 * padding) / inkWidth, cell * 0.58 / inkHeight);
        const x = (i % size + 0.5) * cell;
        const y = (Math.floor(i / size) + 0.5) * cell;
        ctx.save();
        ctx.translate(x, y);
        ctx.scale(scale, scale);
        ctx.fillText(label, (m.actualBoundingBoxLeft - m.actualBoundingBoxRight) / 2,
            (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
        ctx.restore();
    }
    const rgba = ctx.getImageData(0, 0, width, height).data;
    const atlas = { width, height, cell, pixels: new Uint8Array(rgba.buffer) };
    cachedAtlasKey = key;
    cachedAtlas = atlas;
    return atlas;
}
"##)]
extern "C" {
    #[wasm_bindgen(js_name = bsLegendFontReady)]
    pub(in super::super) fn font_ready() -> Promise;

    #[wasm_bindgen(catch, js_name = bsRasterizeLegendAtlas)]
    fn rasterize(labels: &Array) -> Result<Object, JsValue>;
}

/// Attach one atlas and one indexed batch. An empty replacement clears the
/// batch on patch, while a patch without the field retains the current atlas.
pub(super) fn attach(packet: &Object, legends: &[LegendDecal]) -> Result<(), JsValue> {
    if legends.is_empty() {
        Reflect::set(packet, &"legendDecals".into(), &Object::new())?;
        return Ok(());
    }
    let labels = Array::new();
    let mut cells = HashMap::new();
    for decal in legends {
        cells.entry(decal.text.as_str()).or_insert_with(|| {
            let cell = labels.length();
            labels.push(&decal.text.as_str().into());
            cell
        });
    }
    let atlas = rasterize(&labels)?;
    let number = |key: &str| -> Result<f32, JsValue> {
        Reflect::get(&atlas, &key.into())?
            .as_f64()
            .map(|value| value as f32)
            .ok_or_else(|| JsValue::from_str("Invalid keycap legend atlas dimensions"))
    };
    let (width, height, cell) = (number("width")?, number("height")?, number("cell")?);
    let columns = (width / cell) as u32;
    let owners = Array::new();
    let vertex_count = legends.iter().map(|decal| decal.positions.len()).sum();
    let mut positions = Vec::with_capacity(vertex_count);
    let mut uvs = Vec::with_capacity(vertex_count);
    let mut colors = Vec::with_capacity(vertex_count);
    let mut indices = Vec::new();
    for decal in legends {
        let origin = cells[decal.text.as_str()];
        let x = (origin % columns) as f32 * cell / width;
        let y = (origin / columns) as f32 * cell / height;
        let color = parse_css_color(&decal.color).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let start = positions.len() as u32;
        positions.extend_from_slice(&decal.positions);
        // Local UVs may run beyond the cell on the procedural roof grid. The
        // shader clips before looking up the atlas so it cannot sample neighbours.
        uvs.extend(decal.uvs.iter().map(|&[u, v]| [u, v, x, y]));
        colors.resize(positions.len(), color);
        indices.extend(decal.indices.iter().map(|index| start + index));

        let owner = Object::new();
        Reflect::set(&owner, &"id".into(), &decal.owner_id.as_str().into())?;
        Reflect::set(
            &owner,
            &"vertexCount".into(),
            &(decal.positions.len() as f64).into(),
        )?;
        owners.push(&owner);
    }
    let decals = Object::new();
    for (key, value) in [
        (
            "positions",
            Float32Array::from(positions.as_flattened()).into(),
        ),
        ("uvs", Float32Array::from(uvs.as_flattened()).into()),
        ("colors", Float32Array::from(colors.as_flattened()).into()),
        ("indices", Uint32Array::from(indices.as_slice()).into()),
        ("owners", owners.into()),
    ] {
        Reflect::set(&decals, &key.into(), &value)?;
    }
    Reflect::set(packet, &"legendAtlas".into(), &atlas)?;
    Reflect::set(packet, &"legendDecals".into(), &decals)?;
    Ok(())
}

// Run with node --test after building the web-target CAD wasm package.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import init, { export_stl_body } from '../pkg/boardstudio_cad_wasm.js';

test('export_stl_body returns typed bytes and a verification report', async () => {
    const read = (path) => readFile(new URL(path, import.meta.url));
    await init({ module_or_path: await read('../pkg/boardstudio_cad_wasm_bg.wasm') });
    const input = JSON.parse(await read('../../core/tests/fixtures/layered/pcb-simple.json'));
    const { stl, report } = export_stl_body(input);
    assert.ok(stl instanceof Uint8Array);
    const count = new DataView(stl.buffer, stl.byteOffset, stl.byteLength).getUint32(80, true);
    assert.equal(stl.length, 84 + 50 * count);
    assert.equal(count, report.triangles);
    assert.equal(report.deflection_mm, 0.01);
    assert.equal(report.watertight_f32, true);
    assert.equal(report.manifold_f32, true);
    assert.ok(report.volume_cm3 > 0);

    const fine = export_stl_body(input, { deflection_mm: 0.005, angular_rad: 0.044 });
    assert.ok(fine.report.triangles > count);
    assert.equal(fine.report.deflection_mm, 0.005);
    assert.throws(() => export_stl_body(input, { deflection_mm: 0.01 }));
    assert.throws(() => export_stl_body(input, { deflection_mm: 0.01, angular_rad: 0 }));
});

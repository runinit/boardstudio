// Thin WASM-boundary smoke for STEP import: bytes in, typed arrays out.
// Native tests own the geometry proofs; this suite only checks the provider wire.
import { assert, readBytes, toBytes, sha256Hex, runCases } from './provider-support.mjs';

export async function run(cad, memory) {
  async function imported(bytes, options = {}) {
    const input = toBytes(bytes);
    const backing = new Uint8Array(input.length + 14).fill(0xa5);
    backing.set(input, 7);
    const source = new Uint8Array(backing.buffer, 7, input.length);
    const original = new Uint8Array(backing);
    const digest = await sha256Hex(source);
    let result;
    try {
      result = cad.read_step_model(source, { sourceSha256: digest, ...options });
    } finally {
      assert.deepEqual(backing, original, 'caller bytes stay immutable, including refusal');
    }
    const asset = result.vendorStep;
    assert.equal(asset.sourceSha256, digest);
    assert(asset.surfacePositionsMmF64 instanceof Float64Array);
    assert(asset.triangleFaceOccurrenceIndices instanceof Uint32Array);
    assert(result.mesh.positions instanceof Float32Array);
    assert(result.mesh.normals instanceof Float32Array);
    assert.equal(asset.surfacePositionsMmF64.length, asset.triangleFaceOccurrenceIndices.length * 9);
    assert.equal(result.mesh.positions.length, asset.surfacePositionsMmF64.length);
    assert.equal(result.mesh.normals.length, result.mesh.positions.length);
    const used = new Set(asset.triangleFaceOccurrenceIndices);
    for (let i = 0; i < asset.faceOccurrences.length; i++) assert(used.has(i));
    for (const tag of used) assert(tag < asset.faceOccurrences.length);
    for (let i = 0; i < asset.surfacePositionsMmF64.length; i++) {
      assert(Number.isFinite(asset.surfacePositionsMmF64[i]));
      assert.equal(result.mesh.positions[i], Math.fround(asset.surfacePositionsMmF64[i]));
    }
    return result;
  }
  const free = result => result.vendorStep.analysisHandle.free();

  return await runCases('step-zero-repair', [['main', async () => {
    // Integer cuboid: exact bounds, complete faces, zero repair.
    const box = await imported(await readBytes('cad/core/tests/fixtures/zero-repair-cuboid-mm.step'));
    assert.deepEqual(box.bounds, { min: [0, 0, 0], max: [2, 4, 8] });
    assert.equal(box.vendorStep.sourceFaces.length, 6);
    assert.equal(box.vendorStep.faceOccurrences.length, 6);
    assert.equal(box.vendorStep.accuracy.maxRepairDisplacementMm, 0);
    assert.equal(box.vendorStep.accuracy.analysisErrorBoundMm, null);
    free(box);

    // Two occurrences share one definition across the wire.
    const assembly = await imported(await readBytes('cad/core/tests/fixtures/two-occurrences-mm.step'));
    assert.deepEqual(assembly.bounds, { min: [-5, 7, 11], max: [10, 22, 34] });
    assert.equal(assembly.vendorStep.sourceFaces.length, 4);
    assert.equal(assembly.vendorStep.faceOccurrences.length, 8);
    assert.equal(new Set(assembly.vendorStep.faceOccurrences.map(face => face.solidOccurrenceIndex)).size, 2);
    free(assembly);

    // One refusal and its budgeted admission cross the boundary as strings.
    const finite = await readBytes('cad/core/tests/fixtures/repair-finite-domain.step');
    await assert.rejects(() => imported(finite), error =>
      typeof error === 'string' && error.includes('support incidence exceeds'));
    const admitted = await imported(finite, { previewRepairBudgetMm: 0.03125 });
    assert.deepEqual(admitted.bounds, { min: [0, 0, 0], max: [2, 3, 4] });
    assert.equal(admitted.vendorStep.sourceFaces.length, 4);
    assert.equal(admitted.vendorStep.accuracy.selectedRepairBudgetMm, 0.03125);
    assert.equal(admitted.vendorStep.accuracy.maxRepairDisplacementMm, null);
    free(admitted);
    console.log('PASS STEP provider wire: cuboid, occurrences, refusal/admission, immutable bytes');
  }]]);
}

// Actual packaged provider, exercised in an isolated browser page.
import { assert, readBytes, readText, runCases } from './provider-support.mjs';

export async function run(cad) {
return runCases('collision-analysis', [['main', async () => {
const contract = JSON.parse(await readText('cad/wasm/tests/fixtures/generated-analysis-contract.json'));
const fieldSet = value => Object.keys(value).sort();
const isU32 = value => Number.isInteger(value) && value >= 0 && value <= 0xffffffff;
function checkContract(payload, deflectionMm) {
  const example = contract.directPayload;
  const qualified = payload.analysisHandle instanceof cad.AnalysisHandle;
  assert.deepEqual(fieldSet(payload), qualified ? [...contract.qualificationV2.activation.directGeneratedRecipe.expectedProviderKeys].sort() : fieldSet(example), 'backend owns only the direct payload fields');
  assert.equal(payload.bodyId, contract.preparedBody.body.id);
  assert.equal(payload.revision, contract.preparedBody.revision);
  assert(payload.surfacePositionsMmF64 instanceof Float64Array);
  assert(payload.triangleFaceOccurrenceIndices instanceof Uint32Array);
  assert(payload.surfacePositionsMmF64.length > 0);
  assert.equal(payload.surfacePositionsMmF64.length, payload.triangleFaceOccurrenceIndices.length * 9);
  assert.equal(payload.analysisErrorBoundMm, payload.sourceQualification?.state === 'bounded' ? payload.sourceQualification.totalBoundMm : null, 'only the sealed source proof supplies the bound');
  assert.equal(payload.deflectionMm, deflectionMm);
  assert.equal(typeof payload.meshClosedOriented, typeof example.meshClosedOriented);
  assert.equal(payload.meshClosedOriented, example.meshClosedOriented);
  assert(Array.isArray(payload.sourceFaces) && payload.sourceFaces.length > 0);
  assert(Array.isArray(payload.faceOccurrences) && payload.faceOccurrences.length > 0);
  const bounds = {min: [Infinity, Infinity, Infinity], max: [-Infinity, -Infinity, -Infinity]};
  payload.surfacePositionsMmF64.forEach((value, index) => {
    assert(Number.isFinite(value));
    bounds.min[index % 3] = Math.min(bounds.min[index % 3], value === 0 ? 0 : value);
    bounds.max[index % 3] = Math.max(bounds.max[index % 3], value === 0 ? 0 : value);
  });
  assert.deepEqual(bounds, contract.expectedBoundsMm);
  for (const face of payload.sourceFaces) {
    assert.deepEqual(fieldSet(face), fieldSet(example.sourceFaces[0]));
    assert([face.solidIndex, face.shellIndex, face.faceIndex].every(isU32));
    assert.equal(typeof face.supportKind, 'string');
    assert(face.supportKind.trim().length > 0);
  }
  const referencedFaces = new Set();
  const referencedOccurrences = new Set(payload.triangleFaceOccurrenceIndices);
  payload.faceOccurrences.forEach((occurrence, index) => {
    assert.deepEqual(fieldSet(occurrence), fieldSet(example.faceOccurrences[0]));
    assert(isU32(occurrence.sourceFaceIndex) && occurrence.sourceFaceIndex < payload.sourceFaces.length);
    assert(isU32(occurrence.solidOccurrenceIndex));
    assert.equal(occurrence.solidOccurrenceIndex, payload.sourceFaces[occurrence.sourceFaceIndex].solidIndex);
    assert(referencedOccurrences.has(index), 'every retained face occurrence has triangles');
    referencedFaces.add(occurrence.sourceFaceIndex);
  });
  assert.equal(referencedFaces.size, payload.sourceFaces.length);
  assert([...referencedOccurrences].every(index => index < payload.faceOccurrences.length));
  if (qualified) payload.analysisHandle.free();
}
// The same JSON example is consumed by Host; arrays are transport syntax only.
checkContract({...contract.directPayload,
  surfacePositionsMmF64: new Float64Array(contract.directPayload.surfacePositionsMmF64),
  triangleFaceOccurrenceIndices: new Uint32Array(contract.directPayload.triangleFaceOccurrenceIndices),
}, contract.directPayload.deflectionMm);
checkContract(cad.analyze_generated_body(contract.preparedBody, contract.options), contract.directPayload.deflectionMm);
checkContract(cad.analyze_generated_body(contract.preparedBody, contract.refinementOptions), contract.refinementOptions.targetDeflectionMm);
checkContract(cad.analyze_generated_body(contract.preparedBody, {targetDeflectionMm: null}), contract.directPayload.deflectionMm);
for (const key of ['geometryIdentity', 'sourceSha256', 'generatedAnalysis', 'vendorStep']) {
  assert.throws(() => cad.analyze_generated_body(contract.preparedBody, {[key]: contract.workerGeometryIdentityPrefix}));
}
for (const invalid of [null, undefined, [], 0, 'options', true, () => {}]) {
  assert.throws(() => cad.analyze_generated_body(contract.preparedBody, invalid));
}
const smoke = cad.analyze_generated_body(contract.preparedBody, contract.options);
const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const moved = [...identity];
moved[12] = 20000;
const operand = transform => ({modelId: 'generated', generatedGeometryIdentity: 'snapshot-1', rowTransformF64: transform});
const separated = cad.query_collision_mesh_pair(smoke.surfacePositionsMmF64, smoke.triangleFaceOccurrenceIndices,
  smoke.surfacePositionsMmF64, smoke.triangleFaceOccurrenceIndices,
  {left: operand(identity), right: operand(moved), clearanceThresholdMm: 0.5});
assert.equal(separated.kind, 'surface-separated');
for (const asset of [smoke]) asset.analysisHandle.free();
console.log('WASM shared generated-analysis contract and collision smoke passed');

}]]);
}

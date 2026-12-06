// Bake and verify the packaged provider's default preview of selected bundled STEP sources.
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const {
  mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync,
} = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { Worker, isMainThread, parentPort, workerData } = require('node:worker_threads');
const { gunzipSync, gzipSync } = require('node:zlib');
const loadProvider = require('../wasm/tests/load-provider.cjs');

const root = path.resolve(__dirname, '../..');
const binding = path.join(root, 'cad/wasm/pkg/boardstudio_cad_wasm.js');
const providers = path.join(root, 'web/target/providers');
const output = path.join(providers, 'bundled-step');
// Wave 1 covers common switches, headers and small board components.
// Wave 2 adds the deferred catalogue paths with value-dense previews:
// whole vendor-fallback component assets plus small connectors and mounts.
// The two Choc V1 sources also cover the byte-identical KiSwitch catalogue entries.
const compressedBudget = 2.75 * 1024 * 1024;
const sources = [
  // Wave 1.
  'infused-kim/3d_models/Choc_V1_Hotswap.step',
  'infused-kim/3d_models/Choc_V1_Switch.step',
  'infused-kim/3d_models/Diode_1N4148W.step',
  'infused-kim/3d_models/Molex_Ezmate_Pico_Cable_2pin.step',
  'infused-kim/3d_models/Molex_Ezmate_Pico_Socket_2pin.step',
  'infused-kim/3d_models/Molex_Ezmate_Pico_Socket_5pin.step',
  'infused-kim/3d_models/Nice_View.step',
  'infused-kim/3d_models/PinHeader_2.54mm_1x-4.step',
  'infused-kim/3d_models/PinHeader_2.54mm_1x-5.step',
  'infused-kim/3d_models/PinSocket_2.54mm_5mm_1x-4.step',
  'infused-kim/3d_models/PinSocket_2.54mm_5mm_1x-5.step',
  'infused-kim/3d_models/SMD_0805_Resistor.step',
  'infused-kim/3d_models/Switch_Power.step',
  'infused-kim/3d_models/Switch_Reset.step',
  'keebio/3d_models/PJ-320A.step',
  'kicad/3d_models/JST_PH_S2B-PH-K_1x02_P2.00mm_Horizontal.step',
  'kicad/3d_models/Panasonic_EVQPUJ_EVQPUA.step',
  'kicad/3d_models/Panasonic_EVQPUL_EVQPUC.step',
  'kicad/3d_models/PinSocket_1x05_P2.54mm_Vertical.step',
  'kicad/3d_models/PinSocket_1x12_P2.54mm_Vertical.step',
  'tsuki/3d_models/nrf52840.step',
  // Wave 2: keycaps with fallback faces, larger headers and sockets, trackpoint caps
  // and extensions, board connectors, knobs, trackball and trackpad mounts,
  // whole-case vendor assets, display housings and display-adapter glass.
  'infused-kim/3d_models/Choc_V1_Keycap_MBK_Black_1u.step',
  'infused-kim/3d_models/Choc_V1_Keycap_MBK_Red_1u.step',
  'infused-kim/3d_models/Choc_V1_Keycap_MBK_White_1u.step',
  'infused-kim/3d_models/Molex_Ezmate_Pico_Cable_5pin.step',
  'infused-kim/3d_models/PinHeader_2.54mm_2x-12.step',
  'infused-kim/3d_models/PinSocket_2.54mm_5mm_2x-12.step',
  'infused-kim/3d_models/trackpoint/TP_Cap_Green_T430.step',
  'infused-kim/3d_models/trackpoint/TP_Cap_Red_T460S.step',
  'infused-kim/3d_models/trackpoint/TP_Extension_Red_T460S_h10.5_md0.0_pcb1.6.step',
  'infused-kim/3d_models/trackpoint/TP_Extension_Red_T460S_h10.5_md0.5_pcb1.6.step',
  'infused-kim/3d_models/trackpoint/TP_Extension_Red_T460S_h10.5_md1.0_pcb1.6.step',
  'infused-kim/3d_models/trackpoint/TP_Extension_Red_T460S_h10.5_md2.0_pcb1.6.step',
  'kicad/3d_models/PinSocket_2x12_W15.24mm_Vertical.step',
  'vik/3d_models/Ariamelon-Crenshaw/PCB/Crenshaw.pretty/3d/FH12-12S-0.5SH.step',
  'vik/3d_models/Ariamelon-Crenshaw/PCB/Crenshaw.pretty/3d/FH12-30S-0.5SH.step',
  'vik/3d_models/Ariamelon-Kiwano/3DP/Knob Base.step',
  'vik/3d_models/Ariamelon-Kiwano/3DP/Trackball Mount Full.step',
  'vik/3d_models/Ariamelon-Kiwano/3DP/Trackball Mount Low Profile.step',
  'vik/3d_models/Ariamelon-Kiwano/3DP/Trackball Mount Semi.step',
  'vik/3d_models/Ariamelon-Kiwano/3DP/Trackpad Mount.step',
  'vik/3d_models/george-norton-peacock/case/peacock-low-case-v5-5deg-tilt.step',
  'vik/3d_models/george-norton-peacock/case/peacock-low-case-v5.step',
  'vik/3d_models/sadekbaroudi-fingerpunch/3d-models/display-housings/ili9341/ili9341-4inch-cover.step',
  'vik/3d_models/sadekbaroudi-fingerpunch/3d-models/display-housings/ili9341/ili9341-4inch-housing.step',
  'vik/3d_models/sadekbaroudi-vik/kicad/3dmodels/vik-connector-horizontal.stp',
  'vik/3d_models/sadekbaroudi-vik/pcb/per56-cirque-leds/pers60-cirque-leds-pcb.step',
  'vik/3d_models/zzeneg-vik-display-adapter/pcb/1.28inch-round/GC9A01.step',
  'vik/3d_models/zzeneg-vik-display-adapter/pcb/1.47inch/LCD_lcd_ips.stp',
];
// Byte-identical catalogue entries share their canonical source's sidecar.
const aliasSources = {
  'kiswitch/3d_models/SW_Hotswap_Kailh_Choc_V1.stp': 'infused-kim/3d_models/Choc_V1_Hotswap.step',
  'kiswitch/3d_models/SW_Kailh_Choc_V1.stp': 'infused-kim/3d_models/Choc_V1_Switch.step',
};
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const shaPattern = /^[a-f0-9]{64}$/;

function stagedSources() {
  const { destination, entries } = JSON.parse(readFileSync(path.join(providers, 'ergogen-models.json')));
  const models = new Map(entries.filter(entry => entry.mediaType === 'model/step')
    .map(entry => [entry.sourceRelativePath, path.basename(entry.emittedPath)]));
  const selected = new Map();
  for (const file of sources) {
    assert(models.has(file), `${file} is missing from the shipped STEP catalogue`);
    const bytes = readFileSync(path.join(destination, models.get(file)));
    selected.set(sha256(bytes), { file, bytes });
  }
  assert.equal(selected.size, sources.length, 'bundled STEP sources must not repeat source bytes');
  for (const [alias, canonical] of Object.entries(aliasSources)) {
    assert(models.has(alias), `${alias} is missing from the shipped STEP catalogue`);
    assert(sources.includes(canonical), `${alias} names an unbaked canonical source`);
    const aliasBytes = readFileSync(path.join(destination, models.get(alias)));
    const canonicalSha = [...selected.entries()]
      .find(([, source]) => source.file === canonical)?.[0];
    assert.equal(sha256(aliasBytes), canonicalSha, `${alias} is no longer byte-identical to ${canonical}`);
  }
  return selected;
}

function currentAssets(manifest, inputs, selected) {
  try {
    const previous = JSON.parse(readFileSync(manifest));
    if (previous?.inputs !== inputs || !previous.assets ||
        Object.keys(previous.assets).length !== selected.size) return;
    for (const sha of selected.keys()) {
      const digest = previous.assets[sha];
      if (typeof digest !== 'string' || !shaPattern.test(digest) ||
          sha256(readFileSync(path.join(output, `${digest}.bstep`))) !== digest) return;
    }
    return previous.assets;
  } catch (error) {
    if (error.code !== 'ENOENT' && !(error instanceof SyntaxError)) throw error;
  }
}

function withoutLease({ vendorStep, ...result }) {
  const { analysisHandle, analysisMesh, ...metadata } = vendorStep;
  // Mesh identity names the particular live handle and is allocated afresh by both entry points.
  const { meshIdentity, ...settings } = analysisMesh;
  analysisHandle.free();
  return { ...result, vendorStep: { ...metadata, analysisMesh: settings } };
}

function verify(cad, compressed, sourceSha256, { file, bytes }) {
  const payload = gunzipSync(compressed);
  const baked = withoutLease(cad.read_baked_step_model(payload, sourceSha256));
  const live = withoutLease(cad.read_step_model(bytes, { sourceSha256 }));
  assert.equal(baked.vendorStep.sourceQualification.state, 'unknown');
  assert.deepEqual(baked, live, file);
  assert.throws(() => cad.read_baked_step_model(payload, '0'.repeat(64)), /Invalid baked STEP/);
  assert.throws(() => cad.read_baked_step_model(payload.subarray(0, -1), sourceSha256), /Invalid baked STEP/);
  const fallbackFaces = baked.vendorStep.accuracy.fallbackMeshedFaces;
  return `cad: matched ${file} (${baked.vendorStep.triangleFaceOccurrenceIndices.length} triangles, ${compressed.length} bytes, ${fallbackFaces} fallback faces)`;
}

function processTask(cad, task) {
  const { index, mode, sha, file, bytes, compressedPath, temporary } = task;
  const source = { file, bytes };
  if (mode === 'verify') {
    const logLine = verify(cad, readFileSync(compressedPath), sha, source);
    return { index, logLine };
  }
  const payload = cad.bake_bundled_step_model(bytes, sha);
  const compressed = gzipSync(payload, { level: 9 });
  const logLine = verify(cad, compressed, sha, source);
  const digest = sha256(compressed);
  writeFileSync(path.join(temporary, `${digest}.bstep`), compressed);
  return { index, sha, digest, length: compressed.length, logLine };
}

async function runTasksInPool(tasks) {
  const cpuCount = typeof os.availableParallelism === 'function' ? os.availableParallelism() : os.cpus().length;
  const parsedJobs = Number.parseInt(process.env.BOARDSTUDIO_CHECK_JOBS || '', 10);
  const maxWorkers = Number.isFinite(parsedJobs) && parsedJobs > 0
    ? Math.min(parsedJobs, Math.max(1, cpuCount))
    : Math.max(1, cpuCount);
  const workerCount = Math.min(maxWorkers, tasks.length);
  if (workerCount <= 1) {
    const cad = await loadProvider(binding, true);
    return tasks.map(task => {
      try {
        return processTask(cad, task);
      } catch (error) {
        throw new Error(`bundled STEP ${task.mode} failed for ${task.file}`, { cause: error });
      }
    });
  }

  // Dispatch largest STEP files first so heavy models do not create a tail.
  const queue = tasks
    .map((task, idx) => idx)
    .sort((a, b) => tasks[b].bytes.length - tasks[a].bytes.length);
  const results = new Array(tasks.length);
  let nextQueuePos = 0;
  let completed = 0;
  let failed = false;

  return await new Promise((resolve, reject) => {
    const workers = [];
    const abortAll = error => {
      if (failed) return;
      failed = true;
      Promise.allSettled(workers.map(w => w.terminate())).finally(() => reject(error));
    };

    const dispatch = worker => {
      if (failed) return;
      if (nextQueuePos >= queue.length) {
        worker.postMessage(null);
        return;
      }
      const task = tasks[queue[nextQueuePos++]];
      worker.postMessage(task);
    };

    try {
      for (let i = 0; i < workerCount; i++) {
        const worker = new Worker(__filename, { workerData: { binding } });
        workers.push(worker);
        worker.on('message', message => {
          if (failed) return;
          if (!message.ok) {
            abortAll(new Error(`bundled STEP ${message.mode} failed for ${message.file}: ${message.error}`));
            return;
          }
          results[message.result.index] = message.result;
          completed += 1;
          if (completed === tasks.length) {
            Promise.allSettled(workers.map(w => w.terminate())).finally(() => resolve(results));
          } else {
            dispatch(worker);
          }
        });
        worker.on('error', error => abortAll(error));
        worker.on('exit', code => {
          if (!failed && completed < tasks.length && code !== 0) {
            abortAll(new Error(`bundled STEP worker exited unexpectedly with code ${code}`));
          }
        });
        dispatch(worker);
      }
    } catch (error) {
      abortAll(error);
    }
  });
}

async function runWorker() {
  const cad = await loadProvider(workerData.binding, true);
  parentPort.on('message', task => {
    if (task === null) {
      parentPort.close();
      return;
    }
    try {
      const result = processTask(cad, task);
      parentPort.postMessage({ ok: true, result });
    } catch (error) {
      parentPort.postMessage({
        ok: false,
        mode: task.mode,
        file: task.file,
        error: error && error.stack ? error.stack : String(error),
      });
    }
  });
}

async function main() {
  const selected = stagedSources();
  const files = [binding, binding.replace(/\.js$/, '_bg.wasm'), __filename,
    require.resolve('../wasm/tests/load-provider.cjs')];
  // The exact packaged binding and module are the authority, including the wasm-opt pass.
  // Changes to the baked format or importer invalidate the cache through the module digest.
  const inputs = sha256(files.map(file => sha256(readFileSync(file))).join('') +
    [...selected.keys()].join(''));
  const manifest = path.join(output, 'manifest.json');
  const current = currentAssets(manifest, inputs, selected);
  const verifyOnly = process.argv.includes('--verify');
  if (current && !verifyOnly) {
    console.log(`cad: ${selected.size} bundled STEP previews are current`);
    return;
  }

  const entries = [...selected.entries()];
  if (verifyOnly) {
    assert(current, 'bundled STEP previews must be current before verification');
    const tasks = entries.map(([sha, source], index) => ({
      index,
      mode: 'verify',
      sha,
      file: source.file,
      bytes: source.bytes,
      compressedPath: path.join(output, `${current[sha]}.bstep`),
    }));
    const results = await runTasksInPool(tasks);
    for (const result of results) console.log(result.logLine);
    return;
  }

  mkdirSync(output, { recursive: true });
  const temporary = mkdtempSync(path.join(output, 'bake-'));
  try {
    const tasks = entries.map(([sha, source], index) => ({
      index,
      mode: 'bake',
      sha,
      file: source.file,
      bytes: source.bytes,
      temporary,
    }));
    const results = await runTasksInPool(tasks);
    const assets = {};
    let bytes = 0;
    for (const result of results) {
      console.log(result.logLine);
      assets[result.sha] = result.digest;
      bytes += result.length;
    }
    assert(bytes <= compressedBudget, `bundled STEP payloads total ${bytes} bytes, budget is ${compressedBudget}`);
    const wanted = new Set(Object.values(assets).map(digest => `${digest}.bstep`));
    for (const name of wanted) renameSync(path.join(temporary, name), path.join(output, name));
    const stagedManifest = path.join(temporary, 'manifest.json');
    writeFileSync(stagedManifest, JSON.stringify({ inputs, assets }) + '\n');
    renameSync(stagedManifest, manifest);
    for (const name of readdirSync(output)) {
      if (name.endsWith('.bstep') && !wanted.has(name)) rmSync(path.join(output, name));
    }
    console.log(`cad: baked ${selected.size} bundled STEP previews (${bytes} compressed bytes)`);
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
}

if (isMainThread) {
  main().catch(error => {
    console.error(error);
    process.exitCode = 1;
  });
} else {
  runWorker().catch(error => {
    console.error(error);
    process.exit(1);
  });
}

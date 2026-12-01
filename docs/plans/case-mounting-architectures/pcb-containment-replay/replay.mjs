import {readFile} from "node:fs/promises";

const [wasm, repeats, ...fixtures] = process.argv.slice(2);
const {instance} = await WebAssembly.instantiate(await readFile(wasm), {
    host: {
        wall_us: () => performance.now() * 1000,
        cpu_us: () => {
            const {user, system} = process.threadCpuUsage();
            return user + system;
        },
        log: (ptr, length) => {
            console.log(decoder.decode(new Uint8Array(instance.exports.memory.buffer, ptr, length)));
        },
    },
});
const decoder = new TextDecoder();
const {memory, replay_alloc, replay_case, replay_verify} = instance.exports;
replay_verify();
for (const path of fixtures) {
    const data = await readFile(path);
    const stem = Buffer.from(path.split("/").at(-1).replace(/\.json$/, ""));
    const len = stem.length + data.length;
    const ptr = replay_alloc(len);
    const input = new Uint8Array(memory.buffer, ptr, len);
    input.set(stem);
    input.set(data, stem.length);
    replay_case(ptr, len, stem.length, Number(repeats));
}

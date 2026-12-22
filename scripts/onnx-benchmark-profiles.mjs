// The offline benchmark consumes the output on stdout. No models are opened by Sotto here.
import { createHash } from 'node:crypto';
import { createReadStream, readFileSync } from 'node:fs';
import { join } from 'node:path';

const profiles = JSON.parse(readFileSync(new URL('./onnx-benchmark-profiles.json', import.meta.url), 'utf8'));

async function verify(file, expected) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  if (hash.digest('hex') !== expected) throw new Error(`Checksum mismatch for ${file}`);
}

export async function exportProfiles(backend, root, entries = profiles) {
  if (!['cpu', 'directml'].includes(backend) || !root) {
    throw new Error('Expected cpu or directml followed by the isolated benchmark directory');
  }
  const result = {};
  for (const [key, spec] of Object.entries(entries)) {
    const model = join(root, 'models', spec.id);
    for (const [file, hash] of Object.entries(spec.files)) await verify(join(model, file), hash);
    if (backend === 'cpu') {
      for (const [file, hash] of Object.entries(spec.cpuGraphs)) await verify(join(root, file), hash);
    } else {
      const graph = spec.directml;
      await verify(join(model, graph.packet), graph.sha);
      if (graph.single) await verify(join(model, 'lab-head.zst'), graph.advance);
    }
    result[key] = spec[backend];
  }
  return result;
}

if (import.meta.main) {
  const [, , backend, root] = process.argv;
  console.log(JSON.stringify(await exportProfiles(backend, root), null, 2));
}

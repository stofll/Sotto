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

// The staged worker merges this overlay with the model's existing DirectML settings.
function stagedProfile({ bytes, sha, reconstructed, poolMiB }) {
  if (![64, 128].includes(poolMiB)) throw new Error('Unsupported DirectML workspace');
  return {
    bytes, sha, reconstructed, n: 3,
    env: {
      B08_DISABLE_OPT: '1', B08_SYS_GRAPH: 'compactstages3', B08_DELTA: sha,
      B08_OVERLAP: '1', B08_STAGES: '1', B08_SYS_THREADS: '1', B08_BOUND: '1',
      B08_PLACED: '1', B08_RING: '1', B08_DIRECT: '1', B08_SHARE: '1', B08_POOL_MB: String(poolMiB),
    },
  };
}

export async function exportProfiles(backend, root, entries = profiles) {
  if (!['cpu', 'directml', 'directml-cold'].includes(backend) || !root) {
    throw new Error('Expected cpu, directml or directml-cold followed by the isolated benchmark directory');
  }
  const result = {};
  for (const [key, spec] of Object.entries(entries)) {
    const model = join(root, 'models', spec.id);
    for (const [file, hash] of Object.entries(spec.files)) await verify(join(model, file), hash);
    let profile = spec[backend];
    if (backend === 'cpu') {
      for (const [file, hash] of Object.entries(spec.cpuGraphs)) await verify(join(root, file), hash);
    } else {
      const graph = spec.directml;
      if (backend === 'directml-cold') {
        profile = stagedProfile(spec.staged);
        await verify(join(model, `lab-${profile.env.B08_SYS_GRAPH}.dlt`), profile.sha);
      } else {
        await verify(join(model, graph.packet), graph.sha);
      }
      if (graph.single) await verify(join(model, 'lab-head.zst'), graph.advance);
    }
    result[key] = profile;
  }
  return result;
}

if (import.meta.main) {
  const [, , backend, root] = process.argv;
  console.log(JSON.stringify(await exportProfiles(backend, root), null, 2));
}

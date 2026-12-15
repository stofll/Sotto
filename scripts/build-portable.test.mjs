import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { onTestFinished, test } from 'bun:test';

const script = fileURLToPath(new URL('./build-portable.ps1', import.meta.url));

for (const failArchive of [false, true]) {
  test.if(process.platform === 'win32')(`portable staging is removed after ${failArchive ? 'archive failure' : 'success'}`, () => {
    const tempRoot = resolve(tmpdir());
    const fixture = mkdtempSync(join(tempRoot, 'sotto-packaging-test-'));
    onTestFinished(() => {
      assert.equal(dirname(fixture), tempRoot);
      rmSync(fixture, { recursive: true, force: true });
    });
    const binary = join(fixture, 'binary');
    const scratch = join(fixture, 'scratch');
    mkdirSync(binary);
    mkdirSync(scratch);
    mkdirSync(join(binary, 'bin'));
    writeFileSync(join(binary, 'bin/sotto.exe'), 'synthetic CLI');
    for (const name of ['Sotto.exe', 'onnxruntime.dll', 'onnxruntime_providers_shared.dll', 'sherpa-onnx-c-api.dll', 'sherpa-onnx-cxx-api.dll', 'sotto-gigaam-runtime.dll', 'GIGAAM-RUNTIME-LICENSE.txt']) {
      writeFileSync(join(binary, name), `synthetic ${name}`);
    }
    const output = failArchive ? join(fixture, 'not-a-directory', 'portable.zip') : join(fixture, 'portable.zip');
    if (failArchive) writeFileSync(join(fixture, 'not-a-directory'), 'blocks archive directory');
    const result = spawnSync('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', script, '-BinaryDirectory', binary, '-OutputPath', output], {
      encoding: 'utf8', env: { ...process.env, TEMP: scratch, TMP: scratch },
    });
    if (failArchive) assert.notEqual(result.status, 0);
    else assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(readdirSync(scratch), [], 'temporary package contents must not remain');
    if (!failArchive) {
      const archive = spawnSync('tar.exe', ['-tf', output], { encoding: 'utf8' });
      assert.equal(archive.status, 0, archive.stderr);
      const members = archive.stdout.split(/\r?\n/);
      assert.ok(members.includes('sotto-gigaam-runtime.dll'));
      assert.ok(members.includes('GIGAAM-RUNTIME-LICENSE.txt'));
      assert.ok(members.includes('Sotto.exe'));
      assert.ok(members.includes('bin/sotto.exe'));
      assert.ok(members.includes('portable.flag'));
      assert.ok(!members.includes('sottoctl.exe'));
    }
  });
}

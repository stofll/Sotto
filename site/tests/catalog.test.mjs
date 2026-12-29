import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'bun:test';
import { models } from '../src/data/product.ts';

const native = await readFile(new URL('../../desktop/src-tauri/src/model.rs', import.meta.url), 'utf8');

test('Whisper download sizes match the artifacts the application downloads', () => {
  const manifest = native.split('pub const MODEL_MANIFEST:')[1]?.split('\n];')[0];
  assert.ok(manifest, 'Native Whisper manifest is missing');
  const artifacts = new Map([...manifest.matchAll(/public_id: "([^"]+)"[\s\S]*?expected_bytes: ([\d_]+)/g)]
    .map(([, id, bytes]) => [id, Number(bytes.replaceAll('_', ''))]));
  const whisper = models.filter((model) => model.engine === 'whisper.cpp');
  assert.deepEqual(whisper.map((model) => model.name.replace('Whisper ', '')).sort(), [...artifacts.keys()].sort());
  for (const model of whisper) {
    const id = model.name.replace('Whisper ', '');
    const bytes = artifacts.get(id);
    assert.ok(bytes > 0, `Missing native artifact for ${id}`);
    const expected = bytes >= 1e9 ? `≈${(bytes / 1e9).toFixed(1)} GB` : `≈${Math.round(bytes / 1e6)} MB`;
    assert.equal(model.size, expected, `${id}: use the shipped artifact, including its quantization`);
  }
});

test('Bundle models match the native catalog: names, sizes, languages and streaming', () => {
  // The first manifest is the Windows/macOS one; the other platforms ship none.
  const manifest = native.split('pub const BUNDLE_MODEL_MANIFEST:')[1]?.split('\n];')[0];
  assert.ok(manifest, 'Native bundle manifest is missing');
  const constant = (name) => native.match(new RegExp(`const ${name}: &\\[&str\\] = &\\[([\\s\\S]*?)\\];`))?.[1];
  const codes = (list) => [...list.matchAll(/"([^"]+)"/g)].map(([, code]) => code);
  const entries = manifest.split('BundleModelManifestEntry {').slice(1).map((entry) => {
    const field = (name) => entry.match(new RegExp(`\\b${name}: ([^,\\n]+),`))?.[1];
    const languages = entry.match(/\blanguages: (None|Some\(([\s\S]*?)\)),/);
    assert.ok(languages, `${field('label')}: missing languages field`);
    const list = languages[1] === 'None' ? null : languages[2].match(/^&\[([\s\S]*)\]$/)?.[1] ?? constant(languages[2]);
    assert.notEqual(list, undefined, `${field('label')}: unknown language list`);
    return {
      label: field('label').slice(1, -1),
      size: field('size').slice(1, -1),
      streaming: field('engine') === 'ModelEngine::SherpaStreamingTransducer',
      languages: list === null ? null : codes(list),
    };
  });
  const bundles = models.filter((model) => model.engine.startsWith('sherpa-onnx'));
  assert.deepEqual(bundles.map((model) => model.name).sort(), entries.map((entry) => entry.label).sort());
  for (const entry of entries) {
    const model = bundles.find((item) => item.name === entry.label);
    assert.equal(model.size, entry.size, `${entry.label}: size`);
    assert.equal(Boolean(model.streaming), entry.streaming, `${entry.label}: streaming`);
    if (entry.languages === null) {
      assert.match(model.languages.join(), /^\d+\+$/, `${entry.label}: an open language list shows a count`);
      continue;
    }
    // A trailing "+" stands for the languages the card leaves out.
    const shown = model.languages.filter((code) => code !== '+');
    for (const code of shown) assert.ok(entry.languages.includes(code), `${entry.label}: ${code} is not in the native list`);
    assert.equal(model.languages.includes('+'), shown.length < entry.languages.length, `${entry.label}: languages`);
  }
});

test('CJK streaming search includes Nemotron, consistent with its native language list', () => {
  const languages = native.match(/const NEMOTRON_LANGUAGES[^=]*= &\[([\s\S]*?)\];/)?.[1];
  assert.ok(languages, 'Native Nemotron language list is missing');
  const cjkLanguages = ['zh', 'ja', 'ko'].filter((language) => languages.includes(`"${language}"`));
  assert.ok(cjkLanguages.length > 0);
  const matching = models.filter((model) => model.groups.includes('cjk') && model.streaming);
  const nemotron = matching.find((model) => model.name === 'Nemotron 3.5');
  assert.ok(nemotron, 'CJK + streaming must not hide Nemotron');
  for (const language of cjkLanguages) assert.ok(nemotron.languages.includes(language));
});

test('TinyASR card shows separate packs and their first-download sizes', () => {
  const card = models.find((model) => model.engine === 'tinyasr');
  assert.ok(card, 'Missing TinyASR card');
  const shared = native.split('pub const TINYASR_SHARED:')[1]?.split('\n];')[0];
  assert.ok(shared, 'Native TinyASR shared files are missing');
  const bytes = (value) => Number(value.replaceAll('_', ''));
  const detectors = [...shared.matchAll(/expected_bytes: ([\d_]+)/g)];
  assert.equal(detectors.length, 2, 'Expected both VAD and language detection files');
  const sharedBytes = detectors.reduce((sum, [, size]) => sum + bytes(size), 0);

  const packs = native.split('tinyasr_pack!(').slice(1);
  assert.ok(packs.length > 0, 'Native TinyASR packs are missing');
  assert.equal(card.packCount, packs.length);
  const sizes = packs.map((pack) => {
    // The model byte count follows the display label in tinyasr_pack!.
    const weight = pack.split(')')[0].match(/\],\s*"[^"]*",\s*([\d_]+),/)?.[1];
    assert.ok(weight, 'Missing TinyASR model bytes');
    return Math.round((bytes(weight) + sharedBytes) / 1e6);
  });
  assert.equal(card.size, `${Math.min(...sizes)}–${Math.max(...sizes)} MB`);
});

test('Multilingual GigaAM cards do not promise punctuation', () => {
  for (const name of ['GigaAM Multilingual', 'GigaAM Multilingual Large', 'GigaAM Multilingual v2']) {
    const model = models.find((item) => item.name === name);
    assert.ok(model, `${name}: missing card`);
    assert.equal(Boolean(model.punctuation), false, `${name}: no punctuation guarantee`);
  }
});

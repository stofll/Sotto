import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'bun:test';
import { catalog, featuredModels, publishedModels } from '../src/data/published-models.ts';
import { models, llmProviders, speechProviders } from '../src/data/product.ts';

const guide = await readFile(new URL('../../docs/models.md', import.meta.url), 'utf8');
const native = await readFile(new URL('../../desktop/src-tauri/src/model.rs', import.meta.url), 'utf8');

test('Whisper sizes match desktop cards and the corresponding download artifacts', () => {
  const manifest = native.split('pub const MODEL_MANIFEST:')[1]?.split('\n];')[0];
  assert.ok(manifest, 'Native Whisper manifest is missing');
  const artifacts = new Map([...manifest.matchAll(/public_id: "([^"]+)"[\s\S]*?expected_bytes: ([\d_]+)/g)]
    .map(([, id, bytes]) => [id, Number(bytes.replaceAll('_', ''))]));
  const labels = new Map([...native.matchAll(/label: "(Whisper [^"]+)",\s*size: "([^"]+)"/g)]
    .map(([, name, size]) => [name, size]));
  const whisper = models.filter((model) => model.engine === 'whisper.cpp');
  assert.deepEqual(whisper.map((model) => model.name.replace('Whisper ', '')).sort(), [...artifacts.keys()].sort());
  for (const model of whisper) {
    const id = model.name.replace('Whisper ', '');
    const bytes = artifacts.get(id);
    assert.ok(bytes > 0, `Missing native artifact for ${id}`);
    const size = labels.get(model.name);
    assert.equal(model.size, '≈' + size, id);
    const row = guide.split('\n').find((line) => line.startsWith('| ' + model.name + ' |'));
    assert.ok(row?.includes('| ' + size + ' |'), id + ' is missing or outdated in docs/models.md');
    // Desktop labels use whole MiB estimates, except for large-v3 (decimal GB).
    if (bytes >= 1e9) assert.equal(size, (bytes / 1e9).toFixed(1) + ' GB', id);
    else assert.ok(size.endsWith(' MB') && Math.abs(parseInt(size) - bytes / 2 ** 20) < 1, id);
  }
});

test('Bundle models match the native catalog: names, sizes, languages and streaming', () => {
  // The first manifest is shared by the three supported desktop targets.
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
    const size = Math.round((bytes(weight) + sharedBytes) / 1e6);
    const [, label, codes] = pack.match(/^\s*"[^"]+",\s*"([^"]+)",\s*\[([^\]]+)\]/);
    const languages = [...codes.matchAll(/"([^"]+)"/g)].map(([, code]) => code);
    const row = ['|', label, '|', languages.join(', '), '|', size, 'MB |'].join(' ');
    assert.ok(guide.includes(row), 'Update docs/models.md for ' + label);
    return size;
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

test('TinyASR drafts follow the stable manifest and default to off offline', () => {
  const withoutTinyAsrStream = native.replace('Self::SherpaStreamingTransducer | Self::TinyAsr', 'Self::SherpaStreamingTransducer');
  const withTinyAsrStream = withoutTinyAsrStream.replace('Self::SherpaStreamingTransducer', 'Self::SherpaStreamingTransducer | Self::TinyAsr');
  const hasDraft = (source) => Boolean(publishedModels(source).find((model) => model.engine === 'tinyasr').streaming);
  assert.equal(hasDraft(), false);
  assert.equal(hasDraft(withoutTinyAsrStream), false);
  assert.equal(hasDraft(withTinyAsrStream), true);
  assert.throws(() => publishedModels(''), /streaming support/);
});

test('published sizes and streaming follow the manifest even when main is ahead', () => {
  const ahead = models.map((model) => ({
    ...model,
    size: '999 MB',
    streaming: !model.streaming,
    ...(model.packCount && { packCount: 999 }),
  }));
  ahead.push(
    { name: 'Whisper future', engine: 'whisper.cpp' },
    { name: 'Future Sherpa', engine: 'sherpa-onnx · transducer' },
  );
  const published = publishedModels(native, ahead);
  assert.deepEqual(published.map((model) => model.name), models.map((model) => model.name));
  for (const [index, model] of published.entries()) {
    const expected = models[index];
    assert.equal(model.size, expected.size, model.name);
    assert.equal(model.packCount, expected.packCount, model.name);
    if (model.engine !== 'tinyasr') assert.equal(Boolean(model.streaming), Boolean(expected.streaming), model.name);
  }
});

test('models removed from main remain available in the stable catalog', () => {
  const published = publishedModels(native, []);
  assert.deepEqual(published.map((model) => model.name).sort(), models.map((model) => model.name).sort());
  for (const model of published) {
    const expected = models.find((item) => item.name === model.name);
    assert.equal(model.size, expected.size, model.name);
    assert.equal(model.packCount, expected.packCount, model.name);
    assert.equal(model.engine, expected.engine, model.name);
    assert.equal(Boolean(model.punctuation), Boolean(expected.punctuation), model.name);
    assert.deepEqual(model.groups, expected.groups, model.name);
    assert.ok(model.languages.length, model.name);
  }
});

test('featured cards replace retired picks without repeating a model', () => {
  const picks = featuredModels(['Retired', catalog[0].name, catalog[2].name]);
  assert.deepEqual(picks, [catalog[0], catalog[2], catalog[1]]);
});

test('the site covers desktop provider presets in the correct roles', async () => {
  const source = await readFile(new URL('../../desktop/src/pages/aiShared.ts', import.meta.url), 'utf8');
  const presets = source.split('export const PROVIDERS:')[1].split('];')[0];
  const names = [...presets.matchAll(/id: "([^"]+)", name: "([^"]+)"/g)];
  assert.ok(names.length);
  for (const [_, id, name] of names) {
    if (id === 'compatible') continue;
    const label = name.replace('Google ', '');
    const present = (list) => list.some((item) => item.startsWith(label));
    assert.equal(present(llmProviders), !['elevenlabs', 'azure-speech'].includes(id), name);
    if (['openai', 'gemini', 'elevenlabs', 'azure-speech'].includes(id)) assert.ok(present(speechProviders), name);
  }
});

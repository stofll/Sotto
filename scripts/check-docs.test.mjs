import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { onTestFinished, test } from 'bun:test';
import { BUDGETS, checkDocs, headingSlug } from './check-docs.mjs';

function makeRepo(files) {
  const root = mkdtempSync(join(tmpdir(), 'sotto-docs-check-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(root, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(abs, content);
  }
  return root;
}

test('passes for indexed docs with valid links, anchors, and sizes', () => {
  const root = makeRepo({
    'AGENTS.md': '# Agents\n\nSee [docs](docs/README.md).\n',
    'README.md': '# Sotto\n\n[Guide](docs/guide.md#usage_notes)\n',
    'docs/README.md': '# Docs\n\n- [Guide](guide.md#usage_notes)\n',
    'docs/guide.md': '# Guide\n\n## Usage_notes\n\n### A / B\n\nBack to [index](README.md) or [slash](#a--b).\n',
    'site/README.md': '# Site\n',
  });
  const res = checkDocs(root);
  assert.equal(res.ok, true, res.errors.join('\n'));
  assert.equal(res.stats.docsFiles, 2);
});

test('flags orphan docs not listed in docs/README.md', () => {
  const root = makeRepo({
    'docs/README.md': '# Docs\n\n- [Guide](guide.md)\n',
    'docs/guide.md': '# Guide\n',
    'docs/orphan-ideas.md': '# Ideas\n',
  });
  const res = checkDocs(root);
  assert.equal(res.ok, false);
  assert.ok(res.errors.some((e) => e.includes('docs/orphan-ideas.md') && e.includes('docs/README.md')));
});

test('flags broken local file links and missing heading anchors', () => {
  const root = makeRepo({
    'docs/README.md': '# Docs\n\n- [Guide](guide.md)\n',
    'docs/guide.md': '# Guide\n\nSee [missing](nope.md) and [bad anchor](README.md#does-not-exist).\n',
  });
  const res = checkDocs(root);
  assert.equal(res.ok, false);
  assert.ok(res.errors.some((e) => e.includes("broken link target 'nope.md'")));
  assert.ok(res.errors.some((e) => e.includes("missing heading anchor '#does-not-exist'")));
});

test('ignores links inside fenced code blocks and inline code', () => {
  const root = makeRepo({
    'docs/README.md': '# Docs\n\nInline `[fake](nope.md)`.\n\n```md\n[also fake](missing.md#x)\n```\n',
  });
  const res = checkDocs(root);
  assert.equal(res.ok, true, res.errors.join('\n'));
});

test('enforces budgets and rejects stray markdown files outside allowed locations', () => {
  const root = makeRepo({
    'AGENTS.md': 'a'.repeat(6100),
    'README.md': 'r'.repeat(500),
    'NOTES.md': '# Stray root note\n',
    'desktop/DESIGN.md': '# Stray app doc\n',
    'skills/dead/SKILL.md': '# Dead skill\n',
    'docs/README.md': '# Docs\n\n- [Big](big.md)\n',
    'docs/big.md': 'x'.repeat(500),
    'site/README.md': 's'.repeat(500),
    'site/SEARCH.md': '# Extra\n',
  });
  const res = checkDocs(root, {
    ...BUDGETS,
    docsFileKb: 0.2,
    docsTotalKb: 0.3,
    rootFileKb: { ...BUDGETS.rootFileKb, 'README.md': 0.2 },
    siteReadmeKb: 0.2,
  });
  assert.equal(res.ok, false);
  assert.ok(res.errors.some((e) => e.includes('docs/big.md') && e.includes('exceeds budget')));
  assert.ok(res.errors.some((e) => e.includes('docs/: total')));
  assert.ok(res.errors.some((e) => e.includes('AGENTS.md:') && e.includes('budget of 6 kB')));
  assert.ok(res.errors.some((e) => e.includes('README.md:')));
  assert.ok(res.errors.some((e) => e.includes('NOTES.md: unexpected root markdown')));
  assert.ok(res.errors.some((e) => e.includes('desktop/DESIGN.md: unexpected markdown')));
  assert.ok(res.errors.some((e) => e.includes('skills/dead/SKILL.md: unexpected markdown')));
  assert.ok(res.errors.some((e) => e.includes('site/README.md:')));
  assert.ok(res.errors.some((e) => e.includes('site/SEARCH.md: keep site documentation')));
});

test('rejects tracked agent/IDE config directories and handles non-ASCII paths in git repos', () => {
  const root = makeRepo({
    '.claude/launch.json': '{}',
    'site/.cursor/rules.md': '# Rule\n',
    'docs/README.md': '# Docs\n\n- [Заметка](заметка.md)\n',
    'docs/заметка.md': '# Заметка\n',
  });
  execFileSync('git', ['init', '-q', '-b', 'main'], { cwd: root });
  execFileSync('git', ['add', '.'], { cwd: root });
  const res = checkDocs(root);
  assert.equal(res.ok, false);
  assert.ok(res.errors.some((e) => e.includes('.claude/launch.json')));
  assert.ok(res.errors.some((e) => e.includes('site/.cursor/rules.md')));
  // Non-ASCII docs/заметка.md must be discovered cleanly without a false broken-link error.
  assert.ok(!res.errors.some((e) => e.includes('заметка.md')));
});

test('slugifies unicode, underscores, slashes, and punctuation headings like GitHub', () => {
  assert.equal(headingSlug('1. Prepare the version in GitHub Actions'), '1-prepare-the-version-in-github-actions');
  assert.equal(headingSlug("What's New template"), 'whats-new-template');
  assert.equal(headingSlug('Соберите свой оверлей'), 'соберите-свой-оверлей');
  assert.equal(headingSlug('foo_bar'), 'foo_bar');
  assert.equal(headingSlug('Screenshots / video'), 'screenshots--video');
});

test('enforces single-line prose paragraphs, pinned actions with version comments, and domain module naming', () => {
  const root = makeRepo({
    'docs/README.md': '# Docs\n\n- [Guide](guide.md)\n',
    'docs/guide.md': '# Guide\n\nFirst line of a wrapped paragraph\nsecond line of the same paragraph.\n',
    '.github/workflows/ci.yml': [
      'jobs:',
      '  test:',
      '    steps:',
      '      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1',
      '      - uses: actions/setup-node@v4',
      '      - uses: oven-sh/setup-bun@0c5077e51419868618aeaa5fe8019c62421857d6',
      '      - uses: ./.github/actions/local',
    ].join('\n'),
    'desktop/src/helpers.ts': 'export const x = 1;\n',
    'desktop/src-tauri/src/text_utils.rs': 'pub fn x() {}\n',
    'desktop/src-tauri/src/windows_util.rs': 'pub fn ok() {}\n',
  });
  const res = checkDocs(root);
  assert.equal(res.ok, false);
  assert.ok(res.errors.some((e) => e.includes('docs/guide.md:4') && e.includes('single source line')));
  assert.ok(res.errors.some((e) => e.includes('.github/workflows/ci.yml:5') && e.includes('40-char commit SHA')));
  assert.ok(res.errors.some((e) => e.includes('.github/workflows/ci.yml:6') && e.includes('version comment')));
  assert.ok(!res.errors.some((e) => e.includes('.github/workflows/ci.yml:4')));
  assert.ok(!res.errors.some((e) => e.includes('.github/workflows/ci.yml:7')));
  assert.ok(res.errors.some((e) => e.includes('desktop/src/helpers.ts')));
  assert.ok(res.errors.some((e) => e.includes('desktop/src-tauri/src/text_utils.rs')));
  assert.ok(!res.errors.some((e) => e.includes('windows_util.rs')));
});

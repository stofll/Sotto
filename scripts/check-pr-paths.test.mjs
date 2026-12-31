import { expect, test } from 'bun:test';
import { requiredChecks } from './check-pr-paths.mjs';

const full = { app: true, native: true, ui: 'full' };
const docs = { app: false, native: false, ui: 'skip' };

function checks(...paths) {
  return requiredChecks(paths.length, paths.map(filename => ({ filename })));
}

test('only docs, site and root Markdown can skip app checks', () => {
  expect(checks('docs/guide.md', 'site/index.html', 'README.ru.md')).toEqual(docs);
  for (const path of [
    'desktop/src/main.tsx', 'desktop/README.md', 'desktop/src-tauri/src/formatter.rs',
    'desktop/src-tauri/tauri.conf.json', 'desktop/setup/src-tauri/tauri.conf.json',
    '.github/workflows/rust-ci.yml', 'scripts/check-pr-paths.mjs', 'desktop/bun.lock', 'new/path',
  ]) {
    expect(checks('docs/guide.md', path)).toEqual(full);
  }
});

test('test-only changes still run the affected suites and shared checks', () => {
  expect(checks('desktop/src/pages/Settings.test.tsx')).toEqual({ app: true, native: false, ui: 'skip' });
  expect(checks('tests/ui/conftest.py', 'tests/ui/uv.lock')).toEqual({ ...full, native: false });
  expect(checks('.github/workflows/ui-tests.yml')).toEqual({ ...full, native: false });
  expect(checks('desktop/src-tauri/tests/sample.rs')).toEqual({ ...full, ui: 'skip' });
  expect(checks('desktop/src-tauri/tests/sample.rs', 'tests/ui/test_settings.py')).toEqual(full);
});

test('standalone browser modules keep lint and collection without running the unrelated suite', () => {
  const paths = [
    '.github/ISSUE_TEMPLATE/release-checklist.md', '.github/workflows/site.yml', 'docs/README.md',
    'site/src/app.ts', 'tests/ui/test_site_browser.py', 'tests/ui/test_readme_screenshots.py',
    'tests/ui/test_readme_overlay_demo.py',
  ];
  expect(checks(...paths)).toEqual({ app: true, native: false, ui: 'collect' });
  expect(checks(...paths, 'tests/ui/test_windows.py')).toEqual({ ...full, native: false });
  expect(checks(...paths, 'desktop/src/overlay/main.tsx')).toEqual(full);
});

test('both sides of a rename affect scope', () => {
  const moved = { status: 'renamed', filename: 'docs/example.ts' };
  expect(requiredChecks(1, [moved])).toEqual(full);
  expect(requiredChecks(1, [{ ...moved, previous_filename: 'desktop/src/example.ts' }])).toEqual(full);
  expect(requiredChecks(1, [{ ...moved, previous_filename: 'site/example.ts' }])).toEqual(docs);
  expect(requiredChecks(1, [{ ...moved, previous_filename: 'tests/ui/test_windows.py' }]))
    .toEqual({ ...full, native: false });
});

test('missing, partial and capped file lists run full checks', () => {
  const files = [{ filename: 'docs/guide.md' }];
  expect(requiredChecks(0, [])).toEqual(full);
  expect(requiredChecks(1, [{}])).toEqual(full);
  expect(requiredChecks(undefined, files)).toEqual(full);
  expect(requiredChecks(2, files)).toEqual(full);
  expect(requiredChecks(3000, Array(3000).fill(files[0]))).toEqual(full);
});

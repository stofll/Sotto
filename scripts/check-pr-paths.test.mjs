import { expect, test } from 'bun:test';
import { needsAppChecks } from './check-pr-paths.mjs';

test('only docs, site and root Markdown can skip app checks', () => {
  const files = ['docs/guide.md', 'site/index.html', 'README.ru.md'].map(filename => ({ filename }));
  expect(needsAppChecks(3, files)).toBe(false);
  expect(needsAppChecks(4, [...files, { filename: 'desktop/src/main.tsx' }])).toBe(true);
  expect(needsAppChecks(1, [{ filename: 'desktop/README.md' }])).toBe(true);
});

test('both sides of a rename must be outside the app', () => {
  const moved = { status: 'renamed', filename: 'docs/example.ts' };
  expect(needsAppChecks(1, [moved])).toBe(true);
  expect(needsAppChecks(1, [{ ...moved, previous_filename: 'desktop/src/example.ts' }])).toBe(true);
  expect(needsAppChecks(1, [{ ...moved, previous_filename: 'site/example.ts' }])).toBe(false);
});

test('missing, partial and capped file lists run full checks', () => {
  const docs = [{ filename: 'docs/guide.md' }];
  expect(needsAppChecks(0, [])).toBe(true);
  expect(needsAppChecks(undefined, docs)).toBe(true);
  expect(needsAppChecks(2, docs)).toBe(true);
  expect(needsAppChecks(3000, Array(3000).fill(docs[0]))).toBe(true);
});

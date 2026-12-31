import { execFileSync } from 'node:child_process';
import { appendFileSync, readFileSync } from 'node:fs';

const full = { app: true, native: true, ui: 'full' };
const standalone = new Set([
  'tests/ui/test_readme_overlay_demo.py',
  'tests/ui/test_readme_screenshots.py',
  'tests/ui/test_site_browser.py',
]);

export function requiredChecks(expected, files) {
  // The files endpoint returns at most 3,000 entries even with pagination.
  if (!expected || expected !== files.length || expected >= 3000) return full;
  const paths = files.flatMap(({ filename, previous_filename, status }) =>
    status === 'renamed' ? [filename, previous_filename] : [filename]);
  if (paths.some(path => typeof path !== 'string' || !path)) return full;

  const app = paths.filter(path => !/^(site\/|docs\/|[^/]+\.md$)/.test(path));
  // Keep the frontend, audit and static checks for test and workflow edits.
  // New paths and all product changes default to both matrices.
  const relevant = app.filter(path =>
    !/^\.github\/(ISSUE_TEMPLATE\/|PULL_REQUEST_TEMPLATE\.md$|workflows\/site\.yml$)/.test(path)
    && !/^desktop\/src\/.+\.test\.tsx?$/.test(path));
  const native = relevant.some(path =>
    !path.startsWith('tests/ui/') && path !== '.github/workflows/ui-tests.yml');
  const browser = relevant.some(path =>
    !standalone.has(path) && !/^desktop\/src-tauri\/(tests|benches|examples)\//.test(path));
  const ui = browser ? 'full' : relevant.some(path => standalone.has(path)) ? 'collect' : 'skip';
  return { app: app.length > 0, native, ui };
}

if (import.meta.main) {
  const { number, pull_request } = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, 'utf8'));
  let checks = full;
  try {
    // Drop patches before buffering. Each page is one JSON array on its own line.
    const pages = execFileSync('gh', [
      'api', '--paginate', `repos/${process.env.GITHUB_REPOSITORY}/pulls/${number}/files?per_page=100`,
      '--jq', 'map({filename, previous_filename, status}) | @json',
    ], { encoding: 'utf8', timeout: 60000 });
    checks = requiredChecks(pull_request.changed_files, pages.trim().split('\n').flatMap(line => JSON.parse(line)));
  } catch {
    console.warn('Cannot verify all changed paths. Running full checks.');
  }
  for (const [name, value] of Object.entries(checks)) {
    console.log(`${name}=${value}`);
    appendFileSync(process.env.GITHUB_OUTPUT, `${name}=${value}\n`);
  }
}

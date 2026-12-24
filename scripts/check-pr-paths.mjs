import { execFileSync } from 'node:child_process';
import { appendFileSync, readFileSync } from 'node:fs';

function isDocsOrSite(path) {
  return typeof path === 'string' && /^(site\/|docs\/|[^/]+\.md$)/.test(path);
}

// The files endpoint returns at most 3,000 entries even with pagination.
export function needsAppChecks(expected, files) {
  if (!expected || expected !== files.length || expected >= 3000) return true;
  return files.some(({ filename, previous_filename, status }) =>
    !isDocsOrSite(filename) || (status === 'renamed' && !isDocsOrSite(previous_filename)));
}

if (import.meta.main) {
  const { number, pull_request } = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, 'utf8'));
  let app = true;
  try {
    // Drop patches before buffering. Each page is one JSON array on its own line.
    const pages = execFileSync('gh', [
      'api', '--paginate', `repos/${process.env.GITHUB_REPOSITORY}/pulls/${number}/files?per_page=100`,
      '--jq', 'map({filename, previous_filename, status}) | @json',
    ], { encoding: 'utf8', timeout: 60000 });
    app = needsAppChecks(pull_request.changed_files, pages.trim().split('\n').flatMap(line => JSON.parse(line)));
  } catch {
    console.warn('Cannot verify all changed paths. Running full checks.');
  }
  console.log(app ? 'Running full checks.' : 'Only docs and site files changed. Skipping app checks.');
  appendFileSync(process.env.GITHUB_OUTPUT, `app=${app}\n`);
}

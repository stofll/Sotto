import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'bun:test';

function workflow(name) {
  const file = new URL(`../.github/workflows/${name}.yml`, import.meta.url);
  return Bun.YAML.parse(readFileSync(file, 'utf8'));
}

test('Linux release passes the PostHog ingest token to Tauri and excludes PR builds', () => {
  const caller = workflow('release').jobs.linux;
  const linux = workflow('linux-packages');
  const build = linux.jobs.build.steps.find(step => step.run?.includes('bun run tauri build'));
  assert.equal(caller.secrets?.SOTTO_POSTHOG_API_KEY, '${{ secrets.SOTTO_POSTHOG_API_KEY }}');
  assert.equal(linux.on.workflow_call.secrets?.SOTTO_POSTHOG_API_KEY.required, true);
  assert.equal(build.env.SOTTO_POSTHOG_API_KEY,
    "${{ github.event_name != 'pull_request' && secrets.SOTTO_POSTHOG_API_KEY || '' }}");
});

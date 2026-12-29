import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { onTestFinished, test } from 'bun:test';

function workflow(name) {
  const file = new URL(`../.github/workflows/${name}.yml`, import.meta.url);
  return Bun.YAML.parse(readFileSync(file, 'utf8'));
}

const linux = workflow('linux-packages');
const build = linux.jobs.build.steps.find(step => step.run?.includes('bun run tauri build'));

test('Linux release passes the PostHog ingest token to Tauri and excludes PR builds', () => {
  const caller = workflow('release').jobs.linux;
  assert.equal(caller.secrets?.SOTTO_POSTHOG_API_KEY, '${{ secrets.SOTTO_POSTHOG_API_KEY }}');
  assert.equal(linux.on.workflow_call.secrets?.SOTTO_POSTHOG_API_KEY.required, true);
  assert.equal(build.env.SOTTO_POSTHOG_API_KEY,
    "${{ github.event_name != 'pull_request' && secrets.SOTTO_POSTHOG_API_KEY || '' }}");
});

test('old package refs keep their native checks but use the workflow smoke launcher', () => {
  const steps = linux.jobs.smoke.steps;
  const checkouts = steps.filter(step => step.uses?.startsWith('actions/checkout@'));
  const source = checkouts.find(step => step.with['sparse-checkout'] === 'scripts/check-linux-native-libs.sh');
  const launcher = checkouts.find(step => step.with['sparse-checkout'] === 'scripts/smoke-linux-package.sh');
  assert.equal(source.with.ref, '${{ inputs.ref || github.sha }}');
  assert.equal(launcher.with.ref, '${{ github.workflow_sha }}');
  for (const format of linux.jobs.smoke.strategy.matrix.format) {
    const step = steps.find(step => step.if === `matrix.format == '${format}'`);
    assert.ok(step.run.includes('bash scripts/check-linux-native-libs.sh '));
    assert.ok(step.run.includes(`bash ${launcher.with.path}/scripts/smoke-linux-package.sh `));
  }
});

test.skipIf(process.platform !== 'linux')('smoke profiles opt out and start at the first onboarding step', () => {
  const script = readFileSync(new URL('./smoke-linux-package.sh', import.meta.url), 'utf8');
  const { identifier } = JSON.parse(readFileSync(new URL('../desktop/src-tauri/tauri.conf.json', import.meta.url)));
  const result = spawnSync('bash', ['-s', '--', '/bin/true'], {
    input: 'xvfb-run() { cat "$XDG_CONFIG_HOME/$APP_ID/config.json"; }\n' + script,
    env: { ...process.env, APP_ID: identifier },
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, result.stderr);
  const config = JSON.parse(result.stdout);
  assert.equal(config.telemetry_enabled, false);
  assert.equal(config.onboarding_completed, false);
  assert.equal(config.onboarding_step, 0);
});

function runBuild(event, key, omitKey = false) {
  const cwd = mkdtempSync(join(tmpdir(), 'sotto-linux-build-'));
  onTestFinished(() => rmSync(cwd, { recursive: true, force: true }));
  // Keep the workflow's Bash checks and grep real. Stand in for Tauri and unrelated native checks.
  const fixtures = `
    bun() {
      mkdir -p src-tauri/target/release
      printf '\\0%s\\0' "$SOTTO_POSTHOG_API_KEY" >src-tauri/target/release/Sotto
      if [[ "$OMIT_KEY" == 1 ]]; then echo unrelated >src-tauri/target/release/Sotto; fi
      echo built
    }
    python3() { :; }
    sh() { :; }
    cargo() { :; }
  `;
  return spawnSync('bash', ['-es'], {
    cwd, encoding: 'utf8', input: fixtures + build.run,
    env: {
      ...process.env, GITHUB_EVENT_NAME: event, GITHUB_WORKSPACE: cwd,
      SOTTO_POSTHOG_API_KEY: key, OMIT_KEY: omitKey ? '1' : '0',
    },
  });
}

test('release and manual builds reject empty tokens before compilation', () => {
  for (const [event, key] of [['push', ''], ['workflow_dispatch', '   ']]) {
    const result = runBuild(event, key);
    assert.equal(result.status, 1, result.stderr);
    assert.doesNotMatch(result.stdout, /built/);
    assert.match(result.stdout, /Set SOTTO_POSTHOG_API_KEY/);
  }
});

test('release rejects a binary missing the token while PR builds stay keyless', () => {
  const missing = runBuild('push', 'fixture-token', true);
  assert.equal(missing.status, 1, missing.stderr);
  assert.match(missing.stdout, /binary is missing the PostHog ingest token/);
  for (const [event, key] of [['push', 'fixture-token'], ['pull_request', '']]) {
    const result = runBuild(event, key);
    assert.equal(result.status, 0, result.stderr + result.stdout);
    assert.match(result.stdout, /built/);
  }
});

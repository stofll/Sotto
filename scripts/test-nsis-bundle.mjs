// Compile the production installer around an inert executable, then exercise isolated NSIS options.
import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdtempSync, mkdirSync, writeFileSync, rmSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";

if (process.platform !== "win32") throw new Error("NSIS regression requires Windows");
const root = fileURLToPath(new URL("../", import.meta.url));
const temporary = mkdtempSync(join(tmpdir(), "sotto-nsis-bundle-"));
if (!resolve(temporary).startsWith(resolve(tmpdir()) + sep)) throw new Error("Unexpected temporary directory");
try {
  const target = join(temporary, "target");
  const release = join(target, "release");
  mkdirSync(release, { recursive: true });
  const source = join(temporary, "fixture.rs");
  writeFileSync(source, `
use std::{env, fs::OpenOptions, io::Write};
fn main() {
    let path = env::current_exe().unwrap().with_file_name("calls.txt");
    let mut file = OpenOptions::new().append(true).create(true).open(path).unwrap();
    writeln!(file, "{}", env::args().nth(1).unwrap()).unwrap();
    std::process::exit(env::var("SOTTO_TEST_CLI_RESULT").unwrap().parse().unwrap());
}
`);
  execFileSync("rustc", ["--crate-name", "nsis_fixture", source, "-o", join(release, "Sotto.exe")], { stdio: "inherit" });
  const config = join(temporary, "tauri.fixture.json");
  // Give the real hooks a CLI in their own staging tree, independent of prior builds.
  const installer = join(temporary, "installer");
  mkdirSync(installer);
  for (const file of ["hooks.nsh", "setup-options.nsh", "cli.nsh"]) {
    copyFileSync(join(root, "desktop/src-tauri/installer", file), join(installer, file));
  }
  mkdirSync(join(temporary, ".tauri-native/cli"), { recursive: true });
  copyFileSync(join(release, "Sotto.exe"), join(temporary, ".tauri-native/cli/sotto.exe"));
  const hook = join(temporary, "check-target.cjs");
  writeFileSync(hook, `
    const assert = require("node:assert/strict");
    const { CARGO_BUILD_TARGET, SOTTO_EXPECTED_TARGET } = process.env;
    assert.equal(CARGO_BUILD_TARGET ?? "", SOTTO_EXPECTED_TARGET ?? "");
  `);
  writeFileSync(config, JSON.stringify({
    productName: "Sotto NSIS fixture", identifier: "com.sotto.nsis-fixture",
    build: { beforeBundleCommand: { script: "node check-target.cjs", cwd: temporary } },
    bundle: { createUpdaterArtifacts: false, resources: [], windows: {
      nsis: { compression: "none", installerHooks: join(installer, "hooks.nsh") },
    } },
  }));
  const env = { ...process.env, CARGO_TARGET_DIR: target };
  delete env.CARGO_BUILD_TARGET;
  delete env.TAURI_SIGNING_PRIVATE_KEY;
  delete env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
  const triple = "x86_64-pc-windows-msvc";
  mkdirSync(join(target, triple, "release"), { recursive: true });
  copyFileSync(join(release, "Sotto.exe"), join(target, triple, "release/Sotto.exe"));
  for (const explicit of [false, true]) {
    const args = ["bundle", "--bundles", "nsis", "--config", config];
    if (explicit) args.push("--target", triple);
    execFileSync(process.execPath, [join(root, "scripts/verified-tauri.mjs"), ...args], {
      cwd: join(root, "desktop"), stdio: "inherit",
      env: { ...env, SOTTO_EXPECTED_TARGET: explicit ? triple : "" },
    });
  }
  const generated = join(release, "nsis/x64");
  const nsis = join(process.env.LOCALAPPDATA, "tauri/NSIS/makensis.exe");
  if (!readFileSync(join(generated, "utils.nsh"), "utf8").includes("RestartManager_StartSession")) {
    throw new Error("Pinned bundler did not generate Restart Manager helpers");
  }
  testCliHooks(nsis, installer, join(release, "Sotto.exe"));
  execFileSync("python", [join(root, "scripts/test-setup-options.py"), "--makensis", nsis, "--utils", join(generated, "utils.nsh")], {
    cwd: root, stdio: "inherit",
  });
} finally {
  rmSync(temporary, { recursive: true, force: true });
}

// Exercise the same NSIS macros against an INI file and a logging stand-in for the app.
// Do not broadcast environment changes or run the actual installer on the test machine.
function testCliHooks(nsis, installer, desktop) {
  const hooks = readFileSync(join(installer, "cli.nsh"), "utf8")
    .replace(/ReadReg(?:Str|DWORD) (\$\d) SHCTX "\$\{UNINSTKEY\}"/g, 'ReadINIStr $1 "$INSTDIR\\state.ini" "Setup"')
    .replace(/WriteReg(?:Str|DWORD) SHCTX "\$\{UNINSTKEY\}"/g, 'WriteINIStr "$INSTDIR\\state.ini" "Setup"')
    .replace(/SendMessage .*/, 'Nop');
  assert.doesNotMatch(hooks, /(?:Write|Read|Delete)Reg|SendMessage/);
  const fixture = join(installer, "cli-test.nsi");
  const runner = join(installer, "cli-test.exe");
  writeFileSync(fixture, `
Unicode true
RequestExecutionLevel user
SilentInstall silent
Name "Sotto CLI fixture"
OutFile "${runner}"
!include LogicLib.nsh
!define MAINBINARYNAME "Sotto"
Var UpdateMode
${hooks}
Section
  StrCpy $UpdateMode 0
  ReadEnvStr $0 "SOTTO_TEST_CLI_ACTION"
  \${If} $0 == "update"
    StrCpy $UpdateMode 1
  \${EndIf}
  \${If} $0 == "uninstall"
    !insertmacro SottoUninstallCli
  \${Else}
    !insertmacro SottoInstallCli
  \${EndIf}
SectionEnd
`);
  execFileSync(nsis, ["-V2", "-INPUTCHARSET", "UTF8", fixture], { stdio: "inherit" });
  const run = (dir, action, result = 0) => execFileSync(runner, [`/D=${dir}`], {
    env: { ...process.env, SOTTO_TEST_CLI_ACTION: action, SOTTO_TEST_CLI_RESULT: String(result) },
  });
  const log = dir => readFileSync(join(dir, "calls.txt"), "utf8").trim().split(/\r?\n/);
  const prepare = scenario => {
    const dir = join(installer, scenario);
    mkdirSync(join(dir, "bin"), { recursive: true });
    copyFileSync(desktop, join(dir, "Sotto.exe"));
    return dir;
  };
  const register = "--register-cli-path";
  const unregister = "--unregister-cli-path";
  for (const scenario of ["fresh", "existing-path", "foreign"]) {
    const dir = prepare(scenario);
    const cli = join(dir, "bin/sotto.exe");
    if (scenario === "foreign") writeFileSync(cli, "foreign");
    run(dir, "install", scenario === "existing-path" ? 2 : 0);
    if (scenario !== "foreign") {
      assert.deepEqual(readFileSync(cli), readFileSync(desktop));
      writeFileSync(cli, "old version");
    }
    run(dir, "update");
    if (scenario !== "foreign") assert.deepEqual(readFileSync(cli), readFileSync(desktop));
    run(dir, "uninstall");
    if (scenario === "foreign") {
      assert.equal(readFileSync(cli, "utf8"), "foreign");
      assert.ok(!existsSync(join(dir, "calls.txt")));
    } else {
      assert.ok(!existsSync(cli));
      assert.deepEqual(log(dir), scenario === "fresh" ? [register, unregister] : [register]);
    }
  }
  for (const action of ["install", "update"]) {
    const dir = prepare("retry-" + action);
    run(dir, "install", 1);
    run(dir, action);
    run(dir, "update");
    run(dir, "uninstall");
    assert.deepEqual(log(dir), [register, register, unregister], action);
  }
  for (const scenario of ["owned", "manual", "failed-cleanup"]) {
    const old = prepare("old-" + scenario);
    const dir = prepare("new-" + scenario);
    run(old, "install", scenario === "manual" ? 2 : 0);
    // Both installations see the same uninstall key. Do not rely on the old EXE.
    copyFileSync(join(old, "state.ini"), join(dir, "state.ini"));
    rmSync(join(old, "Sotto.exe"));
    if (scenario === "failed-cleanup") {
      run(dir, "install", 1);
      assert.deepEqual(log(dir), [unregister]);
      const state = readFileSync(join(dir, "state.ini"), "utf8");
      assert.match(state, /SottoCliPathBin=.*old-failed-cleanup\\bin/);
      assert.match(state, /SottoCliBin=.*new-failed-cleanup\\bin/);
    }
    run(dir, "install");
    run(dir, "update");
    run(dir, "uninstall");
    const cleanup = scenario === "manual" ? [] : [unregister];
    if (scenario === "failed-cleanup") cleanup.push(unregister);
    assert.deepEqual(log(dir), [...cleanup, register, unregister], scenario);
  }
  console.log("CLI installation, retry, relocation, conflict and removal checks passed");
}

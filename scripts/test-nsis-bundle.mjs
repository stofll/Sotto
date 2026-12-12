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
  writeFileSync(config, JSON.stringify({
    productName: "Sotto NSIS fixture", identifier: "com.sotto.nsis-fixture",
    build: { beforeBundleCommand: "" },
    bundle: { createUpdaterArtifacts: false, resources: [], windows: {
      nsis: { compression: "none", installerHooks: join(installer, "hooks.nsh") },
    } },
  }));
  const env = { ...process.env, CARGO_TARGET_DIR: target };
  delete env.CARGO_BUILD_TARGET;
  delete env.TAURI_SIGNING_PRIVATE_KEY;
  delete env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
  execFileSync(process.execPath, [join(root, "desktop/node_modules/@tauri-apps/cli/tauri.js"), "bundle", "--bundles", "nsis", "--config", config], {
    cwd: join(root, "desktop"), env, stdio: "inherit",
  });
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
  if (!resolve(temporary).startsWith(resolve(tmpdir()) + sep)) throw new Error("Unexpected temporary directory");
  rmSync(temporary, { recursive: true, force: true });
}

// Exercise the same NSIS macros against an INI file and a logging stand-in for the app.
// Do not broadcast environment changes or run the actual installer on the test machine.
function testCliHooks(nsis, installer, desktop) {
  const hooks = readFileSync(join(installer, "cli.nsh"), "utf8")
    .replaceAll('ReadRegStr $0 SHCTX "${UNINSTKEY}"', 'ReadINIStr $0 "$INSTDIR\\state.ini" "Setup"')
    .replaceAll('ReadRegDWORD $0 SHCTX "${UNINSTKEY}"', 'ReadINIStr $0 "$INSTDIR\\state.ini" "Setup"')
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
  \${If} $0 == "uninstall"
    !insertmacro SottoUninstallCli
  \${Else}
    !insertmacro SottoInstallCli
  \${EndIf}
SectionEnd
`);
  execFileSync(nsis, ["-V2", "-INPUTCHARSET", "UTF8", fixture], { stdio: "inherit" });
  for (const scenario of ["fresh", "existing-path", "foreign"]) {
    const dir = join(installer, scenario);
    mkdirSync(join(dir, "bin"), { recursive: true });
    copyFileSync(desktop, join(dir, "Sotto.exe"));
    const cli = join(dir, "bin/sotto.exe");
    const calls = join(dir, "calls.txt");
    const run = (action) => execFileSync(runner, [`/D=${dir}`], {
      env: { ...process.env, SOTTO_TEST_CLI_ACTION: action,
        SOTTO_TEST_CLI_RESULT: scenario === "existing-path" ? "2" : "0" },
    });
    if (scenario === "foreign") writeFileSync(cli, "foreign");
    run("install");
    if (scenario !== "foreign") {
      assert.deepEqual(readFileSync(cli), readFileSync(desktop));
      writeFileSync(cli, "old version");
    }
    run("update");
    if (scenario !== "foreign") assert.deepEqual(readFileSync(cli), readFileSync(desktop));
    run("uninstall");
    if (scenario === "foreign") {
      assert.equal(readFileSync(cli, "utf8"), "foreign");
      assert.ok(!existsSync(calls));
    } else {
      assert.ok(!existsSync(cli));
      const expected = ["--register-cli-path"];
      if (scenario === "fresh") expected.push("--unregister-cli-path");
      assert.deepEqual(readFileSync(calls, "utf8").trim().split(/\r?\n/), expected);
    }
  }
  console.log("CLI installation, update, conflict and removal checks passed");
}

import { execFileSync } from "node:child_process";
import { copyFileSync, lstatSync, mkdirSync, mkdtempDisposableSync, renameSync } from "node:fs";
import { dirname, extname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const native = fileURLToPath(new URL("../desktop/src-tauri/", import.meta.url));
const { values } = parseArgs({ options: { release: { type: "boolean" }, bundle: { type: "boolean" } } });
const args = ["build", "--locked", "-p", "sottoctl", "--message-format=json-render-diagnostics"];
if (values.release || (values.bundle && process.env.TAURI_ENV_DEBUG !== "true")) args.push("--release");

const output = execFileSync("cargo", args, {
  cwd: native,
  encoding: "utf8",
  stdio: ["ignore", "pipe", "inherit"],
});
const artifact = output.trim().split("\n").map(line => JSON.parse(line)).find(
  item => item.reason === "compiler-artifact" && item.target.name === "sottoctl" && item.executable,
);
if (!artifact) throw new Error("Cargo did not report the CLI executable");

// A sibling named sotto would overwrite Sotto on case-insensitive filesystems.
const source = artifact.executable;
function stage(dir, sign = false) {
  mkdirSync(dir, { recursive: true });
  if (!lstatSync(dir).isDirectory()) throw new Error("The CLI bin directory must not be a link");
  const name = "sotto" + extname(source);
  using staging = mkdtempDisposableSync(join(dir, ".sotto-"));
  const staged = join(staging.path, name);
  copyFileSync(source, staged);
  if (sign) {
    // Tauri copies macOS.files without signing nested helpers. Sign before the outer app.
    const identity = process.env.APPLE_SIGNING_IDENTITY || "-";
    execFileSync("/usr/bin/codesign", ["--force", "--sign", identity, "--options", "runtime", staged],
      { stdio: "inherit" });
  }
  const destination = join(dir, name);
  renameSync(staged, destination);
  console.log(destination);
}

stage(join(dirname(source), "bin"));
if (values.bundle) stage(join(native, ".tauri-native", "cli"), process.platform === "darwin");

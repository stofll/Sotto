import { execFileSync } from "node:child_process";
import { copyFileSync, lstatSync, mkdirSync, mkdtempDisposableSync, renameSync } from "node:fs";
import { dirname, extname, join } from "node:path";
import { parseArgs } from "node:util";

const { values } = parseArgs({ options: { release: { type: "boolean" } } });
const args = ["build", "--locked", "-p", "sottoctl", "--message-format=json-render-diagnostics"];
if (values.release) args.push("--release");

const output = execFileSync("cargo", args, {
  cwd: new URL("../desktop/src-tauri/", import.meta.url),
  encoding: "utf8",
  stdio: ["ignore", "pipe", "inherit"],
});
const artifact = output.trim().split("\n").map(line => JSON.parse(line)).find(
  item => item.reason === "compiler-artifact" && item.target.name === "sottoctl" && item.executable,
);
if (!artifact) throw new Error("Cargo did not report the CLI executable");

// A sibling named sotto would overwrite Sotto on case-insensitive filesystems.
const source = artifact.executable;
const bin = join(dirname(source), "bin");
mkdirSync(bin, { recursive: true });
if (!lstatSync(bin).isDirectory()) throw new Error("The CLI bin directory must not be a link");
const destination = join(bin, "sotto" + extname(source));
using staging = mkdtempDisposableSync(join(bin, ".sotto-"));
const staged = join(staging.path, "cli");
copyFileSync(source, staged);
renameSync(staged, destination);
console.log(destination);

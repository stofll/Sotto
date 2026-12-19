// Reconciles the keys in the code with the dictionary and hunts for Cyrillic
// left outside t().
//
// Needed because the key here is the Russian text itself: editing the copy
// silently breaks the link to the translation, and without a check that surfaces
// for the user rather than in CI.
//
//   bun check-i18n.mjs          — report, non-zero exit when any are missing
//   bun check-i18n.mjs --keys   — rewrite src/i18n/keys.json
import ts from "typescript";
import fs from "node:fs";
import path from "node:path";

const CYR = /[А-Яа-яЁё]/;
const root = "src";

// Files whose Cyrillic belongs entirely to the language of speech, not the UI.
const SPEECH_DOMAIN_FILES = new Set(["pages/aiShared.ts"]);

// A pinpoint exception written in the code itself. Needed where one and the
// same string cannot be judged by its text: the right-hand side of a ready-made
// replacement rule is a Russian word that is not translated.
const IGNORE_MARKER = "i18n-ignore";

function walkFiles(dir, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walkFiles(p, out);
    else if (/\.tsx?$/.test(e.name) && !/\.test\.tsx?$/.test(e.name)) out.push(p);
  }
  return out;
}

const used = new Set();
const plurals = new Set();
const bare = [];

for (const file of walkFiles(root)) {
  const rel = path.relative(root, file).replace(/\\/g, "/");
  if (rel.startsWith("i18n/")) continue;
  const speechDomain = SPEECH_DOMAIN_FILES.has(rel);
  const text = fs.readFileSync(file, "utf8");
  const lines = text.split("\n").map((l) => l.replace(/\r$/, ""));
  const src = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  // The marker applies to its own line and the next one — so it works both at
  // the end of a line and as a standalone comment above a block.
  const ignored = (line) =>
    (lines[line - 1] ?? "").includes(IGNORE_MARKER) || (lines[line - 2] ?? "").includes(IGNORE_MARKER);

  const visit = (node) => {
    if (ts.isCallExpression(node)) {
      const fn = node.expression.getText(src);
      const [first, second] = node.arguments;
      if (fn === "t" && first && ts.isStringLiteralLike(first)) {
        used.add(first.text);
        ts.forEachChild(node, visit);
        return;
      }
      // tPlural(count, ["одна", "две", "пять"]) — the key is joined with |
      if (fn === "tPlural" && second && ts.isArrayLiteralExpression(second)) {
        const forms = second.elements.filter(ts.isStringLiteralLike).map((e) => e.text);
        if (forms.length === 3) {
          used.add(forms.join("|"));
          plurals.add(forms.join("|"));
        }
        ts.forEachChild(node, visit);
        return;
      }
    }
    // Cyrillic outside t(): either it was forgotten, or it is speech language.
    if (ts.isStringLiteralLike(node) && CYR.test(node.text)) {
      const inT =
        ts.isCallExpression(node.parent) &&
        ["t", "tPlural"].includes(node.parent.expression.getText(src));
      const inTPluralArray =
        ts.isArrayLiteralExpression(node.parent) &&
        ts.isCallExpression(node.parent.parent) &&
        node.parent.parent.expression.getText(src) === "tPlural";
      const line = src.getLineAndCharacterOfPosition(node.getStart(src)).line + 1;
      if (!inT && !inTPluralArray && !speechDomain && !ignored(line)) {
        bare.push({ file: rel, line, text: node.text.slice(0, 55) });
      }
    }
    if (ts.isJsxText(node) && CYR.test(node.text.trim())) {
      bare.push({ file: rel, line: src.getLineAndCharacterOfPosition(node.getStart(src)).line + 1, text: node.text.trim().slice(0, 55) });
    }
    ts.forEachChild(node, visit);
  };
  visit(src);
}

if (process.argv.includes("--keys")) {
  const sorted = [...used].sort((a, b) => a.localeCompare(b, "ru"));
  fs.writeFileSync("src/i18n/keys.json", JSON.stringify(sorted, null, 2) + "\n", "utf8");
  console.log(`keys.json rewritten: ${sorted.length}`);
}

const indexed = JSON.parse(fs.readFileSync("src/i18n/keys.json", "utf8"));
const staleIndex = indexed.length !== used.size || new Set(indexed).size !== used.size || indexed.some((key) => !used.has(key));
if (staleIndex) console.error("keys.json is stale. Run cargo xtask i18n --keys from the repository root or bun run i18n:keys from desktop/.");

// Parse the dictionary without executing it. Comments and whitespace between
// a plural key and its value have no effect on the initializer's type.
const enSource = ts.createSourceFile("en.ts", fs.readFileSync("src/i18n/en.ts", "utf8"), ts.ScriptTarget.Latest);
const translated = new Set();
const english = Object.create(null);
for (const statement of enSource.statements) {
  if (!ts.isVariableStatement(statement)) continue;
  for (const { name, initializer } of statement.declarationList.declarations) {
    if (!ts.isIdentifier(name) || name.text !== "en" || !initializer || !ts.isObjectLiteralExpression(initializer)) continue;
    for (const property of initializer.properties) {
      if (!ts.isPropertyAssignment(property) || !ts.isStringLiteralLike(property.name)) continue;
      const key = property.name.text;
      if (plurals.has(key) && !ts.isArrayLiteralExpression(property.initializer)) {
        console.error(`Expected an array of plural forms for ${key}`);
        continue;
      }
      translated.add(key);
      const value = property.initializer;
      english[key] = ts.isArrayLiteralExpression(value) ? value.elements.map(item => item.text) : value.text;
    }
  }
}

const missing = [...used].filter((k) => !translated.has(k)).sort((a, b) => a.localeCompare(b, "ru"));
const stale = [...translated].filter((k) => !used.has(k)).sort((a, b) => a.localeCompare(b, "ru"));

console.log(`keys in code:      ${used.size}`);
console.log(`translated:        ${translated.size}`);
console.log(`untranslated:      ${missing.length}`);
console.log(`stale in en:       ${stale.length}`);
console.log(`Cyrillic outside t(): ${bare.length}`);

if (missing.length) {
  console.log("\nwithout a translation:");
  for (const k of missing) console.log(`  ${JSON.stringify(k)}`);
}
if (stale.length) {
  console.log("\ntranslated, but no key in code (was the copy edited after translation?):");
  for (const k of stale) console.log(`  ${JSON.stringify(k)}`);
}
if (bare.length) {
  console.log("\nCyrillic outside t():");
  for (const b of bare) console.log(`  ${b.file}:${b.line} ${JSON.stringify(b.text)}`);
}

const { LOCALES } = await import("./src/i18n/index.ts");
const placeholders = (s) => (s.match(/\{\w+\}/g) ?? []).sort().join(",");
// Literal commands, file formats and API field names are copied by users.
const technical = [
  /⌘V|Ctrl\+V|--toggle-dictation|https?:\/\/(?:api\.example\.com\/v1)?|UTF-8|\bWAV\b|пул реквест/g,
  /\/v1\/models|claude-\*|gemini-3\.5-transcribe|scribe_v2|MAI-Transcribe|qwen3\.6-plus|<dictation>/g,
  /\b(?:replacement_rules|base_url|usage_count|true|false)\b/g,
];
function requiredLiterals(key) {
  const tokens = technical.flatMap(pattern => key.match(pattern) ?? []);
  if (key.startsWith("э-э, ммм,")) tokens.push("э-э", "ммм", "uh", "umm");
  if (key.startsWith("Поле ") || key.startsWith("JSON словаря ") || key.startsWith("В JSON словаря ")) {
    tokens.push(...key.match(/\b(?:id|find|replace|match|kind|word|phrase|contains|regex|rule|template|version|name|description|words)\b/g) ?? []);
  }
  return tokens;
}
function validateText(tag, key, text, expected) {
  if (typeof text !== "string" || !text.trim() || /[▁�]|<unk>/.test(text)) return "empty or broken text";
  if (placeholders(text) !== expected) return "placeholder mismatch";
  const missing = requiredLiterals(key).filter(token => !text.includes(token));
  if (missing.length) return "missing " + missing.join(", ");
  if (tag !== "uk" && tag !== "en" && /[А-Яа-яЁё]/.test(text) && !/[А-Яа-яЁё]/.test(String(english[key]))) {
    return "unexpected Cyrillic";
  }
}
let invalid = 0;
const locales = LOCALES.filter(tag => tag !== "ru");
for (const tag of locales) {
  const dict = tag === "en" ? english : JSON.parse(fs.readFileSync(`src/i18n/locales/${tag}.json`, "utf8"));
  let errors = 0;
  function report(key, reason) {
    invalid++;
    if (errors++ < 10) console.error(`${tag}: ${reason} for ${key}`);
  }
  const forms = ["uk", "pl", "cs", "ro"].includes(tag) ? 3 :
    ["tr", "zh-Hans", "zh-Hant", "ja", "ko"].includes(tag) ? 1 : 2;
  for (const key of new Set([...used, ...Object.keys(dict)])) {
    const value = dict[key];
    const plural = plurals.has(key);
    const expected = placeholders(plural ? key.split("|")[0] : key);
    if (!used.has(key) || plural !== Array.isArray(value) || (plural && value.length !== forms)) {
      report(key, "stale key or wrong plural forms");
      continue;
    }
    for (const text of [value].flat()) {
      const reason = validateText(tag, key, text, expected);
      if (reason) report(key, reason);
    }
  }
  if (tag === "en") continue;
  const native = JSON.parse(fs.readFileSync(`src-tauri/src/ui_text/${tag}.json`, "utf8"));
  for (const [key, text] of Object.entries(native)) {
    const reason = validateText(tag, key, text, placeholders(key));
    if (reason) report(key, reason);
  }
}
console.log(`Translation languages: ${locales.length}, invalid translations: ${invalid}`);
process.exit(missing.length || stale.length || bare.length || staleIndex || invalid ? 1 : 0);

// Architectural, design-token, and cross-language timing invariants enforced
// mechanically so they do not depend on prose reminders in AGENTS.md or docs/.

import ts from "typescript";
import { describe, expect, expectTypeOf, it } from "vitest";
import type { CardStyle } from "./components/Shell";
import overlayRs from "../src-tauri/src/overlay.rs?raw";
import { DISSOLVE_MS } from "./overlay/shellDissolve";

// Vitest stubs `.css` imports even with `?raw` when `css` processing is off,
// so read the stylesheet sources directly via Node/Bun's built-in `node:fs`.
const fs = (globalThis as unknown as {
  process: { getBuiltinModule(id: string): { readFileSync(path: URL, encoding: "utf8"): string } };
}).process.getBuiltinModule("node:fs");
const stylesCss = fs.readFileSync(new URL("./styles.css", import.meta.url), "utf8");
const overlayCss = fs.readFileSync(new URL("./overlay/overlay.css", import.meta.url), "utf8");
const overlaySceneCss = fs.readFileSync(new URL("./overlay/overlayScene.css", import.meta.url), "utf8");

const frontendSources = import.meta.glob("./**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

const IMPORT_SPECIFIER =
  /\bfrom\s*["']([^"']+)["']|\bimport\s*\(\s*["']([^"']+)["']\s*\)|\bimport\s+["']([^"']+)["']/g;

const nonTestSources = new Map(
  Object.entries(frontendSources)
    .filter(([path]) => !/\.test\.tsx?$/.test(path) && !path.endsWith(".d.ts"))
    .map(([path, text]) => [path.replace(/^\.\//, ""), text]),
);

function normalize(path: string): string | undefined {
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (!parts.length) return undefined;
      parts.pop();
    } else {
      parts.push(part);
    }
  }
  return parts.join("/");
}

function resolveImport(from: string, specifier: string): string | undefined {
  if (!specifier.startsWith(".")) return undefined;
  const dir = from.includes("/") ? from.slice(0, from.lastIndexOf("/")) : "";
  const base = normalize(dir ? `${dir}/${specifier}` : specifier);
  if (base === undefined) return undefined;
  return [base, `${base}.ts`, `${base}.tsx`, `${base}/index.ts`, `${base}/index.tsx`].find(
    (candidate) => nonTestSources.has(candidate),
  );
}

function reachableFrom(entry: string): Set<string> {
  const seen = new Set<string>();
  const pending = [entry];
  while (pending.length) {
    const mod = pending.pop()!;
    if (seen.has(mod)) continue;
    const text = nonTestSources.get(mod);
    expect(text, `module ${mod} not found`).toBeDefined();
    seen.add(mod);
    for (const match of text!.matchAll(IMPORT_SPECIFIER)) {
      const target = resolveImport(mod, match[1] ?? match[2] ?? match[3]);
      if (target) pending.push(target);
    }
  }
  return seen;
}

function extractCssBlock(css: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = css.replace(/\r\n/g, "\n").match(new RegExp(`^${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`, "m"));
  expect(match, `CSS block '${selector}' not found`).not.toBeNull();
  return match![1].replace(/\/\*[\s\S]*?\*\//g, "");
}

function parseCustomProps(block: string): Array<[string, string]> {
  return [...block.matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/gi)].map((m) => [m[1], m[2].trim()]);
}

function cssDurationToMs(raw: string): number {
  const match = raw.trim().match(/^(\d*\.?\d+)(ms|s)$/);
  expect(match, `unparsed CSS duration '${raw}'`).not.toBeNull();
  const value = Number(match![1]);
  return match![2] === "s" ? value * 1000 : value;
}

// Named event imports such as emit are allowed. Namespace and dynamic imports
// also expose listen, so keep those inside the bridge.
function importsTauriIpc(file: string, text: string): boolean {
  if (!text.includes("@tauri-apps/api/")) return false;
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest);
  function visit(node: ts.Node): boolean {
    if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) {
      const specifier = node.moduleSpecifier;
      if (!specifier || !ts.isStringLiteral(specifier)) return false;
      if (specifier.text === "@tauri-apps/api/core") return true;
      if (specifier.text !== "@tauri-apps/api/event") return false;
      const bindings = ts.isImportDeclaration(node) ? node.importClause?.namedBindings : node.exportClause;
      return !bindings || !("elements" in bindings) ||
        bindings.elements.some(item => (item.propertyName ?? item.name).text === "listen");
    }
    if (ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword) {
      const specifier = node.arguments[0];
      return !!specifier && ts.isStringLiteralLike(specifier) &&
        (specifier.text === "@tauri-apps/api/core" || specifier.text === "@tauri-apps/api/event");
    }
    return ts.forEachChild(node, visit) ?? false;
  }
  return visit(source);
}

describe("frontend architectural boundaries", () => {
  it("detects direct Tauri IPC even through aliases, namespaces and lazy imports", () => {
    for (const code of [
      'import { listen as on } from "@tauri-apps/api/event"',
      'import * as events from "@tauri-apps/api/event"; events.listen("ready", handler)',
      '(await import("@tauri-apps/api/core")).invoke("app_version")',
      'const { listen } = await import("@tauri-apps/api/event")',
    ]) expect(importsTauriIpc("probe.ts", code), code).toBe(true);
    expect(importsTauriIpc("probe.ts", 'import { emit } from "@tauri-apps/api/event"')).toBe(false);
  });

  it("routes all Tauri invoke and listen calls through desktop/src/bridge/", () => {
    const violations: string[] = [];
    for (const [file, text] of nonTestSources) {
      if (file.startsWith("bridge/")) continue;
      if (importsTauriIpc(file, text)) {
        violations.push(`${file}: use bridge/invoke, bridge/rustInvoke or bridge/events for Tauri IPC`);
      }
    }
    expect(violations).toEqual([]);
  });

  it("never reintroduces the legacy Python sidecar RPC in the frontend", () => {
    // Split the literal so the repo-wide CI grep gate on desktop/src/ does not match this test itself.
    const legacyRpc = ["sidecar", "invoke"].join("_");
    const hits = [...nonTestSources.entries()]
      .filter(([, text]) => text.includes(legacyRpc))
      .map(([file]) => file);
    expect(hits).toEqual([]);
  });

  it("keeps the overlay entry point isolated from settings, onboarding, and setup UI", () => {
    const overlayModules = reachableFrom("overlay/main.tsx");
    const forbidden = [...overlayModules].filter(
      (file) =>
        file === "MainWindow.tsx" ||
        file.startsWith("onboarding/") ||
        file.startsWith("installer/") ||
        (file.startsWith("pages/") && file.endsWith(".tsx")),
    );
    expect(forbidden).toEqual([]);
  });

  it("names modules by domain responsibility rather than generic utils/helpers buckets", () => {
    const generic = [...nonTestSources.keys()].filter((file) => {
      const base = file.split("/").pop() ?? file;
      return /(^|[-_.])(utils?|helpers?)(\.|$)/i.test(base);
    });
    expect(generic).toEqual([]);
  });

  it("never applies inline padding styles to Card or .card elements", () => {
    const style = { opacity: 0.8, padding: 24 };
    expectTypeOf(style).not.toExtend<CardStyle>();
    expectTypeOf({ ...style, paddingBlockStart: 8 }).not.toExtend<CardStyle>();
    expectTypeOf({ opacity: 0.8 }).toExtend<CardStyle>();
    const violations: string[] = [];
    for (const [file, text] of nonTestSources) {
      for (const match of text.matchAll(/<(?:Card\b[^>]*|section\b[^>]*className="[^"]*\bcard\b[^"]*"[^>]*)style=\{\{([^}]*)\}\}/g)) {
        if (/\bpadding(?:Top|Right|Bottom|Left|Block|Inline)?\s*:/.test(match[1])) {
          violations.push(`${file}: inline padding on Card/.card (${match[1].trim()})`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("builds Notice and Banner components with the shared Card primitive", () => {
    const violations: string[] = [];
    for (const [file, text] of nonTestSources) {
      if (!/(?:Notice|Banner)\.tsx$/.test(file)) continue;
      if (!/<Card\b/.test(text)) {
        violations.push(`${file}: Notice/Banner components must render using <Card> rather than custom bordered containers`);
      }
    }
    expect(violations).toEqual([]);
  });

  it("uses <Card> for new card sections rather than raw <section className=\"card\">", () => {
    // Existing callers frozen here; new card surfaces must use <Card pad="..."> from components/Shell.tsx.
    const LEGACY_RAW_CARD_SECTIONS = new Set([
      "components/Foldable.tsx",
      "pages/IntegrationsPage.tsx",
      "pages/ModelsPage.tsx",
      "pages/StatsPage.tsx",
    ]);
    const violations: string[] = [];
    for (const [file, text] of nonTestSources) {
      if (LEGACY_RAW_CARD_SECTIONS.has(file)) continue;
      if (/<section\b[^>]*className="[^"]*\bcard\b[^"]*"/.test(text)) {
        violations.push(`${file}: use <Card> from components/Shell.tsx instead of raw <section className="card">`);
      }
    }
    expect(violations).toEqual([]);
  });

  it("defaults component event subscriptions to bridge/events.subscribe instead of async on", () => {
    // Callers that intentionally await listener registration or span the full webview lifetime.
    const ALLOWED_ASYNC_ON = new Set([
      "MainWindow.tsx",
      "pages/settings/CaptureSection.tsx",
      "pages/useFileTranscription.ts",
    ]);
    const violations: string[] = [];
    for (const [file, text] of nonTestSources) {
      if (file.startsWith("bridge/") || ALLOWED_ASYNC_ON.has(file)) continue;
      if (/import\s*\{[^}]*\bon\b[^}]*\}\s*from\s*["'][^"']*bridge(?:\/events)?["']/.test(text)) {
        violations.push(`${file}: prefer bridge/events.subscribe for synchronous unmount cleanup`);
      }
    }
    expect(violations).toEqual([]);
  });
});

describe("design tokens (one name per value)", () => {
  // Startup fallback before applyAccent computes contrast-adjusted text;
  // [data-theme="light"] overrides it with a color-mix expression.
  const ALLOWED_ROOT_ALIASES = new Set(["--accent-text"]);

  const rootProps = parseCustomProps(extractCssBlock(stylesCss, ":root"));
  const lightProps = parseCustomProps(extractCssBlock(stylesCss, '[data-theme="light"]'));

  it("declares each token once in :root without pure var(--other) aliases", () => {
    const seen = new Set<string>();
    const dupes: string[] = [];
    const aliases: string[] = [];
    for (const [name, value] of rootProps) {
      if (seen.has(name)) dupes.push(name);
      seen.add(name);
      if (/^var\(--[a-z0-9-]+\)$/i.test(value) && !ALLOWED_ROOT_ALIASES.has(name)) {
        aliases.push(`${name}: ${value}`);
      }
    }
    expect(dupes).toEqual([]);
    expect(aliases).toEqual([]);
  });

  it("overrides only existing :root tokens in [data-theme=\"light\"] without aliases", () => {
    const rootNames = new Set(rootProps.map(([name]) => name));
    const unknown: string[] = [];
    const aliases: string[] = [];
    for (const [name, value] of lightProps) {
      if (!rootNames.has(name)) unknown.push(name);
      if (/^var\(--[a-z0-9-]+\)$/i.test(value)) aliases.push(`${name}: ${value}`);
    }
    expect(unknown).toEqual([]);
    expect(aliases).toEqual([]);
  });
});

describe("overlay native timing parity", () => {
  const leaveMatch = overlayRs.match(/const\s+LEAVE_DURATION\s*:\s*Duration\s*=\s*Duration::from_millis\((\d+)\)/);
  expect(leaveMatch, "LEAVE_DURATION not found in overlay.rs").not.toBeNull();
  const leaveDurationMs = Number(leaveMatch![1]);

  it("keeps every overlay exit animation within native LEAVE_DURATION", () => {
    expect(DISSOLVE_MS).toBeLessThanOrEqual(leaveDurationMs);

    const outDurations = [...overlaySceneCss.matchAll(/--out-d\s*:\s*([^;]+);/g)].map((m) =>
      cssDurationToMs(m[1]),
    );
    expect(outDurations.length).toBeGreaterThan(0);
    for (const ms of outDurations) {
      expect(ms).toBeLessThanOrEqual(leaveDurationMs);
    }

    const legacyShellRule = overlayCss.match(/\.overlay-shell\s*\{[\s\S]*?transition:\s*([^;]+);/);
    expect(legacyShellRule, ".overlay-shell transition not found").not.toBeNull();
    const legacyDurations = [...legacyShellRule![1].matchAll(/(\d*\.?\d+(?:ms|s))\b/g)].map((m) =>
      cssDurationToMs(m[1]),
    );
    expect(legacyDurations.length).toBeGreaterThan(0);
    for (const ms of legacyDurations) {
      expect(ms).toBeLessThanOrEqual(leaveDurationMs);
    }
  });
});

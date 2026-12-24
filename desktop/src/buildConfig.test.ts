// Guards on the Vite configuration that no build output reveals: a variable
// exposed to the client appears in a bundle only once some code reads
// `import.meta.env`, and an unset debug flag builds without complaint.

import { describe, expect, it } from "vitest";
import viteConfig from "../vite.config.ts?raw";
import tauriConfRaw from "../src-tauri/tauri.conf.json?raw";

function parseCsp(csp: string): Map<string, string[]> {
  const directives = new Map<string, string[]>();
  for (const part of csp.split(";")) {
    const tokens = part.trim().split(/\s+/).filter(Boolean);
    if (tokens.length > 0) directives.set(tokens[0], tokens.slice(1));
  }
  return directives;
}

describe("Vite build configuration", () => {
  it("exposes only VITE_ and TAURI_ENV_ variables to the client", () => {
    const declaration = viteConfig.match(/envPrefix:\s*\[([^\]]*)\]/);
    expect(declaration, "envPrefix not found").not.toBeNull();
    const prefixes = [...declaration![1].matchAll(/["'`]([^"'`]+)["'`]/g)].map((m) => m[1]);
    expect(prefixes.length).toBeGreaterThan(0);
    // "TAURI_" alone would include TAURI_SIGNING_PRIVATE_KEY and its password.
    for (const prefix of prefixes) {
      expect(prefix === "VITE_" || prefix.startsWith("TAURI_ENV_"), prefix).toBe(true);
    }
  });

  it("reads the Tauri 2 build variables", () => {
    // Tauri 1 names, which the Tauri 2 CLI no longer sets.
    expect(viteConfig).not.toMatch(/\bTAURI_(PLATFORM|DEBUG|ARCH|FAMILY)\b/);
    expect(viteConfig).toMatch(/TAURI_ENV_DEBUG === "true"/);
  });
});

describe("Tauri security configuration", () => {
  const tauriConf = JSON.parse(tauriConfRaw) as {
    app?: { security?: { csp?: string } };
    plugins?: { updater?: { requireSignedVersion?: boolean; pubkey?: string } };
  };

  it("keeps script-src closed and confines connect-src to Tauri IPC", () => {
    const csp = tauriConf.app?.security?.csp ?? "";
    const directives = parseCsp(csp);
    expect(directives.get("script-src")).toEqual(["'self'"]);
    expect(directives.get("connect-src")).toEqual(["'self'", "ipc:", "http://ipc.localhost"]);
  });

  it("requires signed updater versions with a pinned public key", () => {
    expect(tauriConf.plugins?.updater?.requireSignedVersion).toBe(true);
    expect(tauriConf.plugins?.updater?.pubkey?.trim().length).toBeGreaterThan(20);
  });
});

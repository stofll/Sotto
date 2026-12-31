import { existsSync, readFileSync } from "node:fs";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

// The glow lab is a manual dev page. Its harness is not a public asset:
// anything in `public/` is copied into the packaged app.
function devOnlyHarness(): Plugin {
  const harness = fileURLToPath(new URL("./overlay-lab-harness.js", import.meta.url));
  return {
    name: "dev-only-harness",
    apply: "serve",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if (req.url?.split("?")[0] !== "/sotto-harness.js" || !existsSync(harness)) {
          next();
          return;
        }
        res.setHeader("Content-Type", "text/javascript; charset=utf-8");
        res.end(readFileSync(harness));
      });
    },
  };
}

function testImmutableDevCache(): Plugin {
  return {
    name: "test-immutable-dev-cache",
    apply: "serve",
    configureServer(server) {
      if (process.env.SOTTO_VITE_IMMUTABLE_DEV !== "1") return;
      server.middlewares.use((req, res, next) => {
        const path = req.url?.split("?")[0] ?? "";
        if (path && path !== "/" && !path.endsWith(".html")) {
          const origWriteHead = res.writeHead.bind(res);
          res.writeHead = ((statusCode: number, ...args: unknown[]) => {
            if (statusCode >= 200 && statusCode < 400) {
              res.setHeader("Cache-Control", "public, max-age=3600");
            }
            return (origWriteHead as (...a: unknown[]) => typeof res)(statusCode, ...args);
          }) as typeof res.writeHead;
        }
        next();
      });
    },
  };
}

export default defineConfig(async () => ({
  plugins: [devOnlyHarness(), testImmutableDevCache(), react()],
  // Browser tests give each dev server its own dependency cache.
  cacheDir: process.env.SOTTO_VITE_CACHE_DIR,
  clearScreen: false,
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    // Cargo outputs can have tens of thousands of files. Tauri watches Rust separately.
    watch: { ignored: ["**/src-tauri/target/**"] },
  },
  // Only the variables the Tauri CLI sets for the frontend build. A bare
  // "TAURI_" prefix would also expose TAURI_SIGNING_PRIVATE_KEY and its
  // password, which the release build has in the same environment.
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome105" : "es2022",
    minify: process.env.TAURI_ENV_DEBUG === "true" ? false : "esbuild",
    sourcemap: process.env.TAURI_ENV_DEBUG === "true",
    modulePreload: {
      // WebKit retains a failed modulepreload across reloads. Let import()
      // fetch the lazy entry itself so Reload can retry; still preload its
      // dependencies and every HTML entry's startup graph.
      resolveDependencies: (file, dependencies, context) => context.hostType === "js"
        ? dependencies.filter((dependency) => dependency !== file)
        : dependencies,
    },
    // Separate entry points keep the overlay pill from loading the settings screen:
    // 535 KB for a window that shows a single line of text. Splitting by entry
    // leaves only react and the shared modules (bridge, i18n, styles.css) common.
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("index.html", import.meta.url)),
        overlay: fileURLToPath(new URL("overlay.html", import.meta.url)),
      },
    },
  },
}));

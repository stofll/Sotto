# Sotto website

Static Astro landing page for [Sotto](https://github.com/stofll/Sotto) (`https://sotto.today`), deployed to Cloudflare Workers Static Assets.

`site/` has its own `bun.lock` and is intentionally excluded from the `desktop/` workspace so copy edits never touch app dependencies or trigger the three-OS Rust matrix (`.github/workflows/rust-ci.yml` skips app jobs on `site/`-only PRs via `if:` so required status checks still pass; `.github/workflows/site.yml` runs on `site/**`, native `model.rs`, and app overlay sources).

## Commands

Use the Bun version in `../.bun-version`:

```bash
bun install --frozen-lockfile
bun run dev         # http://localhost:4321
bun run typecheck   # astro check (enforces EN/RU i18n parity via src/i18n/types.ts)
bun run build       # static output in dist/
bun run test        # after build: native catalog parity, headers/CSP, sitemap, FAQ, llms.txt
bun run brand       # re-copy icons from desktop/src-tauri/icons/icon-source-1024.png
bun run og          # regenerate localized social images (uses static 400/600 Golos Text)
```

Browser checks (from repo root, with `bun run dev` or `bun run preview` running):

```bash
SOTTO_SITE_URL=http://127.0.0.1:4321 uv run --locked --project tests/ui pytest tests/ui/test_site_browser.py --browser chromium
```

## Stable release and main

The landing page describes the latest stable build. Repository guides follow main and mark unreleased behavior. Production resolves the stable tag once, downloads that tag’s native model manifest into the runner’s temporary directory, verifies the release asset filenames during build, and runs the published-site tests (`headers`, `release`, `search`) before deploying. `src/data/published-models.ts` derives the published model list, sizes, TinyASR pack count, and live-draft flags from that manifest so unreleased catalog edits on main do not leak to production or block deploys. A beta publication leaves the stable tag unchanged.

To reproduce the release check, set `SOTTO_STABLE_MODEL_RS` to an absolute path containing the output of `git show <stable-tag>:desktop/src-tauri/src/model.rs` and `SOTTO_RELEASE_METADATA` to `gh api repos/stofll/Sotto/releases/latest --jq '{tag_name, published_at, asset_names: [.assets[].name]}'`. Run `bun run build` and `bun test tests/headers.test.mjs tests/release.test.mjs tests/search.test.mjs` with both variables set. Without a manifest, local previews omit TinyASR drafts and `bun run test` checks the working tree catalog. Check both locales before release.

## Key invariants

- **Platforms:** `src/data/platforms.ts` defines supported packages and labels for download cards, detection, summaries and structured data. Deployment checks filenames against GitHub release assets. Preserve GitHub fallback links when the API fails or JavaScript is unavailable.
- **Single sources of truth:** `src/data/product.ts` mirrors [`desktop/src-tauri/src/model.rs`](../desktop/src-tauri/src/model.rs) (verified by `bun run test`); `src/data/capabilities.ts` mirrors app formats; `desktop/src-tauri/icons/icon-source-1024.png` is the only icon source (`bun run brand`); `src/i18n/` feeds both visible copy, FAQ structured data, and `/llms.txt` / `/ru/llms.txt` (keep FAQ IDs stable).
- **Live app overlay island:** `src/scripts/app-overlay/island.ts` mounts the actual overlay from `desktop/src/overlay/` via Preact using the `sotto:app-overlay` plugin in `astro.config.mjs` (stubbing Tauri IPC and i18n so the site needs no `desktop/node_modules`). Without JS, a static CSS pill holds its place and all core content, links, downloads, and model disclosure remain usable.
- **No-JS & progressive enhancement:** `src/styles/` loads via `global.css` (tokens first, breakpoints last, inlined by Astro). Theme selection uses `light-dark()` tokens and a tiny inline `<head>` script whose SHA-256 hash is pinned in `public/_headers` (`tests/headers.test.mjs` catches drift).
- **Localized 404 routing:** Cloudflare resolves 404s to the nearest literal `404.html`, so `sotto:flatten-locale-404` in `astro.config.mjs` moves `dist/ru/404/index.html` → `dist/ru/404.html` (update it when adding a locale). Both 404 pages set `noindex`.
- **Fonts & assets:** self-hosted Golos Text variable WOFF2 (Latin preloaded everywhere, Cyrillic on `/ru/`); icons come from Simple Icons via one SVG sprite (`src/pages/app-logos.svg.ts`); wallpaper in `src/assets/wallpaper/` is procedurally generated via `scripts/wallpaper.html`.

## Hosting, CSP, and search checks

Deployed by `.github/workflows/site.yml` on push to `main` and on `release: published` (resolves latest release metadata at build time via `SOTTO_RELEASE_METADATA`). `wrangler.jsonc` keeps `workers_dev` and `preview_urls` off so `sotto.today` is the single canonical origin; `public/_redirects` maps `/sitemap.xml` and `/favicon.ico`.

**Cloudflare dashboard setup (one-time):** attach `sotto.today` and `www.sotto.today`, enable **Always Use HTTPS**, add a 301 Redirect Rule `www.sotto.today → https://sotto.today` preserving path, store `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` in the `production` environment, and keep the privacy pages in sync with the Web Analytics setting (omit `no-transform` in `_headers` so Cloudflare can inject the beacon).

**CSP (`public/_headers`):** `default-src 'none'`; allows `static.cloudflareinsights.com` + inline theme hash in `script-src`, `api.github.com` + `cloudflareinsights.com` in `connect-src`, and `'unsafe-inline'` in `style-src` (component geometry + overlay island styles).

**Post-deploy search & crawler checks** (Cloudflare WAF/managed `robots.txt` are not reproduced locally):

- HTTP and `www` redirect permanently (301) to `https://sotto.today` preserving path.
- `/`, `/ru/`, `/privacy/`, `/ru/privacy/` return 200 with readable HTML without JS, self-canonical, and reciprocal `hreflang`.
- `/robots.txt`, `/sitemap-index.xml`, `/sitemap-0.xml`, `/llms.txt`, `/ru/llms.txt` return 200 without bot-challenge pages; unknown paths return localized 404 with `noindex`.
- Submit `https://sotto.today/sitemap-index.xml` in Google Search Console, Bing Webmaster Tools, and Yandex Webmaster (DNS verification); never fabricate ratings/reviews in `SoftwareApplication` schema.

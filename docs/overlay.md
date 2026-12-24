# Overlay appearance

Open **Settings → Overlay** to pick a template, palette, size (`S`, `M`, `L`), level sensitivity, and screen position, or click **Open the constructor** to build a custom layout. Changes save automatically through an ordered queue and apply live to an open overlay; a failed save reverts the controls to the saved recipe.

## Templates and the constructor

- **Templates:** four built-in Sotto templates (keep your current color and size) plus up to eight saved custom templates (carry the color and size they were saved with; saved in `overlay.templates`). Applying a template never changes screen position.
- **Constructor:** opens inside Settings (not a separate window) and mounts the live overlay scene with a simulated voice and phase switcher (`recording`, `streaming`, `processing`, `insertion`, `error`, `limit`). Pick a shell (`pill`, `bead`, `glow`, `card`, `stack`, `island`, `captions`, `mini`, `split`, `ring`, or `notch`), drag or click parts into its regions (level drawings, pixel highlight, timer styles, record/limit dot, engine, language/model, streaming draft, custom label up to 24 chars, or active paste target), and style corners, stroke, fill (`dark`, `light`, `paper`, `smoke`), texture, font, motion (`quiet`/`soft`), and exit (`fade`/`dissolve`). Reduced motion disables dissolve/falling animations and forces quiet motion.
- **Always required:** processing, insertion, errors, the recording-limit countdown, and the cancel button remain in every recipe (cancel can be moved/restyled, hover-only or always visible, but never removed; the limit countdown temporarily replaces parts when no timer slot is present).
- **Level sensitivity:** scales only the visual level meter (High for quiet mics, Low for hot mics), independent of templates and audio gain.
- **Legacy mode (no recipe):** supports `pill`, `bead`, and `glow` (MIT-licensed `voice-glow` driven by `audio-level` events). Saving a recipe keeps legacy `form` in step with the closest shell for backward compatibility.

## Color, size, and position

- **Overlay color:** defaults to `graphite` (presets: graphite, copper, lagoon, violet, or custom hue/saturation; retired `app-accent`/`coal`/`amber` migrate to `copper`). Independent of **Settings → Advanced → Interface color**. Success, warning, and error colors keep fixed semantic meaning.
- **Position:** picked on a 9-zone schematic monitor with an edge offset of `0–512` logical px (default `25`, constrained within monitor bounds). On Windows, the overlay opens on the target window's monitor using its work area (clear of the taskbar); on macOS, it uses the primary monitor. The `notch` shell ignores anchor and offset and always sits centered at the top edge.
- **Recording limit:** defaults to 15 minutes (**Settings → Advanced → Recording limit**); the countdown switches to warning color 5 minutes (or one-third of a shorter limit) before auto-stop.

## Sizes and invariants

Architectural constraints shared across Rust and the frontend:

- **Closed size table:** every shell uses fixed `S`/`M`/`L` window sizes defined in `window_size` (`desktop/src-tauri/src/overlay_preferences.rs`) and mirrored in `WINDOW_SIZE` (`desktop/src/overlay/overlayRecipe.ts`); a Rust parity test fails if the tables or shell lists diverge. Shells never auto-size from content — compact shells (`bead`, `stack`, `mini`, `split`, `ring`, `notch`) expand into the `pill` row for errors, and `pill`/`island` expand into the `streaming` row for live drafts.
- **Notch geometry:** the one hardware-sized exception (`desktop/src-tauri/src/overlay_notch.rs`). On Macs with a camera notch, Rust sizes the window to `safeAreaInsets.top` by notch width plus `NOTCH_EAR` on each side (re-read on every show across monitors and sent via `overlay-notch`), relying on status window level above the menu bar. Elsewhere it falls back to named `S`/`M`/`L` sizes and draws its own black center.
- **Hit-testing & exit timing:** shells with transparent gaps or holes (`split`, `ring`) must cut their shape with CSS `clip-path` (not masks or transparent fills) so hover hit-testing ignores the hole. Every exit animation must complete within `LEAVE_DURATION` (220 ms in `overlay.rs`).
- **Performance & ink:** canvas drawings derive dark/light ink through `inkForFill` (`pixelDither.ts`). The `smoke` fill renders at quarter resolution only during recording/processing and lazy-loads its chunk only when used.
- **Privacy & validation:** Rust validates `overlay.recipe` structure/bounds and reads only window-sizing fields; the frontend normalizes unknown fields gracefully. The `target` element reads the focused app name once per recording via `paste_target_name` and keeps it in memory only ([Privacy](privacy.md)).
- **Out of scope:** free-form placement, content-driven window sizing, user-authored CSS/markup, and persistent idle overlay UI.

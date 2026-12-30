use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Mirrors `DEFAULT_EDGE_OFFSET` in overlayPreferences.ts.
const DEFAULT_EDGE_OFFSET: f64 = 25.0;
const FORMS: &[&str] = &["pill", "bead", "glow"];
/// Mirrors `SHELLS` in overlayRecipe.ts. A saved recipe picks the window
/// from its shell; without one the legacy `form` does.
const SHELLS: &[&str] = &[
    "pill", "card", "bead", "stack", "island", "caps", "mini", "split", "ring", "notch",
];
/// Mirrors `MAX_TEMPLATES` in overlayRecipe.ts.
const MAX_TEMPLATES: usize = 8;
const MAX_NAME_CHARS: usize = 40;
const MAX_TOKEN_CHARS: usize = 32;
const SIZES: &[&str] = &["s", "m", "l"];
const PALETTES: &[&str] = &["copper", "graphite", "lagoon", "violet", "custom"];
/// Mirrors `LEVEL_SENSITIVITIES` in overlayPreferences.ts.
const SENSITIVITIES: &[&str] = &["low", "normal", "high"];
const ANCHORS: &[&str] = &[
    "top-left",
    "top-center",
    "top-right",
    "center-left",
    "center",
    "center-right",
    "bottom-left",
    "bottom-center",
    "bottom-right",
];

#[derive(Clone, Debug)]
pub struct OverlayPreferences {
    pub form: &'static str,
    pub size: &'static str,
    pub anchor: &'static str,
    pub edge_offset: f64,
    /// The shell of the saved recipe, if the user built one.
    pub shell: Option<&'static str>,
    /// Whether the recipe puts the streaming draft under the pill row.
    pub draft_row: bool,
    /// How long the "inserted" note stays, from the recipe's `pasted.hold`.
    pub pasted_hold_ms: u64,
}

/// Mirrors `PASTED_SECONDS` in OverlayEditor.tsx; "normal" is the delay the
/// note always had.
fn pasted_hold_ms(hold: Option<&str>) -> u64 {
    match hold {
        Some("short") => 1000,
        Some("long") => 3500,
        _ => 1800,
    }
}

fn choice(
    value: &Value,
    key: &str,
    choices: &[&'static str],
    default: &'static str,
) -> &'static str {
    choices
        .iter()
        .copied()
        .find(|item| Some(*item) == value[key].as_str())
        .unwrap_or(default)
}

/// Only text and small regions accept draft-dependent elements (overlayRecipe.ts).
/// Ignore stale slots from another shell, just as the editor does.
pub fn uses_live_text(config: &Value) -> bool {
    let prefs = OverlayPreferences::from_config(config);
    let slots = &config["overlay"]["recipe"]["slots"];
    let draft = |key: &str| slots[key].as_str() == Some("draft");
    let counter = |key: &str| matches!(slots[key].as_str(), Some("words" | "pace"));
    match prefs.shell {
        None => prefs.form != "bead",
        Some("pill" | "island") => prefs.draft_row || counter("start") || counter("end"),
        Some("card") => draft("body") || counter("footL") || counter("footR"),
        Some("caps") => draft("lines") || counter("c1") || counter("c2"),
        Some("mini") => counter("start") || counter("end"),
        Some("split") => counter("start"),
        Some("ring") => counter("hole"),
        Some("notch") => counter("earL") || counter("earR"),
        _ => false,
    }
}

impl OverlayPreferences {
    pub fn from_config(config: &Value) -> Self {
        let value = &config["overlay"];
        Self {
            form: choice(value, "form", FORMS, "pill"),
            size: choice(value, "size", SIZES, "m"),
            anchor: choice(value, "anchor", ANCHORS, "bottom-center"),
            edge_offset: value["edge_offset"]
                .as_f64()
                .filter(|n| (0.0..=512.0).contains(n) && n.fract() == 0.0)
                .unwrap_or(DEFAULT_EDGE_OFFSET),
            shell: SHELLS
                .iter()
                .copied()
                .find(|item| Some(*item) == value["recipe"]["shell"].as_str()),
            draft_row: value["recipe"]["slots"]["below"].as_str() == Some("draft"),
            pasted_hold_ms: pasted_hold_ms(value["recipe"]["pasted"]["hold"].as_str()),
        }
    }

    pub fn layout(&self, streaming: bool, needs_text: bool) -> Layout {
        if let Some(shell) = self.shell {
            return match shell {
                "card" => Layout::Glow,
                // Captions always keep room for their lines, errors included.
                "caps" => Layout::Streaming,
                _ if needs_text => Layout::Pill,
                "bead" => Layout::Bead,
                "stack" => Layout::Stack,
                "mini" => Layout::Mini,
                "split" => Layout::Split,
                "ring" => Layout::Ring,
                "notch" => Layout::Notch,
                // A pill or island opens only when the recipe has a draft row to show.
                _ if streaming && self.draft_row => Layout::Streaming,
                _ => Layout::Pill,
            };
        }
        if self.form == "glow" {
            Layout::Glow
        } else if needs_text {
            Layout::Pill
        } else if self.form == "bead" {
            Layout::Bead
        } else if streaming {
            Layout::Streaming
        } else {
            Layout::Pill
        }
    }

    pub fn window_size(&self, layout: Layout) -> (f64, f64) {
        match (layout, self.size) {
            (Layout::Pill, "s") => (280.0, 60.0),
            (Layout::Pill, "l") => (360.0, 72.0),
            (Layout::Pill, _) => (308.0, 64.0),
            (Layout::Bead, "s") => (64.0, 64.0),
            (Layout::Bead, "l") => (80.0, 80.0),
            (Layout::Bead, _) => (72.0, 72.0),
            (Layout::Streaming, "s") => (520.0, 138.0),
            (Layout::Streaming, "l") => (680.0, 174.0),
            (Layout::Streaming, _) => (600.0, 150.0),
            (Layout::Glow, "s") => (360.0, 100.0),
            (Layout::Glow, "l") => (440.0, 124.0),
            (Layout::Glow, _) => (400.0, 112.0),
            (Layout::Stack, "s") => (72.0, 112.0),
            (Layout::Stack, "l") => (88.0, 144.0),
            (Layout::Stack, _) => (80.0, 128.0),
            (Layout::Mini, "s") => (132.0, 40.0),
            (Layout::Mini, "l") => (168.0, 48.0),
            (Layout::Mini, _) => (148.0, 44.0),
            (Layout::Split, "s") => (240.0, 40.0),
            (Layout::Split, "l") => (300.0, 50.0),
            (Layout::Split, _) => (262.0, 44.0),
            (Layout::Ring, "s") => (80.0, 80.0),
            (Layout::Ring, "l") => (100.0, 100.0),
            (Layout::Ring, _) => (88.0, 88.0),
            // The size used where the screen has no notch; with one, overlay_notch.rs decides.
            (Layout::Notch, "s") => (340.0, 30.0),
            (Layout::Notch, "l") => (380.0, 36.0),
            (Layout::Notch, _) => (356.0, 32.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Pill,
    Bead,
    Streaming,
    Glow,
    Stack,
    Mini,
    Split,
    Ring,
    Notch,
}

// Loading repairs known retired values in memory; only a successful save writes them.
pub fn migrate(config: &mut Value) {
    if let Some(palette) = config
        .get_mut("overlay")
        .and_then(|overlay| overlay.get_mut("palette"))
    {
        if matches!(palette.as_str(), Some("accent" | "coal" | "amber")) {
            *palette = Value::String("copper".into());
        }
    }
}

/// The dB window the overlay's level is drawn over. «High» suits a quiet
/// microphone: speech that barely moved the level fills it. «Low» suits a hot
/// one, whose speech otherwise sits pinned at the top.
pub fn level_window(config: &Value) -> (f32, f32) {
    match config["overlay"]["level_sensitivity"].as_str() {
        Some("high") => (-58.0, -32.0),
        Some("low") => (-44.0, -12.0),
        _ => crate::audio::LEVEL_WINDOW_DB,
    }
}

pub fn validate(config: &Value) -> Result<(), String> {
    let Some(value) = config.get("overlay") else {
        return Ok(());
    };
    if !value.is_object() {
        return Err("overlay must be an object".into());
    }
    for (key, values) in [
        ("form", FORMS),
        ("size", SIZES),
        ("palette", PALETTES),
        ("anchor", ANCHORS),
        ("level_sensitivity", SENSITIVITIES),
    ] {
        if let Some(raw) = value.get(key) {
            if !raw.as_str().is_some_and(|s| values.contains(&s)) {
                return Err(format!("Invalid overlay.{key}"));
            }
        }
    }
    if let Some(raw) = value.get("show_timer") {
        if !raw.is_boolean() {
            return Err("Invalid overlay.show_timer".into());
        }
    }
    if let Some(recipe) = value.get("recipe") {
        validate_recipe(recipe).map_err(|field| format!("Invalid overlay.recipe{field}"))?;
    }
    if let Some(templates) = value.get("templates") {
        validate_templates(templates)?;
    }
    for (key, max, exclusive, integer) in [
        ("palette_hue", 360.0, true, false),
        ("palette_chroma", 0.2, false, false),
        ("edge_offset", 512.0, false, true),
    ] {
        if let Some(raw) = value.get(key) {
            if !raw.as_f64().is_some_and(|n| {
                n.is_finite()
                    && n >= 0.0
                    && (if exclusive { n < max } else { n <= max })
                    && (!integer || n.fract() == 0.0)
            }) {
                return Err(format!("Invalid overlay.{key}"));
            }
        }
    }
    Ok(())
}

fn short_text(value: &Value, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|text| !text.trim().is_empty() && text.chars().count() <= max)
}

/// The native side needs the shell; the rest of the recipe is flat maps of
/// short tokens, numbers and flags the frontend normalises. The `label` is
/// the user's own short text; the frontend keeps it to 24 characters and
/// omits it when empty, so a blank one is refused here. Unknown tokens are its concern, but
/// nothing nested or oversized reaches the config file.
fn validate_recipe(recipe: &Value) -> Result<(), &'static str> {
    let object = recipe.as_object().ok_or("")?;
    if !object
        .get("shell")
        .and_then(Value::as_str)
        .is_some_and(|shell| SHELLS.contains(&shell))
    {
        return Err(".shell");
    }
    for (key, field) in [
        ("motion", ".motion"),
        ("process", ".process"),
        ("label", ".label"),
    ] {
        if object
            .get(key)
            .is_some_and(|token| !short_text(token, MAX_TOKEN_CHARS))
        {
            return Err(field);
        }
    }
    for (key, field) in [
        ("slots", ".slots"),
        ("draw", ".draw"),
        ("style", ".style"),
        ("matrix", ".matrix"),
        ("cancel", ".cancel"),
        ("processing", ".processing"),
        ("pasted", ".pasted"),
    ] {
        let Some(map) = object.get(key) else { continue };
        let entries = map.as_object().ok_or(field)?;
        if entries.len() > 16
            || !entries.iter().all(|(name, item)| {
                name.chars().count() <= MAX_TOKEN_CHARS
                    && (item.is_null()
                        || item.is_boolean()
                        || item.as_f64().is_some_and(f64::is_finite)
                        || short_text(item, MAX_TOKEN_CHARS))
            })
        {
            return Err(field);
        }
    }
    Ok(())
}

fn validate_templates(templates: &Value) -> Result<(), String> {
    let list = templates
        .as_array()
        .filter(|list| list.len() <= MAX_TEMPLATES)
        .ok_or("Invalid overlay.templates")?;
    for template in list {
        let valid = template.as_object().is_some_and(|object| {
            object
                .get("id")
                .is_some_and(|id| short_text(id, MAX_NAME_CHARS))
                && object
                    .get("name")
                    .is_some_and(|name| short_text(name, MAX_NAME_CHARS))
                && object
                    .get("recipe")
                    .is_some_and(|recipe| validate_recipe(recipe).is_ok())
                && object
                    .get("palette")
                    .is_none_or(|v| v.as_str().is_some_and(|s| PALETTES.contains(&s)))
                && object
                    .get("size")
                    .is_none_or(|v| v.as_str().is_some_and(|s| SIZES.contains(&s)))
                && object
                    .get("palette_hue")
                    .is_none_or(|v| v.as_f64().is_some_and(|n| (0.0..360.0).contains(&n)))
                && object
                    .get("palette_chroma")
                    .is_none_or(|v| v.as_f64().is_some_and(|n| (0.0..=0.2).contains(&n)))
        });
        if !valid {
            return Err("Invalid overlay.templates".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_or_invalid_geometry_uses_defaults() {
        for value in [
            json!({}),
            json!({"overlay": false}),
            json!({"overlay": {"form":"wrong", "size":3,"anchor":"bad","edge_offset":-1}}),
        ] {
            let p = OverlayPreferences::from_config(&value);
            assert_eq!(p.layout(false, false), Layout::Pill);
            assert_eq!(p.window_size(Layout::Pill), (308.0, 64.0));
            assert_eq!(p.anchor, "bottom-center");
            assert_eq!(p.edge_offset, 25.0);
        }
    }

    #[test]
    fn explicit_offset_keeps_its_saved_value() {
        let p = OverlayPreferences::from_config(&json!({"overlay":{"edge_offset":20}}));
        assert_eq!(p.edge_offset, 20.0);
    }

    #[test]
    fn bead_hides_streaming_but_reveals_errors() {
        let p = OverlayPreferences::from_config(&json!({"overlay":{"form":"bead"}}));
        assert_eq!(p.layout(true, false), Layout::Bead);
        assert_eq!(p.layout(true, true), Layout::Pill);
        assert_eq!(p.layout(false, false), Layout::Bead);
    }

    #[test]
    fn glow_keeps_streaming_and_errors() {
        let p = OverlayPreferences::from_config(&json!({"overlay":{"form":"glow"}}));
        assert_eq!(p.layout(true, false), Layout::Glow);
        assert_eq!(p.layout(true, true), Layout::Glow);
        assert_eq!(p.layout(false, false), Layout::Glow);
        assert_eq!(p.window_size(Layout::Glow), (400.0, 112.0));
        let large = OverlayPreferences::from_config(&json!({"overlay":{"form":"glow","size":"l"}}));
        assert_eq!(large.window_size(Layout::Glow), (440.0, 124.0));
    }

    #[test]
    fn level_sensitivity_moves_the_level_window() {
        use crate::audio::display_level_in;
        let window =
            |sensitivity: &str| level_window(&json!({"overlay":{"level_sensitivity":sensitivity}}));
        assert_eq!(level_window(&json!({})), crate::audio::LEVEL_WINDOW_DB);
        // Quiet speech at -45 dBFS barely moves the normal level; high lifts it.
        let quiet = 10f32.powf(-45.0 / 20.0);
        assert!((display_level_in(quiet, window("high")) - 0.5).abs() < 0.001);
        assert!(
            display_level_in(quiet, window("high"))
                > 2.0 * display_level_in(quiet, window("normal"))
        );
        // Loud speech at -15 dBFS pins the normal level; low leaves it headroom.
        let loud = 10f32.powf(-15.0 / 20.0);
        assert_eq!(display_level_in(loud, window("normal")), 1.0);
        assert!((0.9..1.0).contains(&display_level_in(loud, window("low"))));
    }

    #[test]
    fn rejects_invalid_preferences() {
        for patch in [
            json!(null),
            json!({"form":"circle"}),
            json!({"palette":"bad"}),
            json!({"size":"xl"}),
            json!({"anchor":"left"}),
            json!({"palette_hue":360}),
            json!({"palette_hue":-1}),
            json!({"palette_chroma":0.21}),
            json!({"edge_offset":513}),
            json!({"edge_offset":0.5}),
            json!({"show_timer":"yes"}),
            json!({"level_sensitivity":"max"}),
        ] {
            assert!(validate(&json!({"overlay":patch})).is_err());
        }
        assert!(validate(&json!({"overlay":{"palette":"custom","palette_hue":359.9,"palette_chroma":0.2,"edge_offset":512,"show_timer":false,"level_sensitivity":"high"}})).is_ok());
    }

    #[test]
    fn a_recipe_picks_the_window_from_its_shell() {
        let with = |recipe: Value| {
            OverlayPreferences::from_config(&json!({"overlay":{"form":"glow","recipe":recipe}}))
        };
        let stack = with(json!({"shell":"stack"}));
        assert_eq!(stack.layout(false, false), Layout::Stack);
        assert_eq!(stack.window_size(Layout::Stack), (80.0, 128.0));
        assert_eq!(
            stack.layout(false, true),
            Layout::Pill,
            "errors open into the pill row"
        );
        assert_eq!(with(json!({"shell":"pill"})).pasted_hold_ms, 1800);
        assert_eq!(
            with(json!({"shell":"pill","pasted":{"hold":"short"}})).pasted_hold_ms,
            1000
        );
        assert_eq!(
            with(json!({"shell":"pill","pasted":{"hold":"long"}})).pasted_hold_ms,
            3500
        );
        let mini = with(json!({"shell":"mini"}));
        assert_eq!(mini.layout(false, false), Layout::Mini);
        assert_eq!(mini.window_size(Layout::Mini), (148.0, 44.0));
        assert_eq!(
            mini.layout(false, true),
            Layout::Pill,
            "errors open into the pill row"
        );
        for (shell, layout, medium) in [
            ("bead", Layout::Bead, (72.0, 72.0)),
            ("split", Layout::Split, (262.0, 44.0)),
            ("ring", Layout::Ring, (88.0, 88.0)),
            ("notch", Layout::Notch, (356.0, 32.0)),
        ] {
            let shaped = with(json!({"shell":shell}));
            assert_eq!(shaped.layout(false, false), layout);
            assert_eq!(
                shaped.layout(true, false),
                layout,
                "a draft does not open {shell}"
            );
            assert_eq!(shaped.window_size(layout), medium);
            assert_eq!(
                shaped.layout(false, true),
                Layout::Pill,
                "errors open {shell} into the pill row"
            );
        }
        let pill = with(json!({"shell":"pill","slots":{"center":"level"}}));
        assert_eq!(
            pill.layout(true, false),
            Layout::Pill,
            "no draft row, no streaming card"
        );
        let drafted = with(json!({"shell":"island","slots":{"below":"draft"}}));
        assert_eq!(drafted.layout(true, false), Layout::Streaming);
        assert_eq!(drafted.layout(false, false), Layout::Pill);
        assert_eq!(
            with(json!({"shell":"caps"})).layout(false, true),
            Layout::Streaming
        );
        assert_eq!(
            with(json!({"shell":"card"})).layout(true, true),
            Layout::Glow
        );
        assert_eq!(
            with(json!({"shell":"blob"})).layout(false, false),
            Layout::Glow,
            "an unknown shell leaves the legacy form in charge"
        );
    }

    #[test]
    fn recipe_maps_accept_sixteen_fields_but_reject_a_seventeenth() {
        let mut recipe = json!({"shell":"pill", "style":{}});
        for i in 0..16 {
            recipe["style"][format!("option{i}")] = json!(true);
        }
        assert_eq!(validate_recipe(&recipe), Ok(()));
        recipe["style"]["extra"] = json!(false);
        assert_eq!(validate_recipe(&recipe), Err(".style"));
    }

    #[test]
    fn validates_recipes_and_templates() {
        let recipe = json!({"shell":"pill","slots":{"start":"timer","below":null},"draw":{"level":"matrix"},"style":{"radius":"round","fill":"smoke","texture":"grain"},"motion":"soft","processing":{"draw":"none","edge":false,"words":true,"speed":"fast"},"matrix":{"density":7},"cancel":{"at":"end","draw":"x","show":"hover"}});
        assert!(validate(&json!({"overlay":{"recipe":recipe.clone()}})).is_ok());
        let labelled = json!({"shell":"pill","slots":{"start":"label"},"label":"✦ работа"});
        assert!(validate(&json!({"overlay":{"recipe":labelled}})).is_ok());
        let template =
            json!({"id":"a1","name":"Мой","recipe":recipe.clone(),"palette":"violet","size":"l"});
        assert!(validate(&json!({"overlay":{"templates":[template.clone()]}})).is_ok());
        for bad in [
            json!({"recipe":{"shell":"blob"}}),
            json!({"recipe":{"slots":{}}}),
            json!({"recipe":{"shell":"pill","slots":{"start":{"nested":true}}}}),
            json!({"recipe":{"shell":"pill","motion":""}}),
            json!({"recipe":{"shell":"pill","process":{"nested":true}}}),
            json!({"recipe":{"shell":"pill","label":{"nested":true}}}),
            json!({"recipe":{"shell":"pill","label":"  "}}),
            json!({"recipe":{"shell":"pill","label":"я".repeat(MAX_TOKEN_CHARS + 1)}}),
            json!({"recipe":{"shell":"pill","processing":{"draw":{"nested":true}}}}),
            json!({"recipe":{"shell":"pill","pasted":{"hold":{"nested":true}}}}),
            json!({"recipe":{"shell":"pill","cancel":"end"}}),
            json!({"templates":[{"id":"a","name":" ","recipe":recipe.clone()}]}),
            json!({"templates":[{"id":"a","name":"x","recipe":recipe.clone(),"size":"xl"}]}),
            json!({"templates":vec![template.clone(); MAX_TEMPLATES + 1]}),
        ] {
            assert!(validate(&json!({"overlay":bad})).is_err(), "{bad}");
        }
    }
    /// The frontend table of window sizes and the list of shells are the
    /// source this side mirrors; both are read from the TypeScript file so a
    /// change on one side fails here instead of resizing the window wrongly.
    mod parity {
        use super::*;

        const RECIPE_TS: &str = include_str!("../../src/overlay/overlayRecipe.ts");

        fn block<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
            let from = source.find(start).expect(start) + start.len();
            &source[from..from + source[from..].find(end).expect(end)]
        }

        fn quoted(list: &str) -> Vec<String> {
            list.split('"')
                .skip(1)
                .step_by(2)
                .map(str::to_string)
                .collect()
        }

        #[test]
        fn shells_match_the_frontend() {
            let ts = quoted(block(RECIPE_TS, "export const SHELLS = [", "] as const"));
            assert_eq!(ts, SHELLS);
        }

        #[test]
        fn notch_ears_match_the_frontend() {
            let line = block(RECIPE_TS, "export const NOTCH_EAR: ", ";");
            let numbers: Vec<f64> = line
                .rsplit('{')
                .next()
                .unwrap()
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|part| part.parse().ok())
                .collect();
            let ears: Vec<f64> = ["s", "m", "l"]
                .into_iter()
                .map(crate::overlay_notch::ear_width)
                .collect();
            assert_eq!(numbers, ears);
        }

        #[test]
        fn window_sizes_match_the_frontend() {
            let table = block(RECIPE_TS, "export const WINDOW_SIZE: ", "};");
            let numbers = |line: &str| -> Vec<f64> {
                line.split(|c: char| !c.is_ascii_digit())
                    .filter_map(|part| part.parse().ok())
                    .collect()
            };
            let layouts = [
                ("pill", Layout::Pill),
                ("bead", Layout::Bead),
                ("streaming", Layout::Streaming),
                ("glow", Layout::Glow),
                ("stack", Layout::Stack),
                ("mini", Layout::Mini),
                ("split", Layout::Split),
                ("ring", Layout::Ring),
                ("notch", Layout::Notch),
            ];
            for (name, layout) in layouts {
                let line = table
                    .lines()
                    .find(|line| line.trim_start().starts_with(&format!("{name}:")))
                    .unwrap_or_else(|| panic!("{name} is missing from WINDOW_SIZE"));
                let sizes = numbers(line);
                assert_eq!(sizes.len(), 6, "{line}");
                for (index, size) in ["s", "m", "l"].into_iter().enumerate() {
                    let prefs = OverlayPreferences::from_config(&json!({"overlay":{"size":size}}));
                    assert_eq!(
                        prefs.window_size(layout),
                        (sizes[index * 2], sizes[index * 2 + 1]),
                        "{name} {size}"
                    );
                }
            }
        }
    }
}

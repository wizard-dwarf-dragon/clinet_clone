//! MONKEY (lighting debug panel): a native editor for the LIVE video CVars. Reads are typed
//! `VideoConfig` fields, never a second settings store; changed widgets alone call
//! `UiScript::set_cvar_engine`, whose queue is the same one Lua `SetCVar` feeds. The normal host
//! sync owns clamps, renderer bridges and persistence, so a slider and a chat command cannot
//! acquire separate truths. Registry lookup is reserved for an explicit reset, not idle frames.

use std::ops::RangeInclusive;

use benilla_ui::script::UiScript;
use bevy_egui::egui;

use crate::cvars::REGISTERED;
use crate::shadow_core::{
    CASTER_REACH_RANGE, MAX_SHADOW_RATE, SHADOW_DISTANCE_RANGE, SHADOW_MAP_SIZES,
};
use crate::video::VideoConfig;

enum Widget {
    Toggle,
    Slider(RangeInclusive<f32>),
    Integer(RangeInclusive<f32>),
    Choice(&'static [u32]),
}

struct Knob {
    name: &'static str,
    read: fn(&VideoConfig) -> f32,
    widget: Widget,
    help: &'static str,
}

// MONKEY (lighting debug panel): keep names, typed reads and presentation together. The numeric
// bounds mirror `video::on_cvar`'s MONKEY (lighting) arms — the registry's change-callback
// observer since 2303 — including their wider ambient/fill/attenuation ranges;
// shared shadow constants follow the setter directly. Casting the booleans through u32 keeps
// the descriptor read-only without inventing a parallel configuration type.
macro_rules! knob {
    ($name:literal, $field:ident, $widget:expr, $help:literal) => {
        Knob {
            name: $name,
            read: |v| v.$field as f32,
            widget: $widget,
            help: $help,
        }
    };
    (flag $name:literal, $field:ident, $help:literal) => {
        Knob {
            name: $name,
            read: |v| v.$field as u32 as f32,
            widget: Widget::Toggle,
            help: $help,
        }
    };
}

use Widget::{Choice, Integer, Slider};

// This developer-only panel intentionally keeps its labels and help text in English.
const INTERIOR: &[Knob] = &[knob!(
    "interiorAttenScale",
    interior_atten_scale,
    Slider(0.0..=8.0),
    "Authored light reach scale; 0 disables the authored window."
)];

const GROUPS: &[(&str, &[Knob])] = &[
    (
        "Water",
        &[knob!(
            "waterQuality",
            water_quality,
            Choice(&[0, 1, 2]),
            "0 Low, 1 Medium, 2 High; High adds mirror reflections and costs the most."
        )],
    ),
    ("Light reach", INTERIOR),
    (
        "Fire",
        &[
            knob!(
                "fireLightGain",
                fire_light_gain,
                Slider(0.0..=4.0),
                "Brightness of lights synthesized from flame emitters."
            ),
            // MONKEY (spellLightGain): in the "Fire" group because a spell light IS one of the invented
            // sources this group tunes — it is just the one whose brightness is a combat setting rather
            // than a scenery one, which is exactly why it needs its own dial and not the one above it.
            knob!(
                "spellLightGain",
                spell_light_gain,
                Slider(0.0..=4.0),
                "Brightness of spell, missile and impact lights."
            ),
            knob!(
                "lavaLightGain",
                lava_light_gain,
                Slider(0.0..=4.0),
                "How strongly lava lights its surroundings; 0 turns the glow off."
            ),
            knob!(
                "fireFlicker",
                fire_flicker,
                Slider(0.0..=2.0),
                "0 steady, 1 default, 2 pronounced."
            ),
        ],
    ),
    (
        "Torch shadows",
        &[
            knob!(flag "interiorShadows", interior_shadows, "Light shadows, indoors and out."),
            knob!(
                "interiorShadowCasters",
                interior_shadow_casters,
                Integer(1.0..=16.0),
                "Resident fixture shadow maps."
            ),
            knob!(
                "interiorShadowDynamic",
                interior_shadow_dynamic,
                Integer(1.0..=crate::torch_shadow::MAX_TORCH_DYNAMIC as f32),
                "Nearest fixtures with moving entity shadows."
            ),
            knob!(
                "interiorShadowSoft",
                interior_shadow_soft,
                Slider(0.5..=3.0),
                "Shadow edge softness at a contact; the penumbra grows from it."
            ),
            knob!(
                "interiorShadowEntityRate",
                interior_shadow_entity_rate,
                Integer(0.0..=240.0),
                "Moving caster regather Hz; 0 = every frame."
            ),
        ],
    ),
    (
        "Sun shadows",
        &[
            knob!(flag "characterShadows", character_shadows, "Realtime character silhouettes instead of blobs."),
            knob!(
                "sunShadows",
                sun_shadows,
                Integer(0.0..=2.0),
                "Detail of the shadows of ground, buildings and scenery; never off."
            ),
            knob!(flag "worldShadows", world_shadows, "Shadows of foliage and of models drawn one by one."),
            knob!(
                "shadowDistance",
                shadow_distance,
                Slider(SHADOW_DISTANCE_RANGE),
                "Shadow distance in yards."
            ),
            knob!(
                "shadowMapSize",
                shadow_map_size,
                Choice(&SHADOW_MAP_SIZES),
                "Map edge in texels; larger maps cost more GPU time and memory."
            ),
            knob!(
                "shadowFilter",
                shadow_filter,
                Widget::Toggle,
                "0 hardware 2x2, 1 Gaussian PCF."
            ),
            knob!(
                "characterShadowRate",
                character_shadow_rate,
                Integer(0.0..=MAX_SHADOW_RATE as f32),
                "Character shadow update Hz; 0 = every frame."
            ),
            knob!(
                "worldShadowRate",
                world_shadow_rate,
                Integer(0.0..=MAX_SHADOW_RATE as f32),
                "World shadow update Hz; 0 = every frame."
            ),
            knob!(
                "shadowCasterReach",
                shadow_caster_reach,
                Slider(CASTER_REACH_RANGE),
                "Caster collection reach multiplier."
            ),
        ],
    ),
];

fn reset(script: &mut UiScript, knobs: &[Knob]) {
    for knob in knobs {
        let registered = REGISTERED
            .iter()
            .find(|r| r.name == knob.name)
            .expect("lighting panel knob must be registered");
        script.set_cvar_engine(registered.name, registered.default);
    }
}

fn row(ui: &mut egui::Ui, video: &VideoConfig, script: &mut UiScript, knob: &Knob) {
    let mut value = (knob.read)(video);
    // MONKEY (lighting debug panel): stack the label over numeric controls so even the longest
    // CVar fits the existing 280 px panel. Sliders retain their editable current-value readout;
    // integer knobs cannot queue fractional counts/rates, and flags explicitly show their 0/1.
    let changed =
        renderer_feeder::RendererFeeder::ui_push_id(&mut *ui, knob.name, |ui| match &knob.widget {
            Widget::Toggle => {
                let mut enabled = value != 0.0;
                let response = renderer_feeder::RendererFeeder::response_on_hover_text(
                    renderer_feeder::RendererFeeder::ui_checkbox(
                        &mut *ui,
                        &mut enabled,
                        format!("{}  {}", knob.name, value as u32),
                    ),
                    knob.help,
                );
                value = enabled as u32 as f32;
                renderer_feeder::RendererFeeder::response_changed(&response)
            }
            Slider(range) | Integer(range) => {
                renderer_feeder::RendererFeeder::response_on_hover_text(
                    renderer_feeder::RendererFeeder::ui_label(&mut *ui, knob.name),
                    knob.help,
                );
                let mut slider =
                    renderer_feeder::RendererFeeder::slider_new(&mut value, range.clone());
                if matches!(knob.widget, Integer(_)) {
                    slider = renderer_feeder::RendererFeeder::slider_integer(slider);
                }
                renderer_feeder::RendererFeeder::response_changed(
                    &renderer_feeder::RendererFeeder::response_on_hover_text(
                        renderer_feeder::RendererFeeder::ui_add(&mut *ui, slider),
                        knob.help,
                    ),
                )
            }
            Choice(options) => {
                renderer_feeder::RendererFeeder::response_on_hover_text(
                    renderer_feeder::RendererFeeder::ui_label(&mut *ui, knob.name),
                    knob.help,
                );
                let mut changed = false;
                renderer_feeder::RendererFeeder::combo_box_show_ui(
                    renderer_feeder::RendererFeeder::combo_box_selected_text(
                        renderer_feeder::RendererFeeder::combo_box_from_id_salt("value"),
                        (value as u32).to_string(),
                    ),
                    ui,
                    |ui| {
                        for &option in *options {
                            changed |= renderer_feeder::RendererFeeder::response_changed(
                                &renderer_feeder::RendererFeeder::ui_selectable_value(
                                    &mut *ui,
                                    &mut value,
                                    option as f32,
                                    option.to_string(),
                                ),
                            );
                        }
                    },
                );
                changed
            }
        })
        .inner;
    if changed {
        script.set_cvar_engine(knob.name, &value.to_string());
    }
}

pub(super) fn section(ui: &mut egui::Ui, video: &VideoConfig, script: Option<&mut UiScript>) {
    let Some(script) = script else {
        renderer_feeder::RendererFeeder::ui_weak(
            &mut *ui,
            "Lighting controls are available once the UI session is ready.",
        );
        return;
    };
    // MONKEY (advanced graphics): the `lightingQuality` ladder — the same row the player reaches
    // on the Advanced Graphics page, so this panel and that window cannot show different answers.
    // The rungs are `cvars::LIGHTING_PRESETS`, never a second table here; the CURRENT name is read
    // off the VM mirror rather than derived locally, because the registry's own per-frame
    // derivation is the one authority on it and a second derivation would be a second opinion.
    renderer_feeder::RendererFeeder::ui_horizontal(&mut *ui, |ui| {
        renderer_feeder::RendererFeeder::response_on_hover_text(
            renderer_feeder::RendererFeeder::ui_label(&mut *ui, "Lighting quality"),
            "Writes the member rows below; reads back Custom when they match no rung.",
        );
        let current = script.cvar("lightingQuality").unwrap_or_default();
        for (name, _) in crate::cvars::LIGHTING_PRESETS {
            if renderer_feeder::RendererFeeder::response_clicked(
                &renderer_feeder::RendererFeeder::ui_selectable_label(
                    &mut *ui,
                    current.eq_ignore_ascii_case(name),
                    *name,
                ),
            ) {
                script.set_cvar_engine("lightingQuality", name);
            }
        }
        if current.eq_ignore_ascii_case(crate::cvars::LIGHTING_CUSTOM) {
            renderer_feeder::RendererFeeder::ui_weak(&mut *ui, crate::cvars::LIGHTING_CUSTOM);
        }
    });
    if renderer_feeder::RendererFeeder::response_clicked(
        &renderer_feeder::RendererFeeder::response_on_hover_text(
            renderer_feeder::RendererFeeder::ui_small_button(&mut *ui, "Reset all"),
            "Restore registry defaults for every group in Lighting & shadows.",
        ),
    ) {
        for (_, knobs) in GROUPS {
            reset(script, knobs);
        }
    }
    for (name, knobs) in GROUPS {
        renderer_feeder::RendererFeeder::ui_push_id(&mut *ui, name, |ui| {
            renderer_feeder::RendererFeeder::ui_separator(&mut *ui);
            renderer_feeder::RendererFeeder::ui_strong(&mut *ui, *name);
            for knob in *knobs {
                row(ui, video, script, knob);
            }
            if renderer_feeder::RendererFeeder::response_clicked(
                &renderer_feeder::RendererFeeder::ui_small_button(
                    &mut *ui,
                    "Reset group to defaults",
                ),
            ) {
                reset(script, knobs);
            }
        });
    }
}

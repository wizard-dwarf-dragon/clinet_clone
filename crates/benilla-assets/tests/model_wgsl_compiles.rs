//! The WGSL tripwire for every shader that reads the scene inputs (`benilla::scene`):
//! `wow_model.wgsl`, `terrain.wgsl`, `wdl.wgsl`, `liquid.wgsl`, and in `benilla-world` the static
//! pass's `static_gx.wgsl` and the effect pass's `wow_effect.wgsl`, and in `benilla-app` the light shafts and the froxel volume, composed with naga_oil and
//! validated with naga,
//! as Bevy's shader cache composes them ([`wgsl`]), over the vertex layouts and material defs
//! their pipelines take. A shader error otherwise shows only at
//! runtime, as a pipeline error and a blank model.

#[path = "support/wgsl.rs"]
mod wgsl;

use std::collections::HashMap;
use std::path::Path;

use naga_oil::compose::ShaderDefValue;

/// The scene inputs' group (`scene_layout.wgsl`'s `SCENE_GROUP`) on a Bevy material: its own
/// group, `MATERIAL_BIND_GROUP` (3).
const MATERIAL_SCENE_GROUP: u32 = 3;

fn check(file: &str, variants: &[&[&str]]) {
    check_at(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/shaders")
            .join(file),
        MATERIAL_SCENE_GROUP,
        variants,
    );
}

fn check_at(path: &Path, scene_group: u32, variants: &[&[&str]]) {
    let source = std::fs::read_to_string(path).expect("the shader file");
    check_source(path, source, scene_group, variants);
}

fn check_source(path: &Path, source: String, scene_group: u32, variants: &[&[&str]]) {
    let Some(modules) = wgsl::bevy_modules() else {
        return;
    };
    let path = path.to_path_buf();
    let file = path.file_name().unwrap().to_string_lossy().into_owned();
    let file = file.as_str();
    let mut composer = wgsl::composer_for(&source, &modules)
        .unwrap_or_else(|e| panic!("{file}'s imports do not compose: {e}"));
    let mut failures = Vec::new();
    for msaa in [&[][..], &["MULTISAMPLED"][..]] {
        for extra in variants {
            let mut defs: HashMap<String, ShaderDefValue> = wgsl::LIQUID_BASE
                .iter()
                .chain([&wgsl::STORAGE_BINDINGS])
                .map(|(k, v)| ((*k).to_string(), *v))
                .collect();
            defs.insert("SCENE_GROUP".into(), ShaderDefValue::UInt(scene_group));
            for d in msaa.iter().chain(extra.iter()) {
                defs.insert((*d).to_string(), ShaderDefValue::Bool(true));
            }
            match wgsl::compose(&mut composer, &source, &path, defs) {
                Ok(module) => {
                    if let Err(e) = wgsl::validate(&module) {
                        failures.push(format!("{msaa:?}{extra:?}: {e}"));
                    }
                }
                Err(e) => failures.push(format!("{msaa:?}{extra:?}: {e}")),
            }
        }
    }
    assert!(failures.is_empty(), "{file}:\n{}", failures.join("\n\n"));
}

const MESH: [&str; 4] = [
    "VERTEX_POSITIONS",
    "VERTEX_NORMALS",
    "VERTEX_UVS",
    "VERTEX_UVS_A",
];

#[test]
fn wow_model_wgsl_compiles() {
    let with = |more: &[&'static str]| -> Vec<&'static str> {
        MESH.iter().copied().chain(more.iter().copied()).collect()
    };
    let sets: Vec<Vec<&str>> = vec![
        vec!["VERTEX_POSITIONS", "VERTEX_NORMALS"],
        with(&[]),
        with(&["VERTEX_COLORS"]),
        with(&["VERTEX_UVS_B", "WOW_STAGE1"]),
        with(&["WOW_RIG_SKIN"]),
        with(&["WOW_MERGED_FADE", "VERTEX_COLORS"]),
        with(&["WOW_WATER_CLIP"]),
        with(&["WOW_SKY_DEPTH"]),
    ];
    let refs: Vec<&[&str]> = sets.iter().map(Vec::as_slice).collect();
    check("wow_model.wgsl", &refs);
}

#[test]
fn terrain_wgsl_compiles() {
    check(
        "terrain.wgsl",
        &[&[
            "VERTEX_POSITIONS",
            "VERTEX_NORMALS",
            "VERTEX_UVS",
            "VERTEX_UVS_A",
            "VERTEX_UVS_B",
            "VERTEX_COLORS",
        ]],
    );
}

#[test]
fn static_gx_wgsl_compiles() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../benilla-world/src/shaders/static_gx.wgsl");
    // The static pass binds the scene inputs as its group 2 (static_gx/render.rs).
    check_at(&path, 2, &[&[], &["GX_CUTOUT"]]);
}

#[test]
fn wdl_wgsl_compiles() {
    check("wdl.wgsl", &[&["VERTEX_POSITIONS", "VERTEX_NORMALS"]]);
}

#[test]
fn liquid_wgsl_compiles() {
    // Every liquid layout; `benilla-water`'s tripwire covers the lane and look defs.
    let layouts: Vec<&[&str]> = wgsl::LIQUID_LAYOUTS.to_vec();
    check("liquid.wgsl", &layouts);
}

#[test]
fn wow_effect_wgsl_compiles() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../benilla-world/src/shaders/wow_effect.wgsl");
    let mut sets: Vec<Vec<&str>> = Vec::new();
    for blend in [
        "BLEND_ADD",
        "BLEND_ALPHA",
        "BLEND_OPAQUE",
        "BLEND_ALPHAKEY",
        "BLEND_MULTIPLY",
        "BLEND_MOD2X",
    ] {
        sets.push(vec![blend]);
        sets.push(vec![blend, "EFFECT_LIT"]);
        sets.push(vec![blend, "EFFECT_LIT", "DECAL_WORLD_CLIP"]);
    }
    let refs: Vec<&[&str]> = sets.iter().map(Vec::as_slice).collect();
    // The effect pass binds the scene's light blob in its group 1 (particles/render.rs).
    check_at(&path, 1, &refs);
}

/// The passes in the air that ask `scene::air_visibility`, their scene inputs in group 1 with the
/// old map beside them (`scene_inputs::air_layout_entries`).
#[test]
fn the_air_shaders_compile() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../benilla-app/src");
    check_at(
        &app.join("volumetric_light.wgsl"),
        1,
        &[&["OLD_MAP_IN_SCENE_GROUP", "VL_MARCH"]],
    );
    check_at(
        &app.join("froxel.wgsl"),
        1,
        &[&["OLD_MAP_IN_SCENE_GROUP", "FROXEL_SOLVE"]],
    );
    // The fog pass keeps its shader in its Rust file, as one raw string.
    let path = app.join("volumetric_fog.rs");
    let code = std::fs::read_to_string(&path).expect("the fog pass");
    let shader = code
        .split_once("const FOG_SHADER: &str = r#\"")
        .and_then(|(_, rest)| rest.split_once("\"#;"))
        .expect("the fog pass's shader")
        .0;
    check_source(&path, shader.into(), 1, &[&["OLD_MAP_IN_SCENE_GROUP"]]);
}

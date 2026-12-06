//! The WGSL tripwire for the world materials: `wow_model.wgsl`, `terrain.wgsl` and the static
//! pass's `static_gx.wgsl` (in `benilla-world`) composed with naga_oil and validated with naga,
//! as Bevy's shader cache composes them ([`wgsl`]), over the vertex layouts and material defs
//! their pipelines take. A shader error otherwise shows only at
//! runtime, as a pipeline error and a blank model.

#[path = "support/wgsl.rs"]
mod wgsl;

use std::collections::HashMap;
use std::path::Path;

use naga_oil::compose::ShaderDefValue;

fn check(file: &str, variants: &[&[&str]]) {
    check_at(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/shaders")
            .join(file),
        variants,
    );
}

fn check_at(path: &Path, variants: &[&[&str]]) {
    let Some(modules) = wgsl::bevy_modules() else {
        return;
    };
    let path = path.to_path_buf();
    let file = path.file_name().unwrap().to_string_lossy().into_owned();
    let file = file.as_str();
    let source = std::fs::read_to_string(&path).expect(file);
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
        with(&["WOW_MERGED_FADE", "WOW_MERGED_SLOT", "VERTEX_COLORS"]),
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
    check_at(
        &path,
        &[&["TORCH_SHADOWS"], &["TORCH_SHADOWS", "GX_CUTOUT"]],
    );
}

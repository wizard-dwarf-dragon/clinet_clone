//! The build check of docs/architecture/renderer-interface.md, section 1b, word for word (its
//! bold left out):
//!
//! > The build check. The game side (Model and Controller crates) may depend on `bevy_ecs` and
//! > `bevy_app` (the database and the app host), never on `bevy_render`, `bevy_pbr` or wgpu, and
//! > never on an engine crate. The Model does not depend on `render-records` either: its scene
//! > snapshot uses the Model's own types, and only the renderer feeder (Controller) knows the
//! > interface. `render-records` holds the records and depends on neither Bevy nor wgpu. The
//! > rendering interface, `renderer`, is its own small crate that depends on the records only. Each
//! > adapter implements the rendering interface: it depends on the interface and the records, and
//! > on its engine; an engine of ours depends on the records only; the interface never depends on
//! > an adapter. Content loaders may use the records: they fill them in general terms (a WoW batch
//! > or a mod's glTF material becomes a `MaterialData`), and never see the interface (decided
//! > 2026-12-15). The app's start-up code is the one place that plugs the chosen adapter in behind
//! > the rendering interface. Until the mixed crates are split, they may call the interface, and
//! > their rendering code may use the adapter; every file of theirs that uses an adapter is
//! > counted, and the count may only go down (decided 2026-12-15). The build fails if any of these
//! > is broken, so the rule cannot slowly erode.
//!
//! One rule here goes beyond section 1b, which does not mention the tools: the tools may not use
//! the records either.
//!
//! For now (option A, decided 2026-12-18) three things differ from section 1b, each a row of the
//! ledger: the interface and the renderer feeder are written with Bevy's and wgpu's types, so both
//! depend on them; and `active-renderer`, one line naming the adapter the game runs on, is known to
//! the mixed crates.
//!
//! Plus the routing rule (decided 2026-12-18), which replaced the counted limits: every rendering
//! call the game makes goes through the rendering interface or the renderer feeder. clippy enforces
//! it, call by call (`clippy.toml`, run with warnings as errors by the scripts and by CI); this
//! check makes sure clippy's list misses no call of the two, and that nobody switches the rule off.
//!
//! Every crate's package is read from its folder (client-packages.md, section 3) and its role in
//! a View package from its name (section 3b). A crate that fits no package or role fails the check,
//! so nothing escapes the rules by its name or place.
//!
//! Dependencies are read across every kind (normal, build, dev) and every platform: a dependency
//! counts whether it is for tests, for build scripts or for one operating system only.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::Value;

/// The View packages and their records and interface crates (client-packages.md, section 3b).
const VIEW_PACKAGES: &[ViewPackage] = &[
    ViewPackage {
        folder: "crates/view/visual",
        records: "render-records",
        interface: "renderer",
    },
    ViewPackage {
        folder: "crates/view/audio",
        records: "audio-records",
        interface: "audio",
    },
];

/// Each adapter and the workspace crate of its engine, if its engine is one of ours (an outside
/// engine, such as Bevy, is not a workspace crate). An adapter that is not listed here fails the
/// check; a crate in a View package that is no records, interface, listed adapter or listed engine
/// fails too. A new adapter or engine is added here in the step that builds it.
const ADAPTERS: &[(&str, Option<&str>)] = &[("bevy-adapter", None)];

/// Outside engines and their parts, besides everything named `bevy*`, `wgpu*` or `naga*`: the game
/// side may not reach them. An outside engine an adapter uses is added here in the step that adds it.
const OUTSIDE_ENGINES: &[&str] = &[];

/// The Bevy crates the game side may depend on (section 1b); everything they need is allowed too.
const GAME_SIDE_BEVY: &[&str] = &["bevy_ecs", "bevy_app"];

/// This crate's own folder: its test names the reach-ins it counts, so it is not scanned.
const SELF_FOLDER: &str = "crates/tools/build-check";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Model,
    Controller,
    Content,
    Records,
    Interface,
    Adapter,
    Engine,
    /// `active-renderer`: names the adapter the game runs on, and nothing else.
    ActiveRenderer,
    App,
    Tool,
    /// A `crates/benilla-*` crate still mixing packages, waiting to be split.
    Mixed,
}

struct ViewPackage {
    folder: &'static str,
    records: &'static str,
    interface: &'static str,
}

struct Member {
    name: String,
    /// The crate's folder, relative to the workspace root, with `/` separators.
    folder: String,
    /// Every declared dependency: (name, kind), all kinds and all platforms.
    declared: Vec<(String, String)>,
    /// The declared dependencies the crate's code knows under another name (`x = { package =
    /// "…" }`): (package name, the name the code uses).
    renamed: Vec<(String, String)>,
}

struct Workspace {
    root: PathBuf,
    /// Workspace members by package id.
    members: BTreeMap<String, Member>,
    /// Package id -> name, for every package in the graph.
    names: BTreeMap<String, String>,
    /// Package id -> its dependencies of any kind, on every platform, with their kinds.
    resolved: BTreeMap<String, Vec<(String, Vec<String>)>>,
}

impl Workspace {
    fn get() -> &'static Workspace {
        static WS: OnceLock<Workspace> = OnceLock::new();
        WS.get_or_init(Workspace::read)
    }

    fn read() -> Workspace {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = Command::new(cargo)
            .args(["metadata", "--format-version", "1", "--locked"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("run cargo metadata");
        assert!(
            out.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let meta: Value = serde_json::from_slice(&out.stdout).expect("parse cargo metadata");
        let root = PathBuf::from(meta["workspace_root"].as_str().expect("workspace_root"));
        let member_ids: BTreeSet<&str> = meta["workspace_members"]
            .as_array()
            .expect("workspace_members")
            .iter()
            .map(|m| m.as_str().expect("member id"))
            .collect();
        let mut members = BTreeMap::new();
        let mut names = BTreeMap::new();
        for p in meta["packages"].as_array().expect("packages") {
            let id = p["id"].as_str().expect("id");
            let name = p["name"].as_str().expect("name").to_string();
            names.insert(id.to_string(), name.clone());
            if !member_ids.contains(id) {
                continue;
            }
            let manifest = Path::new(p["manifest_path"].as_str().expect("manifest_path"));
            let folder = manifest
                .parent()
                .expect("manifest folder")
                .strip_prefix(&root)
                .expect("member inside the workspace")
                .to_string_lossy()
                .replace('\\', "/");
            let declared = p["dependencies"]
                .as_array()
                .expect("dependencies")
                .iter()
                .map(|d| {
                    let kind = d["kind"].as_str().unwrap_or("normal").to_string();
                    (d["name"].as_str().expect("dep name").to_string(), kind)
                })
                .collect();
            let renamed = p["dependencies"]
                .as_array()
                .expect("dependencies")
                .iter()
                .filter_map(|d| {
                    let to = d["rename"].as_str()?;
                    Some((
                        d["name"].as_str().expect("dep name").to_string(),
                        to.to_string(),
                    ))
                })
                .collect();
            members.insert(
                id.to_string(),
                Member {
                    name,
                    folder,
                    declared,
                    renamed,
                },
            );
        }
        let mut resolved = BTreeMap::new();
        for node in meta["resolve"]["nodes"].as_array().expect("resolve nodes") {
            let id = node["id"].as_str().expect("node id").to_string();
            let deps = node["deps"]
                .as_array()
                .expect("deps")
                .iter()
                .map(|d| {
                    let kinds = d["dep_kinds"]
                        .as_array()
                        .expect("dep_kinds")
                        .iter()
                        .map(|k| k["kind"].as_str().unwrap_or("normal").to_string())
                        .collect();
                    (d["pkg"].as_str().expect("dep pkg").to_string(), kinds)
                })
                .collect();
            resolved.insert(id, deps);
        }
        Workspace {
            root,
            members,
            names,
            resolved,
        }
    }

    /// A member's role, or why it has none.
    fn role(&self, m: &Member) -> Result<Role, String> {
        let folder = m.folder.as_str();
        let name = m.name.as_str();
        let under = |p: &str| folder.starts_with(&format!("{p}/"));
        for v in VIEW_PACKAGES {
            if (name == v.records || name == v.interface)
                && folder != format!("{}/{name}", v.folder)
            {
                return Err(format!("{name} belongs in {}/{name}", v.folder));
            }
        }
        if name.ends_with("-adapter") && !under("crates/view") {
            return Err(format!(
                "{name} is named as an adapter outside crates/view/"
            ));
        }
        if let Some(v) = VIEW_PACKAGES.iter().find(|v| under(v.folder)) {
            return if name == v.records {
                Ok(Role::Records)
            } else if name == v.interface {
                Ok(Role::Interface)
            } else if ADAPTERS.iter().any(|(a, _)| *a == name) {
                Ok(Role::Adapter)
            } else if ADAPTERS.iter().any(|(_, e)| *e == Some(name)) {
                Ok(Role::Engine)
            } else if name == ACTIVE_RENDERER && v.folder == "crates/view/visual" {
                Ok(Role::ActiveRenderer)
            } else {
                Err(format!(
                    "{name} in {} is no records, interface, listed adapter, listed engine or \
                     `active-renderer`",
                    v.folder
                ))
            };
        }
        if under("crates/model") {
            Ok(Role::Model)
        } else if under("crates/controller") {
            Ok(Role::Controller)
        } else if under("crates/content") {
            Ok(Role::Content)
        } else if under("crates/app") {
            Ok(Role::App)
        } else if under("crates/tools") {
            Ok(Role::Tool)
        } else if folder
            .strip_prefix("crates/benilla-")
            .is_some_and(|rest| !rest.contains('/'))
        {
            Ok(Role::Mixed)
        } else {
            Err(format!("{name} at {folder} sits in no package folder"))
        }
    }

    fn roles(&self) -> BTreeMap<&str, Role> {
        self.members
            .values()
            .filter_map(|m| self.role(m).ok().map(|r| (m.name.as_str(), r)))
            .collect()
    }

    /// The names of every package `id` reaches: its own dependencies of every kind, then theirs
    /// (normal and build; an outside crate's tests are not part of the build).
    fn reach(&self, id: &str) -> BTreeSet<&str> {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut stack: Vec<&str> = self.resolved[id].iter().map(|(d, _)| d.as_str()).collect();
        while let Some(next) = stack.pop() {
            if seen.insert(next) {
                stack.extend(
                    self.resolved[next]
                        .iter()
                        .filter(|(_, kinds)| kinds.iter().any(|k| k != "dev"))
                        .map(|(d, _)| d.as_str()),
                );
            }
        }
        seen.iter().map(|d| self.names[*d].as_str()).collect()
    }

    /// Every package name the given outside crates need, themselves included.
    fn closure_of_outside(&self, wanted: &[&str]) -> BTreeSet<&str> {
        let mut out = BTreeSet::new();
        for (id, name) in &self.names {
            if wanted.contains(&name.as_str()) {
                out.insert(name.as_str());
                out.extend(self.reach(id));
            }
        }
        out
    }
}

fn is_engine_part(name: &str) -> bool {
    // Our own adapters are no part of an outside engine, whatever their names start with.
    if ADAPTERS
        .iter()
        .any(|(a, _)| *a == name || a.replace('-', "_") == name)
    {
        return false;
    }
    name.starts_with("bevy")
        || name.starts_with("wgpu")
        || name.starts_with("naga")
        || OUTSIDE_ENGINES.contains(&name)
}

fn fail_if_any(broken: &[String], rule: &str) {
    assert!(broken.is_empty(), "{rule}\n  {}", broken.join("\n  "));
}

#[test]
fn every_crate_sits_in_its_package_under_its_uml_name() {
    let ws = Workspace::get();
    let broken: Vec<String> = ws
        .members
        .values()
        .filter_map(|m| ws.role(m).err())
        .collect();
    fail_if_any(
        &broken,
        "every crate sits in its package folder and is named after its UML element \
         (client-packages.md, sections 3 and 3b):",
    );
}

#[test]
fn the_records_depend_on_nothing() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut broken = Vec::new();
    for m in ws.members.values() {
        if roles.get(m.name.as_str()) == Some(&Role::Records) && !m.declared.is_empty() {
            broken.push(format!("{} declares {:?}", m.name, m.declared));
        }
    }
    fail_if_any(
        &broken,
        "the records depend on nothing, of any kind (section 1b: neither Bevy nor wgpu; \
         restructure-plan.md, phase 0: 'gains any dependency'):",
    );
}

#[test]
fn the_interface_depends_on_its_records_only() {
    let ws = Workspace::get();
    let mut broken = Vec::new();
    for v in VIEW_PACKAGES {
        if let Some(m) = ws.members.values().find(|m| m.name == v.interface) {
            for (dep, kind) in &m.declared {
                let option_a = v.interface == "renderer" && OPTION_A_CRATES.contains(&dep.as_str());
                if dep != v.records && !option_a {
                    broken.push(format!("{} -> {dep} ({kind})", m.name));
                }
            }
        }
    }
    fail_if_any(
        &broken,
        "the interface is its own small crate that depends on the records only (and, under option A, \
         on the crates whose types its calls carry), so it never depends on an adapter (section 1b):",
    );
}

#[test]
fn each_adapter_implements_its_interface_and_its_engine_knows_only_the_records() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut broken = Vec::new();
    for m in ws.members.values() {
        let role = roles.get(m.name.as_str()).copied();
        if !matches!(role, Some(Role::Adapter | Role::Engine)) {
            continue;
        }
        let package = VIEW_PACKAGES
            .iter()
            .find(|v| m.folder.starts_with(&format!("{}/", v.folder)))
            .expect("adapters and engines sit in a View package");
        let own_engine = ADAPTERS
            .iter()
            .find(|(a, _)| *a == m.name)
            .and_then(|(_, e)| *e);
        for (dep, kind) in &m.declared {
            let ours = roles.contains_key(dep.as_str());
            let fine = !ours // an outside crate: the adapter's engine and its libraries
                || dep == package.records
                // An adapter implements its package's interface (the Adapter pattern).
                || (role == Some(Role::Adapter) && dep == package.interface)
                || (role == Some(Role::Adapter) && own_engine == Some(dep.as_str()));
            if !fine {
                broken.push(format!("{} -> {dep} ({kind})", m.name));
            }
        }
    }
    fail_if_any(
        &broken,
        "each adapter depends on the records, the interface it implements and its own engine; an \
         engine of ours on the records only; neither on any other crate of ours (section 1b):",
    );
}

#[test]
fn the_game_side_never_reaches_rendering() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let allowed = ws.closure_of_outside(GAME_SIDE_BEVY);
    let mut broken = Vec::new();
    for (id, m) in &ws.members {
        let role = roles.get(m.name.as_str()).copied();
        if !matches!(role, Some(Role::Model | Role::Controller)) {
            continue;
        }
        for name in ws.reach(id) {
            let theirs = roles.get(name).copied();
            // Option A: the feeder's calls carry Bevy's types; no other crate of the game side may.
            let option_a = m.name == FEEDER;
            let forbidden = (is_engine_part(name) && !allowed.contains(name) && !option_a)
                || matches!(
                    theirs,
                    Some(Role::Adapter | Role::Engine | Role::ActiveRenderer)
                )
                || (role == Some(Role::Model)
                    && matches!(theirs, Some(Role::Records | Role::Interface)));
            if forbidden {
                broken.push(format!("{} reaches {name}", m.name));
            }
        }
    }
    fail_if_any(
        &broken,
        "the game side may depend on bevy_ecs and bevy_app, never on bevy_render, bevy_pbr or \
         wgpu, and never on an engine crate; the Model does not depend on the records or the \
         interface either (section 1b):",
    );
}

#[test]
fn only_the_apps_start_up_code_plugs_in_an_adapter() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut broken = Vec::new();
    for m in ws.members.values() {
        let role = roles.get(m.name.as_str()).copied();
        for (dep, kind) in &m.declared {
            let ok = match roles.get(dep.as_str()) {
                // The mixed crates too, until they are split.
                Some(Role::Adapter) => {
                    matches!(role, Some(Role::App | Role::Mixed | Role::ActiveRenderer))
                }
                // The game's calls name the renderer it runs on, not the adapter.
                Some(Role::ActiveRenderer) => matches!(role, Some(Role::App | Role::Mixed)),
                // An engine of ours is used by its own adapter only.
                Some(Role::Engine) => ADAPTERS
                    .iter()
                    .any(|(a, e)| *a == m.name && *e == Some(dep.as_str())),
                // The interface is known to the feeder (Controller), the app's start-up, the
                // adapters that implement it, and the mixed crates until they are split.
                Some(Role::Interface) => matches!(
                    role,
                    Some(Role::Controller | Role::App | Role::Adapter | Role::Mixed)
                ),
                // The records: the interface, the adapters and engines, the feeder, the content
                // loaders (they fill the records in general terms; decided 2026-12-15), the app's
                // start-up, and the mixed crates until they are split.
                Some(Role::Records) => matches!(
                    role,
                    Some(
                        Role::Interface
                            | Role::Adapter
                            | Role::Engine
                            | Role::Controller
                            | Role::Content
                            | Role::App
                            | Role::Mixed
                    )
                ),
                _ => true,
            };
            if !ok {
                broken.push(format!("{} -> {dep} ({kind})", m.name));
            }
        }
    }
    fail_if_any(
        &broken,
        "the app's start-up code is the one place that plugs the chosen adapter in (and the mixed \
         crates until they are split); only the feeder, the start-up and the adapters know the \
         interface; the Model and the tools never use the records (section 1b):",
    );
}

#[test]
fn no_crate_knows_an_adapter_under_another_name() {
    let ws = Workspace::get();
    let mut broken = Vec::new();
    for m in ws.members.values() {
        for (dep, to) in &m.renamed {
            if ADAPTERS.iter().any(|(a, _)| a == dep) {
                broken.push(format!("{}: {dep} as {to}", m.name));
            }
        }
    }
    fail_if_any(
        &broken,
        "an adapter is always known by its own name, so a search for it finds \
         every use (renderer-interface.md, section 1b):",
    );
}

/// The `pub` re-exports in one file's code that hand rendering on: a `pub use` (of any
/// visibility wider than the file's own) whose path starts at an adapter, or at Bevy or another
/// outside engine, except the parts the game side may use (`bevy_ecs`, `bevy_app`, `bevy::ecs`,
/// `bevy::app`). Each is given as its path's first two names.
fn rendering_re_exports(code: &str) -> Vec<String> {
    let t = tokens(&blank_strings(code));
    let adapters: Vec<String> = ADAPTERS.iter().map(|(a, _)| a.replace('-', "_")).collect();
    let mut out = Vec::new();
    for k in 0..t.len() {
        if t[k] != Tok::Ident("use".into()) || k == 0 {
            continue;
        }
        // `pub use`, or `pub(crate) use` and the like.
        let public = t[k - 1] == Tok::Ident("pub".into())
            || (t[k - 1] == Tok::Ungroup
                && (1..k)
                    .rev()
                    .find(|&i| t[i] == Tok::Group)
                    .is_some_and(|i| i > 0 && t[i - 1] == Tok::Ident("pub".into())));
        if !public {
            continue;
        }
        let Some(Tok::Ident(first)) = t.get(k + 1) else {
            continue;
        };
        let second = match (t.get(k + 2), t.get(k + 3)) {
            (Some(Tok::Path), Some(Tok::Ident(n))) => n.as_str(),
            _ => "",
        };
        let rendering = adapters.contains(first)
            || (first == "bevy" && !matches!(second, "app" | "ecs"))
            || (first != "bevy"
                && is_engine_part(first)
                && !GAME_SIDE_BEVY.contains(&first.as_str()));
        if rendering {
            out.push(format!("{first}::{second}"));
        }
    }
    out
}

#[test]
fn nothing_outside_the_adapters_hands_rendering_on() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut broken = Vec::new();
    for m in ws.members.values() {
        if !outside_the_adapters(roles.get(m.name.as_str()).copied()) || m.folder == SELF_FOLDER {
            continue;
        }
        let mut files = Vec::new();
        files_under(&ws.root, &ws.root.join(&m.folder), &mut files);
        for f in files.iter().filter(|f| f.ends_with(".rs")) {
            let src = std::fs::read_to_string(ws.root.join(f)).unwrap_or_default();
            for path in rendering_re_exports(&strip_comments(&src)) {
                broken.push(format!("{f}: pub use {path}…"));
            }
        }
    }
    fail_if_any(
        &broken,
        "nothing outside the adapters re-exports Bevy's rendering or an adapter: a re-export would \
         let other files use them under a name no search finds (renderer-interface.md, section 1b):",
    );
}

#[test]
fn the_re_export_reader_reads_code_as_meant() {
    let found = rendering_re_exports(&strip_comments(
        "pub use bevy::app::AppExit; pub use bevy_ecs::prelude::*; use bevy::prelude::*;\n\
         pub use bevy::camera::visibility::Visibility as Vis; pub(crate) use bevy_render::X;\n\
         pub use bevy_adapter::SceneLight; // pub use bevy::pbr::Y;\n\
         pub use crate::view::Camera;",
    ));
    assert_eq!(
        found,
        ["bevy::camera", "bevy_render::X", "bevy_adapter::SceneLight"]
    );
}

// ---------------------------------------------------------------------------------------------
// Every rendering call goes through the rendering interface or the renderer feeder. clippy knows
// what a call really calls, so clippy enforces it, from the list in `clippy.toml`. The tests below
// keep that list complete and the rule switched on.
// ---------------------------------------------------------------------------------------------

/// The crate that names the adapter the game runs on.
const ACTIVE_RENDERER: &str = "active-renderer";

/// The renderer feeder's crate.
const FEEDER: &str = "renderer-feeder";

/// The outside crates whose types the interface's calls carry for now (option A, 2026-12-18).
const OPTION_A_CRATES: &[&str] = &[
    "bevy",
    "bevy_egui",
    "bytemuck",
    "image",
    "indexmap",
    "naga",
    "naga_oil",
    "wgpu",
];

/// The interface's own calls, made for the records: Bevy has no such call to forbid.
const OUR_OWN_CALLS: &[&str] = &[
    "submit_sky",
    "submit_light",
    "submit_view",
    "create_mesh",
    "create_material",
    "create_instance",
    "update_instance",
    "release_mesh",
    "release_material",
    "release_instance",
];

/// Calls clippy cannot be given by name, because Bevy makes them through a general Rust conversion
/// (`From`, `FromStr`): forbidding the conversion itself would forbid every use of it.
const CLIPPY_CANNOT_NAME: &[&str] = &[
    "main_entity_from_entity",
    "mesh_from_cuboid",
    "mesh_pipeline_view_layout_key_from_msaa",
    "projection_from_perspective_projection",
    "shader_def_val_from_str",
    "skinned_mesh_inverse_bindposes_from_vec",
    "texture_usages_from_camera3d_depth_texture_usage",
    "uniform_buffer_from",
];

/// The material definitions whose `AsBindGroup` derive writes Bevy calls of its own: (file, the
/// module holding that one definition). Only these may skip the rule outside the adapters and the
/// feeder. A new entry is a decision, not a convenience.
const DERIVED_MATERIALS: &[(&str, &str)] = &[
    (
        "crates/benilla-app/src/glue/add_material.rs",
        "add_ui_material",
    ),
    ("crates/benilla-app/src/ui_pass.rs", "ui_quad_material"),
    (
        "crates/benilla-app/src/world_shadow.rs",
        "cutout_shadow_caster_material",
    ),
    ("crates/benilla-assets/src/materials.rs", "liquid_ext"),
    (
        "crates/benilla-assets/src/materials.rs",
        "terrain_extension",
    ),
    ("crates/benilla-assets/src/materials.rs", "wow_model_ext"),
    ("crates/benilla-world/src/clouds/layer.rs", "cloud_ext"),
    ("crates/benilla-world/src/sky.rs", "sky_ext"),
    ("crates/benilla-world/src/sun/materials.rs", "celestial_ext"),
];

/// The code of a Rust file with its comments removed (string contents are kept).
fn strip_comments(src: &str) -> String {
    scrub(src, false)
}

/// Reads Rust source as the compiler does, far enough to tell code from comments and from
/// literals: line and nested block comments; plain, byte and raw strings (`r#"…"#`, any number of
/// `#`); char literals (`'"'`, `'\''`) apart from lifetimes (`'a`). Comments are removed, keeping
/// their line breaks; with `blank`, the contents of string literals are removed too, keeping their
/// quotes. Everything outside literals that is not ASCII becomes a space.
fn scrub(src: &str, blank: bool) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        let before = if i > 0 { c[i - 1] } else { ' ' };
        // A raw string: `r`, `br`, then `#`s and a quote, not inside a name (`for"` is no prefix).
        let raw_from = if ch == 'r' && !ident(before) {
            Some(i + 1)
        } else if ch == 'b' && c.get(i + 1) == Some(&'r') && !ident(before) {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_from {
            let hashes = c[j..].iter().take_while(|&&h| h == '#').count();
            j += hashes;
            if c.get(j) == Some(&'"') {
                out.extend(&c[i..=j]);
                let mut k = j + 1;
                while k < c.len()
                    && !(c[k] == '"'
                        && c[k + 1..]
                            .iter()
                            .take(hashes)
                            .filter(|&&h| h == '#')
                            .count()
                            == hashes)
                {
                    if !blank || c[k] == '\n' {
                        out.push(c[k]);
                    }
                    k += 1;
                }
                let close = (k + 1 + hashes).min(c.len());
                out.extend(&c[k.min(c.len())..close]);
                i = close;
                continue;
            }
        }
        if ch == '"' {
            out.push('"');
            let mut k = i + 1;
            while k < c.len() && c[k] != '"' {
                let n = if c[k] == '\\' { 2 } else { 1 };
                for &x in &c[k..(k + n).min(c.len())] {
                    if !blank || x == '\n' {
                        out.push(x);
                    }
                }
                k += n;
            }
            if k < c.len() {
                out.push('"');
            }
            i = k + 1;
            continue;
        }
        if ch == '\'' {
            // `'\…'` and `'x'` are char literals; `'a` with no closing quote is a lifetime.
            let end = if c.get(i + 1) == Some(&'\\') {
                (i + 3..c.len()).find(|&k| c[k] == '\'')
            } else if c.get(i + 2) == Some(&'\'') {
                Some(i + 2)
            } else {
                None
            };
            if let Some(e) = end {
                out.push_str("' '");
                i = e + 1;
                continue;
            }
            out.push('\'');
            i += 1;
            continue;
        }
        if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && c.get(i + 1) == Some(&'*') {
            let mut depth = 0;
            while i < c.len() {
                if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if c[i] == '\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        out.push(if ch.is_ascii() { ch } else { ' ' });
        i += 1;
    }
    out
}

#[derive(Debug, PartialEq)]
enum Tok {
    Ident(String),
    Path,
    Open,
    Close,
    Comma,
    Lt,
    Gt,
    /// `(` or `[`.
    Group,
    /// `)` or `]`.
    Ungroup,
    Other,
}

fn tokens(code: &str) -> Vec<Tok> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(code[s..i].to_string()));
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        out.push(match c {
            b':' if b.get(i + 1) == Some(&b':') => {
                i += 1;
                Tok::Path
            }
            b'{' => Tok::Open,
            b'}' => Tok::Close,
            b',' => Tok::Comma,
            b'<' => Tok::Lt,
            b'>' => Tok::Gt,
            b'(' | b'[' => Tok::Group,
            b')' | b']' => Tok::Ungroup,
            _ => Tok::Other,
        });
        i += 1;
    }
    out
}

/// Every file under `dir` (no build output), as paths relative to the workspace root.
fn files_under(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            files_under(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Everywhere but the adapters and engines, whose job rendering is.
fn outside_the_adapters(role: Option<Role>) -> bool {
    !matches!(
        role,
        Some(Role::Adapter | Role::Engine | Role::ActiveRenderer)
    )
}

/// The code with the contents of its string literals blanked out, so a word in a message is not
/// counted as code. Comments must be removed first ([`strip_comments`]).
fn blank_strings(code: &str) -> String {
    scrub(code, true)
}

#[test]
fn the_source_reader_tells_code_from_comments_and_literals() {
    let code = blank_strings(&strip_comments(
        "let a = r#\"say \"hi\" Camera\"#; let q = '\"'; let e = '\\''; fn f<'a>(x: &'a Camera) {}\n\
         let b = b\"Camera\"; let c = br\"Camera\"; // Camera\n\
         /* Camera /* nested */ Camera */ let d = \"x\\\"Camera\"; let z: Visibility;",
    ));
    // Only `&'a Camera` and `Visibility` are code.
    assert_eq!(code.matches("Camera").count(), 1, "{code}");
    assert_eq!(code.matches("Visibility").count(), 1, "{code}");
}

/// The names of the functions declared in `code`, in order.
fn function_names(code: &str) -> Vec<String> {
    let t = tokens(&blank_strings(&strip_comments(code)));
    t.windows(2)
        .filter_map(|w| match w {
            [Tok::Ident(kw), Tok::Ident(name)] if kw == "fn" => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// The code from `open` to the closing brace at the start of a line.
fn block<'a>(src: &'a str, open: &str) -> &'a str {
    let start = src.find(open).unwrap_or_else(|| panic!("no `{open}`"));
    let end = src[start..].find("\n}").expect("the block ends");
    &src[start..start + end]
}

/// The calls `clippy.toml` sends elsewhere: the definition named last in each entry's reason.
fn calls_clippy_knows(toml: &str) -> BTreeSet<String> {
    toml.lines()
        .filter(|l| l.trim_start().starts_with("{ path = "))
        .filter_map(|l| l.rsplit_once(": "))
        .filter_map(|(_, rest)| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn clippy_knows_every_call_of_the_interface_and_the_feeder() {
    let ws = Workspace::get();
    let read = |p: &str| std::fs::read_to_string(ws.root.join(p)).expect(p);
    let interface = read("crates/view/visual/renderer/src/lib.rs");
    let feeder = read("crates/controller/renderer-feeder/src/lib.rs");
    let mut defined: BTreeSet<String> = BTreeSet::new();
    defined.extend(function_names(block(&interface, "pub trait Renderer {")));
    defined.extend(function_names(block(&feeder, "impl RendererFeeder {")));
    // `name_*` stands for every definition that starts so: one Bevy call, one definition per pass type.
    let mut known = BTreeSet::new();
    for name in calls_clippy_knows(&read("clippy.toml")) {
        match name.strip_suffix('*') {
            Some(start) if defined.iter().any(|d| d.starts_with(start)) => {
                known.extend(defined.iter().filter(|d| d.starts_with(start)).cloned());
            }
            _ => {
                known.insert(name);
            }
        }
    }
    assert!(
        defined.len() > 300 && known.len() > 300,
        "the reader read nothing"
    );
    let excused: BTreeSet<String> = OUR_OWN_CALLS
        .iter()
        .chain(CLIPPY_CANNOT_NAME)
        .map(|s| s.to_string())
        .collect();
    let mut broken = Vec::new();
    for name in defined.difference(&known) {
        if !excused.contains(name) {
            broken.push(format!(
                "{name} is defined, but clippy.toml does not forbid Bevy's own"
            ));
        }
    }
    for name in known.difference(&defined) {
        broken.push(format!("clippy.toml names {name}, which nothing defines"));
    }
    for name in &excused {
        if known.contains(name) || !defined.contains(name) {
            broken.push(format!("{name} needs no excuse here any more"));
        }
    }
    fail_if_any(
        &broken,
        "for every call of the rendering interface and the renderer feeder, clippy.toml forbids \
         Bevy's own call everywhere else:",
    );
}

/// Where a file switches clippy's rule off: the module each `allow` stands on, or `?`.
fn switched_off(src: &str) -> Vec<String> {
    let code = strip_comments(src);
    let mut out = Vec::new();
    for (at, _) in code.match_indices("disallowed_methods") {
        let Some(after) = code[at..]
            .find(']')
            .map(|i| code[at + i + 1..].trim_start())
        else {
            out.push("?".into());
            continue;
        };
        let name = after
            .strip_prefix("mod ")
            .and_then(|m| m.split_once(" {"))
            .map(|(n, _)| n);
        out.push(name.unwrap_or("?").to_string());
    }
    // Wider switches that would carry this rule with them.
    for wide in ["allow(clippy::all", "allow(clippy::style", "allow(warnings"] {
        if code.contains(wide) {
            out.push(format!("{wide})"));
        }
    }
    out
}

#[test]
fn nobody_switches_the_routing_rule_off() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut found: BTreeSet<(String, String)> = BTreeSet::new();
    for m in ws.members.values() {
        let role = roles.get(m.name.as_str()).copied();
        if !outside_the_adapters(role) || m.name == FEEDER || m.folder == SELF_FOLDER {
            continue;
        }
        let mut files = Vec::new();
        files_under(&ws.root, &ws.root.join(&m.folder), &mut files);
        for f in files.iter().filter(|f| {
            f.ends_with(".rs") || f.ends_with("Cargo.toml") || f.ends_with("clippy.toml")
        }) {
            let src = std::fs::read_to_string(ws.root.join(f)).unwrap_or_default();
            if f.ends_with("clippy.toml") {
                // A crate's own clippy.toml would replace the workspace's list.
                found.insert((f.clone(), "its own clippy.toml".into()));
                continue;
            }
            for place in switched_off(&src) {
                found.insert((f.clone(), place));
            }
            // A material's module holds its one definition: no function of ours hides in it.
            for (_, module) in DERIVED_MATERIALS.iter().filter(|(file, _)| file == f) {
                let body = block(&src, &format!("mod {module} {{"));
                if !function_names(body).is_empty() {
                    found.insert((f.clone(), format!("a function inside {module}")));
                }
            }
        }
    }
    let expected: BTreeSet<(String, String)> = DERIVED_MATERIALS
        .iter()
        .map(|(f, m)| (f.to_string(), m.to_string()))
        .collect();
    let mut broken: Vec<String> = found
        .difference(&expected)
        .map(|(f, m)| format!("{f}: {m}"))
        .collect();
    broken.extend(
        expected
            .difference(&found)
            .map(|(f, m)| format!("{f}: {m} no longer needs its entry")),
    );
    let root = std::fs::read_to_string(ws.root.join("Cargo.toml")).expect("Cargo.toml");
    if root.contains("disallowed_methods") {
        broken.push("Cargo.toml sets the rule's level".into());
    }
    fail_if_any(
        &broken,
        "only the adapters, the feeder and the listed material definitions may call Bevy's \
         rendering themselves:",
    );
}

#[test]
fn the_routing_readers_read_code_as_meant() {
    assert_eq!(
        function_names("pub fn a() {} // fn b()\nconst fn c<'x>(f: fn(u8)) {} let s = \"fn d\";"),
        ["a", "c"]
    );
    assert_eq!(
        switched_off(
            "#[allow(clippy::disallowed_methods)]\nmod one {\n}\n// allow(disallowed_methods)\n\
             #![allow(clippy::disallowed_methods)]\nfn f() {}"
        ),
        ["one", "?"]
    );
    let toml = "{ path = \"bevy::X::y\", reason = \"goes through the renderer feeder: x_y\" },";
    assert_eq!(
        calls_clippy_knows(toml),
        BTreeSet::from(["x_y".to_string()])
    );
}

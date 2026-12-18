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
//! Plus the ratchet of docs/architecture/restructure-plan.md, phase 0, item 2: no new file may
//! appear in a mixed crate; the rendering reach-ins, and Bevy's rendering types named outside the
//! adapters, may not go up; and neither may the files of the mixed crates that use an adapter.
//!
//! Every crate's package is read from its folder (client-packages.md, section 3) and its role in
//! a View package from its name (section 3b). A crate that fits no package or role fails the check,
//! so nothing escapes the rules by its name or place.
//!
//! Dependencies are read across every kind (normal, build, dev) and every platform: a dependency
//! counts whether it is for tests, for build scripts or for one operating system only.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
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
            } else {
                Err(format!(
                    "{name} in {} is no records, interface, listed adapter or listed engine",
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
                if dep != v.records {
                    broken.push(format!("{} -> {dep} ({kind})", m.name));
                }
            }
        }
    }
    fail_if_any(
        &broken,
        "the interface is its own small crate that depends on the records only, so it never \
         depends on an adapter (section 1b):",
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
            let forbidden = (is_engine_part(name) && !allowed.contains(name))
                || matches!(theirs, Some(Role::Adapter | Role::Engine))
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
                // The mixed crates too, until they are split: counted, only going down.
                Some(Role::Adapter) => matches!(role, Some(Role::App | Role::Mixed)),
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
        "an adapter is always known by its own name, so the count of the files that use it sees \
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
         let other files use them under a name no count sees (renderer-interface.md, section 1b):",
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
// The ratchet (restructure-plan.md, phase 0, item 2). Its pinned numbers live in `pinned/`.
// ---------------------------------------------------------------------------------------------

/// The kinds of rendering reach-in, each counted per occurrence in code (comments are not code).
const REACH_INS: &[&str] = &[
    "bevy-mesh-components",
    "mesh-tag",
    "render-layers",
    "bevy-rendering-paths",
    "material-asset-stores",
];

/// Bevy's rendering modules, as `bevy::<module>` paths.
const RENDER_MODULES: &[&str] = &[
    "render",
    "pbr",
    "camera",
    "mesh",
    "light",
    "image",
    "core_pipeline",
    "post_process",
    "anti_alias",
    "gizmos",
    "shader",
    "sprite",
    "sprite_render",
    "ui_render",
    "solari",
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

/// The reach-ins in one file's code, in `REACH_INS` order.
fn count_reach_ins(code: &str) -> [usize; 5] {
    let t = tokens(code);
    let mut n = [0usize; 5];
    for k in 0..t.len() {
        let Tok::Ident(id) = &t[k] else { continue };
        match id.as_str() {
            "Mesh3d" | "MeshMaterial3d" | "Mesh2d" | "MeshMaterial2d" => n[0] += 1,
            "MeshTag" => n[1] += 1,
            "RenderLayers" => n[2] += 1,
            _ => {}
        }
        // `bevy_render::…`, `wgpu::…`: a rendering crate named directly.
        if t.get(k + 1) == Some(&Tok::Path)
            && id != "bevy"
            && is_engine_part(id)
            && !GAME_SIDE_BEVY.contains(&id.as_str())
        {
            n[3] += 1;
        }
        // `bevy::render…`, and every top-level item of a `bevy::{…}` group.
        if id == "bevy" && t.get(k + 1) == Some(&Tok::Path) {
            match t.get(k + 2) {
                Some(Tok::Ident(m)) if RENDER_MODULES.contains(&m.as_str()) => n[3] += 1,
                Some(Tok::Open) => {
                    let mut depth = 0;
                    let mut item_start = false;
                    for tok in &t[k + 2..] {
                        match tok {
                            Tok::Open => {
                                depth += 1;
                                item_start = depth == 1;
                                continue;
                            }
                            Tok::Close => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            Tok::Comma if depth == 1 => {
                                item_start = true;
                                continue;
                            }
                            Tok::Ident(m)
                                if depth == 1
                                    && item_start
                                    && RENDER_MODULES.contains(&m.as_str()) =>
                            {
                                n[3] += 1;
                            }
                            _ => {}
                        }
                        item_start = false;
                    }
                }
                _ => {}
            }
        }
        // `Assets<…Material…>`: a material asset store, read or written.
        if id == "Assets" && t.get(k + 1) == Some(&Tok::Lt) {
            let mut depth = 0;
            for tok in &t[k + 1..] {
                match tok {
                    Tok::Lt => depth += 1,
                    Tok::Gt => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    Tok::Ident(s) if s.contains("Material") => {
                        n[4] += 1;
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    n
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

fn pinned_path(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("pinned")
        .join(file)
}

fn read_pinned(file: &str) -> String {
    std::fs::read_to_string(pinned_path(file)).unwrap_or_default()
}

/// `BUILD_CHECK_LOWER=1 cargo test -p build-check` lowers the pinned numbers to what is measured,
/// and only when nothing grew. Nothing raises them.
fn lowering() -> bool {
    std::env::var_os("BUILD_CHECK_LOWER").is_some()
}

/// `BUILD_CHECK_RECOUNT=1 cargo test -p build-check` re-measures a counted list whose counter has
/// changed (its version is above the list's), up or down, and stamps the list with the new
/// version. Each recount is recorded in docs/architecture/ledger.md, section 5.
fn recounting() -> bool {
    std::env::var_os("BUILD_CHECK_RECOUNT").is_some()
}

#[test]
fn no_new_file_appears_in_a_mixed_crate() {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut now = Vec::new();
    for m in ws.members.values() {
        if roles.get(m.name.as_str()) == Some(&Role::Mixed) {
            files_under(&ws.root, &ws.root.join(&m.folder), &mut now);
        }
    }
    now.sort();
    let pinned_text = read_pinned("mixed-crate-files.txt");
    let pinned: BTreeSet<&str> = pinned_text.lines().filter(|l| !l.is_empty()).collect();
    let current: BTreeSet<&str> = now.iter().map(String::as_str).collect();
    let new: Vec<&str> = current.difference(&pinned).copied().collect();
    let gone: Vec<&str> = pinned.difference(&current).copied().collect();
    assert!(
        new.is_empty(),
        "no new file may appear in a mixed crate (restructure-plan.md, phase 0): new work goes \
         in its package folder. New:\n  {}",
        new.join("\n  ")
    );
    if gone.is_empty() {
        return;
    }
    assert!(
        lowering(),
        "files left the mixed crates: remove them from pinned/mixed-crate-files.txt in the same \
         commit (BUILD_CHECK_LOWER=1 does it):\n  {}",
        gone.join("\n  ")
    );
    std::fs::write(pinned_path("mixed-crate-files.txt"), now.join("\n") + "\n")
        .expect("write the pinned file list");
}

/// One ratchet: per crate folder and kind, the count measured now may not exceed `pinned/<file>`
/// (lines of "folder kind count"). Measured in every crate `measured_in` accepts, on each Rust
/// file's code with its comments removed. `rule` says why the count may not go up.
///
/// `version` is the version of the counter: it goes up whenever how this list is counted
/// changes. The list's first line, `# counter N`, says which version measured it (none: 1). A list
/// measured by an older counter is not compared; it is re-measured ([`recounting`]), and
/// scripts/pins-only-go-down.py reports that commit as a recount.
fn ratchet(
    file: &str,
    version: u32,
    kinds: &[&'static str],
    measured_in: impl Fn(Option<Role>) -> bool,
    count: impl Fn(&str) -> Vec<usize>,
    rule: &str,
) {
    let ws = Workspace::get();
    let roles = ws.roles();
    let mut measured: BTreeMap<(String, &str), usize> = BTreeMap::new();
    for m in ws.members.values() {
        if !measured_in(roles.get(m.name.as_str()).copied()) || m.folder == SELF_FOLDER {
            continue;
        }
        let mut files = Vec::new();
        files_under(&ws.root, &ws.root.join(&m.folder), &mut files);
        let mut sum = vec![0usize; kinds.len()];
        for f in files.iter().filter(|f| f.ends_with(".rs")) {
            let src = std::fs::read_to_string(ws.root.join(f)).unwrap_or_default();
            for (s, c) in sum.iter_mut().zip(count(&strip_comments(&src))) {
                *s += c;
            }
        }
        for (kind, n) in kinds.iter().zip(sum) {
            if n > 0 {
                measured.insert((m.folder.clone(), *kind), n);
            }
        }
    }
    let pinned_text = read_pinned(file);
    let pinned_version = pinned_text
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("# counter "))
        .map_or(1, |v| v.trim().parse().expect("pinned counter version"));
    let write = |measured: &BTreeMap<(String, &str), usize>| {
        let mut text = format!("# counter {version}\n");
        for ((folder, kind), n) in measured {
            writeln!(text, "{folder} {kind} {n}").expect("write to a string");
        }
        std::fs::write(pinned_path(file), text).expect("write the pinned counts");
    };
    assert!(
        pinned_version <= version,
        "pinned/{file} was measured by counter {pinned_version}, newer than this one ({version})"
    );
    if pinned_version < version {
        assert!(
            recounting(),
            "how pinned/{file} is counted changed (counter {pinned_version} -> {version}): \
             re-measure it with BUILD_CHECK_RECOUNT=1 and record the recount in \
             docs/architecture/ledger.md, section 5"
        );
        write(&measured);
        return;
    }
    let mut pinned: BTreeMap<(String, &str), usize> = BTreeMap::new();
    for line in pinned_text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let [folder, kind, n] = parts[..] else {
            panic!("pinned/{file}: bad line {line:?}");
        };
        let kind = *kinds
            .iter()
            .find(|k| **k == kind)
            .unwrap_or_else(|| panic!("pinned/{file}: unknown kind {kind:?}"));
        pinned.insert((folder.to_string(), kind), n.parse().expect("count"));
    }
    let mut grew = Vec::new();
    let mut fell = Vec::new();
    let keys: BTreeSet<_> = measured.keys().chain(pinned.keys()).cloned().collect();
    for key in keys {
        let now = measured.get(&key).copied().unwrap_or(0);
        let pin = pinned.get(&key).copied().unwrap_or(0);
        let line = format!("{} {}: {now}, pinned {pin}", key.0, key.1);
        if now > pin {
            grew.push(line);
        } else if now < pin {
            fell.push(line);
        }
    }
    assert!(grew.is_empty(), "{rule}. Grew:\n  {}", grew.join("\n  "));
    if fell.is_empty() {
        return;
    }
    assert!(
        lowering(),
        "counts went down: lower pinned/{file} in the same commit (BUILD_CHECK_LOWER=1 does \
         it):\n  {}",
        fell.join("\n  ")
    );
    write(&measured);
}

/// Everywhere but the adapters and engines, whose job rendering is.
fn outside_the_adapters(role: Option<Role>) -> bool {
    !matches!(role, Some(Role::Adapter | Role::Engine))
}

#[test]
fn the_rendering_reach_ins_only_go_down() {
    ratchet(
        "reach-ins.txt",
        1,
        REACH_INS,
        outside_the_adapters,
        |code| count_reach_ins(code).to_vec(),
        "the rendering reach-ins outside the adapters may not go up (restructure-plan.md, phase \
         0): new rendering goes through the rendering interface",
    );
}

#[test]
fn the_reach_in_counter_reads_code_as_meant() {
    let code = strip_comments(
        "use bevy::{prelude::*, render::{view::RenderLayers, mesh::Mesh}, pbr::X};\n\
         use bevy::camera::Camera; use bevy_render::Y; use wgpu::Z; use bevy_ecs::W;\n\
         // Mesh3d RenderLayers in a comment\n\
         /* MeshTag */ fn f(a: Res<Assets<StandardMaterial>>, b: ResMut<Assets<\n  Mesh>>) {\n\
         let s = \"// not a comment\"; spawn((Mesh3d(h), MeshMaterial3d(m), MeshTag(1))); }\n\
         fn g(m: ResMut<Assets<\n    WowModelMaterial,\n>>) {}",
    );
    // Paths: render and pbr (grouped), camera, bevy_render, wgpu. Comments do not count.
    assert_eq!(count_reach_ins(&code), [2, 1, 1, 5, 2]);
}

/// The code with the contents of its string literals blanked out, so a word in a message is not
/// counted as code. Comments must be removed first ([`strip_comments`]).
fn blank_strings(code: &str) -> String {
    scrub(code, true)
}

/// Bevy's rendering types that the reach-ins above do not see, by kind: code mostly names them
/// bare, as `bevy::prelude::*` brings them in. Our own types with the same name (`wmo::Material`,
/// a texture kind `Sprite`) are reached through our own paths, which are not counted.
const RENDERING_TYPES: &[(&str, &[&str])] = &[
    (
        "bevy-lights-and-shadows",
        &[
            "DirectionalLight",
            "SpotLight",
            "AmbientLight",
            "EnvironmentMapLight",
            "CascadeShadowConfig",
            "CascadeShadowConfigBuilder",
            "NotShadowCaster",
            "NotShadowReceiver",
            "DirectionalLightShadowMap",
            "PointLightShadowMap",
        ],
    ),
    (
        "cameras-and-view-settings",
        &[
            "Camera3d",
            "Camera2d",
            "Camera",
            "Projection",
            "PerspectiveProjection",
            "OrthographicProjection",
            "Msaa",
            "Tonemapping",
            "Bloom",
            "ClearColor",
            "ClearColorConfig",
            "RenderTarget",
            "Exposure",
            "DistanceFog",
        ],
    ),
    ("mesh-and-image-assets", &["Mesh", "Image"]),
    (
        "material-definitions",
        &[
            "StandardMaterial",
            "ExtendedMaterial",
            "MaterialExtension",
            "Material",
            "AsBindGroup",
            "MaterialPlugin",
            "UiMaterial",
            "Material2d",
        ],
    ),
    (
        "visibility-and-culling",
        &[
            "Visibility",
            "InheritedVisibility",
            "ViewVisibility",
            "NoFrustumCulling",
            "Aabb",
        ],
    ),
    (
        "ui-and-2d-drawing",
        &["Sprite", "ImageNode", "Text2d", "MaterialNode", "UiImage"],
    ),
    ("debug-drawing", &["Gizmos", "GizmoConfigStore"]),
    ("shader-assets", &["Shader"]),
];

/// Names that are also plain words in our code: counted only in the forms of Bevy's asset types,
/// `Assets<Mesh>`, `Handle<Image>`, `Mesh::from(…)`, `Image::new(…)`.
const ASSET_ONLY: &[&str] = &["Mesh", "Image"];

/// The kinds of [`RENDERING_TYPES`], in order: the pinned list's kind names.
fn rendering_type_kinds() -> Vec<&'static str> {
    RENDERING_TYPES.iter().map(|(kind, _)| *kind).collect()
}

/// Where the file declares an enum variant: the token of each variant's name, the first name of
/// an item in an enum's body (`Sprite` in `enum Kind { #[default] Sprite, Mesh(u32) }`).
fn enum_variants(t: &[Tok]) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for k in 0..t.len() {
        if t[k] != Tok::Ident("enum".into()) {
            continue;
        }
        let Some(open) = (k + 1..t.len()).find(|&i| t[i] == Tok::Open) else {
            continue;
        };
        let (mut braces, mut groups, mut item_start) = (1usize, 0usize, true);
        for (i, tok) in t.iter().enumerate().skip(open + 1) {
            match tok {
                Tok::Open => braces += 1,
                Tok::Close => {
                    braces -= 1;
                    if braces == 0 {
                        break;
                    }
                }
                Tok::Group => groups += 1,
                Tok::Ungroup => groups = groups.saturating_sub(1),
                Tok::Comma if braces == 1 && groups == 0 => {
                    item_start = true;
                    continue;
                }
                Tok::Ident(_) if braces == 1 && groups == 0 && item_start => {
                    out.insert(i);
                    item_start = false;
                }
                _ => {}
            }
        }
    }
    out
}

/// Where the path that ends at token `k` starts: the index of its first name. Crosses the groups
/// of a `use` (`bevy::{prelude::*, camera::Camera}` starts at `bevy`).
fn path_root(t: &[Tok], k: usize) -> usize {
    let mut root = k;
    loop {
        while root >= 2 && t[root - 1] == Tok::Path && matches!(t[root - 2], Tok::Ident(_)) {
            root -= 2;
        }
        // Inside a `…::{ … }` group: walk back to the group's `{`, then on along its path.
        let mut i = root;
        let mut depth = 0usize;
        while i > 0 {
            match t[i - 1] {
                Tok::Close => depth += 1,
                Tok::Open if depth > 0 => depth -= 1,
                Tok::Open => break,
                Tok::Ident(_) | Tok::Path | Tok::Comma | Tok::Other => {}
                _ => return root,
            }
            i -= 1;
        }
        if i >= 3 && t[i - 1] == Tok::Open && t[i - 2] == Tok::Path {
            if let Tok::Ident(_) = t[i - 3] {
                root = i - 3;
                continue;
            }
        }
        return root;
    }
}

/// The Bevy rendering types named in one file's code, in [`RENDERING_TYPES`] order.
///
/// A name counts wherever its path starts at Bevy (`bevy::…`, `bevy_render::…`, also inside a
/// `use bevy::{…}` group). A bare name counts unless the file declares an item of that name
/// itself (a `struct`, `enum`, `trait` or `union`: `struct Material` in the WMO loader); an enum
/// variant's own name, where it is declared, is not counted either. A path that starts anywhere
/// else (`crate::`, `wmo::`, `Kind::Sprite`) names one of our own items. A name brought in under
/// another (`Visibility as Vis`) counts under both. `Mesh` and `Image` are also plain words in our
/// code, so they count only where a `<` comes just before their path or a `::` just after them:
/// `Assets<Mesh>`, `Handle<bevy::image::Image>`, `Vec<Image>`, `Mesh::from(…)`, `Image::new(…)`;
/// not in `use bevy::mesh::Mesh;` (the uses that follow it count).
fn count_rendering_types(code: &str) -> Vec<usize> {
    let t = tokens(&blank_strings(code));
    let declared: BTreeSet<&str> = t
        .windows(2)
        .filter_map(|w| match (&w[0], &w[1]) {
            (Tok::Ident(kw), Tok::Ident(name))
                if matches!(kw.as_str(), "struct" | "enum" | "trait" | "union") =>
            {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect();
    let variants = enum_variants(&t);
    let kind_of = |id: &str| {
        RENDERING_TYPES
            .iter()
            .position(|(_, names)| names.contains(&id))
    };
    // The kind of a Bevy rendering type named at `k`, if this occurrence counts.
    let counted = |k: usize| -> Option<usize> {
        let Tok::Ident(id) = &t[k] else { return None };
        let kind = kind_of(id)?;
        if variants.contains(&k) {
            return None;
        }
        let root = path_root(&t, k);
        if ASSET_ONLY.contains(&id.as_str())
            && !(root > 0 && t[root - 1] == Tok::Lt)
            && t.get(k + 1) != Some(&Tok::Path)
        {
            return None;
        }
        if root < k {
            let Tok::Ident(first) = &t[root] else {
                unreachable!()
            };
            return (first == "bevy" || is_engine_part(first)).then_some(kind);
        }
        (!declared.contains(id.as_str())).then_some(kind)
    };
    let mut aliases: BTreeMap<&str, usize> = BTreeMap::new();
    for k in 0..t.len().saturating_sub(2) {
        if let (Tok::Ident(r#as), Tok::Ident(alias)) = (&t[k + 1], &t[k + 2]) {
            if r#as == "as" {
                if let Some(kind) = counted(k) {
                    aliases.insert(alias.as_str(), kind);
                }
            }
        }
    }
    let mut n = vec![0usize; RENDERING_TYPES.len()];
    for k in 0..t.len() {
        if let Some(kind) = counted(k) {
            n[kind] += 1;
        } else if let Tok::Ident(id) = &t[k] {
            if let Some(&kind) = aliases.get(id.as_str()) {
                let after_as = k > 0 && t[k - 1] == Tok::Ident("as".into());
                if !after_as && path_root(&t, k) == k {
                    n[kind] += 1;
                }
            }
        }
    }
    n
}

#[test]
fn the_rendering_types_named_outside_the_adapters_only_go_down() {
    ratchet(
        "rendering-types.txt",
        // 2 (2026-12-18): enum variants where declared, `type` aliases and `use … as` names,
        // paths inside `use` groups, `Mesh`/`Image` behind a full path, raw strings.
        2,
        &rendering_type_kinds(),
        outside_the_adapters,
        count_rendering_types,
        "Bevy's rendering types named outside the adapters may not go up (restructure-plan.md, \
         phase 0): new rendering goes through the rendering interface",
    );
}

#[test]
fn the_rendering_type_counter_reads_code_as_meant() {
    let code = strip_comments(
        "use bevy::prelude::*; use wmo::Material as WmoMaterial; // Camera in a comment\n\
         fn f(c: Query<&Camera>, m: ResMut<Assets<Mesh>>, i: Handle<Image>, v: Visibility) {\n\
         let s = \"a Camera in a message\"; let k = BlpKind::Sprite; let mesh = Mesh::new();\n\
         let w: crate::Image = todo!(); let d = bevy::light::DirectionalLight::default(); }\n\
         enum Picture { Image, Mesh }\n\
         pub struct Material { id: u32 } fn g(m: &Material) -> Material { todo!() }",
    );
    // Camera; Mesh twice and Image once (asset forms only); Visibility; DirectionalLight.
    // Not: the comment, the string, `wmo::Material`, `BlpKind::Sprite`, `crate::Image`, the
    // enum's own variants, the file's own `Material`.
    let mut want = vec![0; RENDERING_TYPES.len()];
    want[0] = 1;
    want[1] = 1;
    want[2] = 3;
    want[4] = 1;
    assert_eq!(count_rendering_types(&code), want);
}

#[test]
fn the_source_reader_tells_code_from_comments_and_literals() {
    let code = blank_strings(&strip_comments(
        "let a = r#\"say \"hi\" Camera\"#; let q = '\"'; let e = '\\''; fn f<'a>(x: &'a Camera) {}\n\
         let b = b\"Camera\"; let c = br\"Camera\"; // Camera\n\
         /* Camera /* nested */ Camera */ let d = \"x\\\"Camera\"; let z: Visibility;",
    ));
    let n = count_rendering_types(&code);
    let kind = |name: &str| {
        RENDERING_TYPES
            .iter()
            .position(|(_, names)| names.contains(&name))
            .unwrap()
    };
    // Only `&'a Camera` and `Visibility` are code.
    assert_eq!(n[kind("Camera")], 1, "{code}");
    assert_eq!(n[kind("Visibility")], 1, "{code}");
}

#[test]
fn the_rendering_type_counter_sees_through_every_disguise() {
    let kind = |name: &str| {
        RENDERING_TYPES
            .iter()
            .position(|(_, names)| names.contains(&name))
            .unwrap()
    };
    let one = |code: &str| count_rendering_types(&strip_comments(code));
    // An enum's own variant is one of our names where it is declared, and reached through its
    // enum's path; a Bevy type in the variant's fields still counts. (A variant brought in bare by
    // `use K::*` would count: the counter errs toward counting.)
    let n = one("enum K { #[default] Sprite, Other(Camera) } fn f(k: K) { let s = K::Sprite; }");
    assert_eq!(n[kind("Sprite")], 0);
    assert_eq!(n[kind("Camera")], 1);
    // A `type` declares nothing: the alias, its Bevy target and every use count.
    let n = one("type Camera = bevy::prelude::Camera; fn f(c: Query<&Camera>, d: Camera) {}");
    assert_eq!(n[kind("Camera")], 4);
    // A Bevy-rooted path counts even where the file declares the same name.
    let n = one("struct Camera; fn f(c: bevy::prelude::Camera) {}");
    assert_eq!(n[kind("Camera")], 1);
    // Inside a `use bevy::{…}` group, with or without a module in front; `use … as` counts both.
    let n = one(
        "use bevy::{prelude::*, camera::Camera, render::view::Visibility as Vis};\n\
         fn f(a: Vis, b: Vis) {}",
    );
    assert_eq!(n[kind("Camera")], 1);
    assert_eq!(n[kind("Visibility")], 3);
    // `Mesh` and `Image` only in their asset forms, Bevy-rooted or bare.
    let n = one("use bevy::mesh::Mesh; fn f(a: Vec<Image>, b: Option<bevy::mesh::Mesh>) {}");
    assert_eq!(n[kind("Mesh")], 2);
    // Another library's type of the same name, inside a group, is not Bevy's.
    let n = one("use avian3d::parry::bounding_volume::{Aabb as ParryAabb, BoundingVolume};");
    assert_eq!(n[kind("Aabb")], 0);
    // Our own paths and their aliases do not.
    let n = one("use wmo::Material as WmoMaterial; fn f(m: WmoMaterial) {}");
    assert_eq!(n[kind("Material")], 0);
}

/// Whether one file's code uses an adapter: names an adapter's crate (`bevy_adapter::…`).
/// Counted per file, so how the names are written (one `use` or full paths) does not matter.
fn uses_an_adapter(code: &str) -> bool {
    let names: Vec<String> = ADAPTERS.iter().map(|(a, _)| a.replace('-', "_")).collect();
    tokens(&blank_strings(code))
        .iter()
        .any(|t| matches!(t, Tok::Ident(id) if names.contains(id)))
}

#[test]
fn the_files_that_use_an_adapter_in_the_mixed_crates_only_go_down() {
    ratchet(
        "adapter-files.txt",
        1,
        &["files-using-an-adapter"],
        |role| role == Some(Role::Mixed),
        |code| vec![usize::from(uses_an_adapter(code))],
        "the files of the mixed crates that use an adapter may not go up (renderer-interface.md, \
         section 1b): new code calls the rendering interface, and rendering code moves into its \
         adapter",
    );
}

#[test]
fn the_adapter_use_reader_ignores_comments_and_strings() {
    assert!(uses_an_adapter(&strip_comments(
        "fn f(s: Res<bevy_adapter::SceneLight>) {}"
    )));
    assert!(uses_an_adapter(&strip_comments(
        "use bevy_adapter::{A, B};"
    )));
    assert!(!uses_an_adapter(&strip_comments(
        "// bevy_adapter::SceneLight\nlet s = \"bevy_adapter::deliver_sky\";"
    )));
}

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
            members.insert(
                id.to_string(),
                Member {
                    name,
                    folder,
                    declared,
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
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c as char);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1] as char);
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
        } else if c == b'"' && (i == 0 || b[i - 1] != b'\'') {
            in_str = true;
            out.push('"');
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if b[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
        } else {
            out.push(if c.is_ascii() { c as char } else { ' ' });
            i += 1;
        }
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
fn ratchet(
    file: &str,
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
    let mut pinned: BTreeMap<(String, &str), usize> = BTreeMap::new();
    for line in pinned_text.lines().filter(|l| !l.trim().is_empty()) {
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
    let mut text = String::new();
    for ((folder, kind), n) in &measured {
        writeln!(text, "{folder} {kind} {n}").expect("write to a string");
    }
    std::fs::write(pinned_path(file), text).expect("write the pinned counts");
}

/// Everywhere but the adapters and engines, whose job rendering is.
fn outside_the_adapters(role: Option<Role>) -> bool {
    !matches!(role, Some(Role::Adapter | Role::Engine))
}

#[test]
fn the_rendering_reach_ins_only_go_down() {
    ratchet(
        "reach-ins.txt",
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
    let mut out = String::with_capacity(code.len());
    let mut chars = code.chars().peekable();
    let mut in_str = false;
    let mut prev = ' ';
    while let Some(c) = chars.next() {
        if in_str {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                in_str = false;
                out.push('"');
            }
        } else {
            if c == '"' && prev != '\'' {
                in_str = true;
            }
            out.push(c);
        }
        prev = c;
    }
    out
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

/// The Bevy rendering types named in one file's code, in [`RENDERING_TYPES`] order. A name counts
/// when it is bare or its path starts at Bevy (`bevy::…`, `bevy_render::…`); a path that starts
/// anywhere else (`crate::`, `wmo::`, `Kind::Sprite`) names one of our own items, and so does a
/// name the file declares itself (`struct Material` in the WMO loader).
fn count_rendering_types(code: &str) -> Vec<usize> {
    let t = tokens(&blank_strings(code));
    let declared: BTreeSet<&str> = t
        .windows(2)
        .filter_map(|w| match (&w[0], &w[1]) {
            (Tok::Ident(kw), Tok::Ident(name))
                if matches!(kw.as_str(), "struct" | "enum" | "trait" | "type" | "union") =>
            {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect();
    let mut n = vec![0usize; RENDERING_TYPES.len()];
    for k in 0..t.len() {
        let Tok::Ident(id) = &t[k] else { continue };
        if declared.contains(id.as_str()) {
            continue;
        }
        let Some(kind) = RENDERING_TYPES
            .iter()
            .position(|(_, names)| names.contains(&id.as_str()))
        else {
            continue;
        };
        if ASSET_ONLY.contains(&id.as_str())
            && !(k > 0 && t[k - 1] == Tok::Lt)
            && t.get(k + 1) != Some(&Tok::Path)
        {
            continue;
        }
        let mut root = k;
        while root >= 2 && t[root - 1] == Tok::Path && matches!(t[root - 2], Tok::Ident(_)) {
            root -= 2;
        }
        if root < k {
            let Tok::Ident(first) = &t[root] else {
                unreachable!()
            };
            if first != "bevy" && !is_engine_part(first) {
                continue;
            }
        }
        n[kind] += 1;
    }
    n
}

#[test]
fn the_rendering_types_named_outside_the_adapters_only_go_down() {
    ratchet(
        "rendering-types.txt",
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

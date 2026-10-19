//! The dynamic-body wall: the world has **no `RigidBody::Dynamic`**, and most of the physics
//! trimming in `world_plugins.rs` is correct only while that holds.
//!
//! `WorldPlugins` disables `MassPropertyPlugin`, `ForcePlugin`, `IntegratorPlugin`, `SolverPlugin`,
//! `XpbdSolverPlugin`, `SolverBodyPlugin`, `CcdPlugin`, `IslandPlugin`, `JointPlugin` and
//! `PhysicsInterpolationPlugin`, runs `SubstepCount(1)` instead of avian's 6, and retires
//! `MassPropertySystems::UpdateColliderMassProperties`. Every one of those is justified by the same
//! sentence — *"the world has no dynamic bodies"* — and each would fail **silently**, as wrong
//! motion rather than a compile error, the day one appears.
//!
//! **Why this is a test and not a comment.** It already went wrong once in the other direction:
//! `.disable::<MassPropertyPlugin>()` was in place with exactly the right reasoning written beside
//! it, while `update_collider_mass_properties` kept running, because `ColliderBackendPlugin` — kept
//! for `update_collider_scale` — registers that system itself. Nothing caught it until a
//! `WOW_SYSTEM_TIMING=1` run showed one run of **181 ms** integrating trimesh volumes for a mass no
//! body reads. An invariant asserted only in prose is an invariant nothing checks.
//!
//! If you are here because this test failed: you added a dynamic body, which is a legitimate thing
//! to do. Re-enable the plugins that body needs, drop the run condition on
//! `MassPropertySystems::UpdateColliderMassProperties`, reconsider `SubstepCount`, and add the
//! kind to [`ALLOWED`] with the reason.
//!
//! Scope: this guards the *body kind* only. That no code reads a mass property today was checked by
//! hand when the run condition landed (`ColliderMassProperties`, `ComputedMass`, `CenterOfMass`,
//! `AngularInertia`: no readers anywhere); it is not asserted here, because a grep for those names
//! fires on prose and on unrelated geometry code, and a brittle wall is worse than none.

use std::path::{Path, PathBuf};

/// This test's own file name, the one file excluded from the scan.
const SELF: &str = "no_dynamic_bodies_wall.rs";

/// Body kinds the world may name, and why. `Dynamic` is deliberately absent.
const ALLOWED: &[(&str, &str)] = &[
    (
        "Static",
        "terrain, WMOs, doodads and one-sided collision: never integrated",
    ),
    (
        "Kinematic",
        "transports and attached hulls: they write Position/Rotation directly",
    ),
];

#[test]
fn the_world_names_no_dynamic_rigid_body() {
    let root = workspace_root();
    let mut offenders: Vec<String> = Vec::new();
    for path in workspace_sources(&root) {
        // This file names the forbidden kind itself — in the header, in the scan below and in the
        // failure message — so it is the one file the wall cannot read.
        if path.file_name().is_some_and(|f| f == SELF) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            // Prose may discuss the kind — the `.disable()` comments in `world_plugins.rs` exist to
            // explain exactly why there is none — and commented-out code is not active. Only code
            // counts.
            if line.trim_start().starts_with("//") {
                continue;
            }
            if line.contains("RigidBody::Dynamic") {
                let rel = path.strip_prefix(&root).unwrap_or(&path);
                offenders.push(format!("{}:{}", rel.display(), n + 1));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "RigidBody::Dynamic appears in the workspace, but `WorldPlugins` is trimmed for a world \
         without one (no mass properties, no solver, no integrator, no CCD, one substep). Read \
         this file's header before deleting the assert.\nFound at:\n  {}\nAllowed kinds: {}",
        offenders.join("\n  "),
        ALLOWED
            .iter()
            .map(|(k, why)| format!("{k} ({why})"))
            .collect::<Vec<_>>()
            .join(", "),
    );
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/benilla-world → the workspace root")
        .to_path_buf()
}

/// Every `.rs` under each crate's `src/`, `examples/` and `tests/`.
fn workspace_sources(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for crate_dir in std::fs::read_dir(root.join("crates"))
        .into_iter()
        .flatten()
        .flatten()
    {
        for sub in ["src", "examples", "tests"] {
            let dir = crate_dir.path().join(sub);
            if dir.is_dir() {
                collect_rs(&dir, &mut out);
            }
        }
    }
    out.sort();
    out
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
}

# The ledger: every known break of the rendering architecture

Status: **Open rows: 40; closed: 8 (2026-12-21).** It serves goal 1 (well-engineered software)
and goal 3 (the interfaces are our specifications) in [goals.md](goals.md): we cannot call the
rendering interface done while code goes around it, so every known way it does is written down
here.

This is phase 0, step 1 of [restructure-plan.md](restructure-plan.md). Each row is one break of
the rendering architecture in [renderer-interface.md](renderer-interface.md) and
[client-packages.md](client-packages.md). It names the step that removes it. **A row is closed
only by the commit that removes the break.** A commit cannot name itself, so the next commit that
touches this ledger writes the closing commit's hash into the row. Nobody closes a row by changing
the rule, the diagram or the count instead of the code, unless a design step decides that the
rule or the diagram was wrong, and the row cites that decision.

The running total of open rows is reported at the end of every step.

Rendering only, for now. The Controller's rows (input, the network, the camera, login secrets) are
drafted and come back after phase 2.

## How the rows are kept honest

- **The build check** (`crates/tools/build-check`) fails the build if a crate depends the wrong
  way across the rendering interface.
- **The routing rule (decided 2026-12-18).** Every rendering call the game makes goes through the
  rendering interface (`renderer`) or the renderer feeder (`renderer-feeder`), where it is declared
  with its full definition. clippy enforces it call by call: `clippy.toml` forbids Bevy's own
  function everywhere else, and the build check fails if a call is missing from that list or if
  anyone switches the rule off. Which way each call should flow, and with which types, is settled
  later. The rule replaced the counted limits: the counts in section 5 are as measured on
  2026-12-18, before it, and are no longer pinned. For part of that day a proxy crate,
  `render-api`, stood in its place; its text is kept in [proxy.txt](proxy.txt).

## 1. The independent review's findings (2026-12-15)

A fresh read-only checker reviewed the code against our architecture on 2026-12-15 (findings F1
to F11). A finding that holds several separate breaks is split into lettered rows, so each closes
on its own. Step numbers are those of restructure-plan.md.

| Row | The break | Removed by | Closed by |
|---|---|---|---|
| **F1** | The frame's light record carries engine state: the hand-over weight of the shadow between sun and moon (`FrameLight.directional_shadow`) and the shadow's reach (`shadow_distance`) | Phase 1, step 2: the record loses both; the reach moves to a `ShadowSettings` record. (Who decides the hand-over is row L2) | **closed** by the commit that deletes the old shadow map (L3.3, part 4) |
| **F2** | A point light's shadow slot is chosen outside any adapter (`PointLight.shadow_slot`), ranked by the light's strength at the player (`torch_shadow`) | Phase 2, step 2 (the record loses the slot; the adapter chooses the slots); phase 4d (the ranking by the player goes) | open |
| **F3** | The static scenery's cull, a rendering job, creates game objects (pick meshes, model parts, fades) and reads portal claims (`static_gx/cull.rs`) | Phase 4a | open |
| **F4** | At dawn and dusk the sun's and moon's shadow fades out (0 to 12 degrees) while their light does not, so a low sun shines through walls; between the two there is a moment with no shadow at all. A lighting bug, verified. Since L3.2 only the old shadow map does this (characters, models drawn one by one); it goes with that map in L3.3 | Phase 2, step 2, inside the adapter. Visible change, checked in game | **closed** by the commit that deletes the old shadow map (L3.3, part 4) |
| **F5** | One function (`build_light_data`) mixes three jobs: the Model's rules, the feeder's delivery and the adapter's admission and packing | Phase 3: the rules to the first Model crate, the describing to the feeder, admission and packing to `bevy-adapter` | open |
| **F6** | The zone light (`WowLighting`), a Model fact, holds rendering-only fields (glow, sky warp, sun disc size). Inside `benilla-world`, renderers read them from there | Phase 3 (the fields move to the adapter); phase 4f (the last readers go) | open |
| **F7** | M-era code was built inside the mixed crates instead of its package folders. The build check now stops new files; the existing ones are still there | Phase 3 | open |
| **F8** | Rendering code reads game objects: pick meshes, shadow occluders, world objects, the rig palette (unit and water state); `MeshTag` in 37 Rust files and 3 shader files | Phases 4a, 4b and 4d, each removing its part; closed by the last of them | open |
| **F9** | The build check promised by renderer-interface.md, section 1b, did not exist | Phase 0, step 2 | **closed, 5f13fd93** |
| **F10a** | Records with behaviour: they carry their own functions (`PointLight` answers its shadow slot, `LightTable` hides its list behind its own functions, `MaterialData` answers whether it fades) | Phase 1, step 2 for the light records; phase 4b for `MaterialData`, when materials first travel through the interface | open |
| **F10b** | `LightTable` has no fixed memory layout, though the records promise one | Phase 1, step 2: a list of lights of fixed layout, which a C or C++ engine reads as a count and a pointer to the first light | open |
| **F10c** | Colour spaces are mixed in the records: every colour in `FrameLight` is linear (`Fog.color` since the picture holds light, picture-in-light.md); `MaterialData.color_tint` is linear, `MaterialData.emission` is still gamma as authored | Phase 1, step 6 (one colour space, decided 2026-12-15); `MaterialData`'s colours with it | open |
| **F10d** | A path trick: whether a surface may show relief is decided by the folder its texture's file is in (creature, character, item, baked NPC textures) | Phase 4b | open |
| **F11a** | Documents that said something untrue: stale status lines, the protocol split, terms ("door"), "honest about today" notes | Phase 0 | **closed** by 105855dd and 601baf17 |
| **F11b** | Name clashes: `world::view` (a camera module named like our View package), `visibility` (named like Bevy's `Visibility`) | The camera module: the Controller's work, when the camera becomes a Model fact (outside this plan, on hold). `visibility`: phase 5, when the L3 draft is rebuilt | open |

## 2. The step M1, M2 and M4 designs against the code, and the light's route

These designs (crates/view/visual/render-records/DESIGN.md) list what they left undone, and rows L1a
and L1b are what routing the frame's light through the rendering interface (2026-12-15) left
undone. Each item is a break of the architecture.

| Row | The break | Removed by |
|---|---|---|
| **L1a** | The frame's light now goes through the rendering interface into the Bevy adapter (2026-12-15), but its packing into GPU rows (`pack_light_data` in `global_light.rs`, and `pack_monkey_frame` beside it, which reads the delivered sun for the night ramp) still lives in `benilla-world` and reads the adapter's slot back (`bevy_adapter::SceneLight`); the adapter itself only stores the calls. The water rows packed with the light come from the zone light (`WowLighting`) | Phase 2, step 2: the packing moves into the adapter; its water rows wait for phase 4e (water) |
| **L1b** | The rendering code that reads the frame's light sits in the mixed crates and reads the adapter's slot (`bevy_adapter::SceneLight`) directly, in 14 files: shadows, volumetric light and fog, sun shafts, the fog model, sky, clouds, the sun, water, the debug panel. Counted on 2026-12-18. Since L3.2 the near map's picture and slices (`bevy_adapter::NearMap`) are read the same way, in 4 files: `assets/mod.rs`, `lighting/global_light.rs`, `static_gx/render.rs`, `static_gx/torch_depth.rs`; 10 files of `benilla-world` now use the adapter (counted 2026-12-21) | Phase 4: each subsystem's step moves its readers into the adapter; closed by the last of them |
| **L2** | Which body (sun or moon) holds the OLD shadow map, and the hand-over between them, is decided outside any adapter (for the near map the adapter decides, `near_slices.rs` `body_up`, since L3.2) (`ShadowHandover`, `sun_shadow_strength`, `moon_shadow_weight` in `global_light.rs`; the shadow rig in `benilla-app/src/shadow_core.rs`) | Phase 2, step 2: the adapter's own choice. **Closed** by the commit that deletes the old shadow map (L3.3, part 4) |
| **L3** | No scene snapshot and no feeder: the describe step (`global_light.rs`, in a mixed crate) reads game state directly and fills the light records | Phase 3: the sky to the first Model crate, the describe half to the feeder |
| **L4** | Rows packed for the GPU straight from game state, not through records: the frame settings block (`MonkeyFrame`), the rain shelter grid, the per-model regions (bone palettes, rig tables, material animation rows) | The model regions: phase 4b. The rain shelter grid: phase 4e. The frame settings block: phase 4h |
| **L5** | The M1, M2 and M4 diagrams have not been compared box by box with the code (only M3 has, section 4). The M1 class diagram is visibly out of date: it draws `ambient`, `sun_color`, `sun_specular` and `sun_direction`, where the code has `sky` and the sun and moon as `SkySource`s | Phase 0, step 3 (next) |
| **L6** | `FrameLight` carries cost settings (`glow_tier`, and since L3.2 `sun_shadows`) and a debug switch (`fog_enabled`), which are not facts of the frame's light | Phase 1, step 2: the glow tier moves to the settings, and `sun_shadows` to the settings' `ShadowSettings` (phase-1-rendering-interface.md); the debug switch leaves the records (decided 2026-12-15) |
| **L7** | Lit particles (`wow_effect.wgsl`, `EFFECT_LIT`) take the full sun and moon without asking `sun_visibility`, so smoke indoors or under a roof is sunlit (rule 1 of l3-sun-shadows.md). Their draw pass binds only the light, not the near map; found by the L3.2 review, 2026-12-18 | Step H, when the effects get real lighting: their pass binds the scene's shadow inputs (as the fog's `air_scene_group`) and each particle asks as a point in the air |

## 3. Breaks our design documents name

| Row | The break | Removed by |
|---|---|---|
| **D1** | Each off-world picture (portraits, the character pane, UI models) registers its own GPU light buffer (renderer-interface.md, section 2) | Phase 4i: camera views with their own light |
| **D2** | Game code reads Bevy's picking and render state directly instead of the frame's results (renderer-interface.md, section 2) | Not in the plan yet: picking through the frame's results is not assigned to a step |
| **D3** | Water reads the World directly (heights, weather, indoors) instead of receiving them through the scene snapshot (restructure-plan.md, phase 4e) | Phase 4e |

## 4. The step M3 design against the code

The M3 diagrams (crates/view/visual/render-records/DESIGN.md, step M3) were compared box by box
with the code. Our rule is that the diagrams are the architecture, so each difference is a break
of the code, unless we decide in a design step that the diagram was wrong (decided 2026-12-15).

| Row | The diagram says | The code does | Removed by |
|---|---|---|---|
| **M3a** | Calls go loader → renderer feeder → rendering interface → adapter; in the sequence, the loader hands its record to the adapter | No feeder and no rendering interface exist. The records go to code that builds the Bevy materials itself: `model_render`, `static_gx`, particles, `terrain_stream`, `world_assets` in `benilla-assets`, and `pipe_warm/menagerie.rs` in `benilla-app` | Phase 4: each step whose subsystem's materials go through the interface (4a, 4b, 4c, 4g and the rest); closed by the last of them |
| **M3b** | The WoW describe step is a WoW loader in Content, and the only place WoW words live | It is `benilla-world/src/wow_material.rs`, a mixed crate; it uses a Bevy type (an image handle, to read a texture's path) and asks `benilla-assets` for a sampler mode. WoW facts are also turned into whole records elsewhere: `world_assets` (blend, wind, distance fade, from the batch and "is a WMO"), `terrain_stream` (tree wind from an object's label), `model_render` (its twins' records) | Phase 3: all of it moves to the content crate for WoW translations, without Bevy types. (Content crates may use the records: decided 2026-12-15, renderer-interface.md section 1b) |
| **M3c** | Translate, the bit table and the GPU material are the Bevy adapter's | `surface_bits.rs` and `materials.rs` are in `benilla-assets`, a mixed crate, where `world_assets` also builds GPU materials itself. Part of the translation is in `benilla-world`: the static path's bits (`static_gx/bake.rs`), the material cache key and the choice of twins (`model_render.rs`). `perf/blend_check.rs` and `pipe_warm/menagerie.rs` use the bit table directly | Phase 3: all of it moves to `bevy-adapter`; the last two go with phase 4k |
| **M3d** | `MaterialData` holds base texture, wrap, normal map, uv and colour animation, UI clip, a field named `layer_order`, and vertex colours that may be "none" | The record has the base texture, filled in for cutouts only, and none of the other five (they and the animation travel beside it), names the field `coplanar_layer`, has no "none" for vertex colours, and has `two_sided` and `sort_order`, which the diagram lacks | Phase 4b, when materials first travel through the interface: its design settles the record's fields; the diagram and the code are made to match |
| **M3e** | The class diagram's namespace is named `Records_benilla_render`, the crate's old name | The crate is `render-records` | Phase 0: the diagram follows the names decided in the sixth revision of renderer-interface.md (**closed**, 601baf17) |

## 5. The rendering reach-ins (counts)

Code outside the adapters that uses Bevy's rendering directly, counted by the build check in code
(comments do not count), per crate. The numbers are occurrences, not files. In `benilla-app` and
`benilla-world` most of them are game code going around the rendering interface. `benilla-water`
and `benilla-assets` are mostly rendering code: adapter work in the wrong place. Since
2026-12-18 the calls go through the rendering interface or the renderer feeder (section 7); the
types are still named directly. The numbers below are no longer pinned.

| Row | The reach-in | benilla-app | benilla-world | benilla-water | benilla-assets | Total | Removed by |
|---|---|---|---|---|---|---|---|
| **R1** | Bevy meshes and their materials, 3D and 2D (`Mesh3d`, `MeshMaterial3d`, `Mesh2d`, `MeshMaterial2d`) | 100 | 94 | 4 | 0 | 198 | Phase 4, every step, 4k (tools and debug views) included |
| **R2** | `MeshTag`, a per-instance number the shaders read | 62 | 54 | 0 | 0 | 116 | Phases 4a, 4b, 4c, 4e, 4g, 4i, 4j and 4k, each its own uses |
| **R3** | `RenderLayers`, which camera sees what | 72 | 29 | 1 | 0 | 102 | Phases 4b, 4d, 4e, 4f, 4g, 4i, 4j and 4k, each its own uses |
| **R4** | Engine crates named in code: Bevy's rendering modules (`render`, `pbr`, `camera`, `mesh`, `light`, `image`, `core_pipeline`, `post_process`, `anti_alias`, `gizmos`, `shader`, `sprite`, `sprite_render`, `ui_render`, `solari`), wgpu, naga, and `bevy_*` crates other than `bevy_ecs` and `bevy_app` (such as `bevy_egui`, `bevy_winit`); never our own adapters (`bevy_adapter`), whose use is counted per file instead | 398 | 342 | 132 | 76 | 948 | Phase 4, every step; `benilla-assets` in 4l (content loaders) |
| **R5** | Material stores read or changed (`Assets<…Material…>`) | 65 | 48 | 7 | 1 | 121 | Phase 4b, and each step whose subsystem owns materials; `benilla-assets` in 4l |
| | | | | | | **1,485** | |

The reach-ins above miss Bevy's rendering types that code names bare, as `bevy::prelude::*` brings
them in. The build check counted them too (from 2026-12-15 to 2026-12-18), wherever its path starts at Bevy (inside a `use bevy::{…}` group too) or it is bare.
Not counted: our own items of the same name (a bare name the file declares as a `struct`, `enum`,
`trait` or `union`, an enum variant where it is declared, a path that starts at our own crates);
another library's type of the same name (`avian3d::…::Aabb`). A `type` alias and a `use … as` name
count like the type they stand for. `Mesh` and `Image` are plain words in our code too, so they
count only where a `<` comes just before their path or a `::` just after them (`Assets<Mesh>`,
`Handle<bevy::image::Image>`, `Vec<Image>`, `Mesh::from(…)`). They may only go down, and reach zero
at the end of phase 4.

| Row | Bevy's rendering types, by kind | benilla-app | benilla-world | benilla-water | benilla-assets | Total | Removed by |
|---|---|---|---|---|---|---|---|
| **R6** | Lights and shadow settings (`DirectionalLight`, `SpotLight`, `AmbientLight`, `CascadeShadowConfig`, `NotShadowCaster`…) | 20 | 2 | 0 | 0 | 22 | Phase 4d (light and shadows) |
| **R7** | Cameras and view settings (`Camera`, `Camera3d`, `Projection`, `Msaa`, `Tonemapping`, `ClearColor`, `RenderTarget`…) | 280 | 117 | 56 | 0 | 453 | Phase 4, every step that owns a view |
| **R8** | Mesh and image assets (`Assets<Mesh>`, `Handle<Image>`, `Mesh::…`, `Image::…`) | 415 | 297 | 47 | 149 | 908 | Phase 4, every step; `benilla-assets` in 4l |
| **R9** | Material definitions (`StandardMaterial`, `ExtendedMaterial`, `Material`, `AsBindGroup`, `MaterialPlugin`…) | 39 | 71 | 0 | 21 | 131 | Phase 4b, and each step whose subsystem owns materials; `benilla-assets` in 4l |
| **R10** | Visibility and culling (`Visibility`, `InheritedVisibility`, `ViewVisibility`, `NoFrustumCulling`, `Aabb`) | 267 | 251 | 9 | 0 | 527 | Phase 4, every step |
| **R11** | 2D and UI drawing (`Sprite`, `ImageNode`, `Text2d`, `MaterialNode`, `UiImage`) | 100 | 0 | 0 | 0 | 100 | Phase 4, the UI's step |
| **R12** | Debug drawing (`Gizmos`, `GizmoConfigStore`) | 3 | 0 | 3 | 0 | 6 | Phase 4k (tools and debug views) |
| **R13** | Shader assets (`Shader`) | 35 | 11 | 3 | 5 | 54 | Phase 4, every step; `benilla-assets` in 4l |
| | | | | | | **2,201** | |

The files of the mixed crates that use an adapter (section 1b), as counted on 2026-12-18: 7 in `benilla-app`, 6 in `benilla-world`, 3 in `benilla-water`
(rows L1a and L1b).

### Recounts

Recounts happened while the counts were pinned (until 2026-12-18): when we changed how a list was
counted, it was measured again. Each one is recorded here.

| Date | List, counter | What changed in the counting | Effect |
|---|---|---|---|
| 2026-12-18 | `rendering-types.txt`, counter 1 to 2 | Closes the holes the review of cc6bc2eb found: an enum variant counted where it is declared; a `type` alias hid a Bevy type in its whole file; `use … as` names went uncounted; a name inside a `use` group was read without the path in front of the group; `Mesh` and `Image` behind a full Bevy path (`Handle<bevy::image::Image>`) went uncounted; raw strings and the char `'"'` hid the code after them | R7 −1 (`CollisionLayer::Camera`); R10 −2 (the physics library's `Aabb`, not Bevy's); R11 −1 (`BlpVariant::Sprite`); R8 +15 (full-path uses that were always there). Total 2,190 to 2,201 |

## 6. Closed rows

| Row | Closed by | How it was checked |
|---|---|---|
| F9 | 5f13fd93 | The build check runs in `scripts/check.sh` and `scripts/gates.sh`, and in CI for pull requests from forks and manual runs |
| F11a | 105855dd and 601baf17 | Independent checkers compared the documents with the code and the plan |
| M3e | 601baf17, following the sixth revision's names | The diagram's namespace matches the crate's name |
| L1c | The commit that fixes the review of cc6bc2eb (2026-12-18) | The adapter's own plugin schedules its delivery steps, at the places program start-up hands it (`benilla_world::Delivery`); the game's lighting plugin only orders those places. An independent checker confirmed the frame's order is unchanged |
| L1d | The same commit | `launcher` and `world-viewer` make the adapter and plug it in; `benilla_app::run` and `worldview::run` take it. The headless schedule test in `game_plugins.rs` still plugs it in itself: test code builds its own app |
| F1, F4, L2 | The commit that deletes the old shadow map (L3.3, part 4; the next commit here writes its hash) | The record holds neither the hand-over weight nor the reach; one map answers, chosen by the adapter (`near_slices.rs`, `body_up`), with no fade at low sun. A search finds no other shadow light in the code |

## 7. What routing the calls left open (2026-12-18)

Every rendering call now goes through the rendering interface or the renderer feeder, with Bevy's
own types (option A, decided 2026-12-18). That leaves three breaks.

| Row | The break | Removed by |
|---|---|---|
| **O1** | The rendering interface and the renderer feeder are written with Bevy's and wgpu's types, so both depend on them (renderer-interface.md, section 1b: the interface depends on the records only), and the feeder calls Bevy itself instead of the interface | Phase 4: each subsystem's calls get our own records and flow from the feeder into the interface; closed by the last of them |
| **O2** | Rendering that does not pass through either: the calls Bevy's `AsBindGroup` derive writes for our eight material definitions (the build check lists them); four places that name Bevy's systems (`prepare_assets`, `prepare_erased_assets`) to order the schedule; one registered hook (`add_visibility_class`); two standard-library calls on engine types (`Error::source`, `extend`) | Phase 4: with the materials (4b) and each subsystem that moves into the adapter |
| **O3** | Eight calls clippy cannot name, because Bevy makes them through a general conversion (`From`, `FromStr`). They are routed, but nothing stops a new one from going around (`CLIPPY_CANNOT_NAME` in the build check) | Phase 4, when our own types replace the converted ones |

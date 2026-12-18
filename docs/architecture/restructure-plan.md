# Putting rendering behind the rendering interface: the plan (option C)

Status: **Plan, 2026-12-15, second draft. Phases 0 to 2 approved 2026-12-15; phases 3 to 5 waiting for review.** It follows our goals in
[goals.md](goals.md), which come first. This plan breaks the work into
phases and steps. Every step still gets its own design (diagrams, plain English), our approval,
its checks, and an in-game check before the next one starts.

## Why this plan exists

Our architecture ([renderer-interface.md](renderer-interface.md),
[client-packages.md](client-packages.md)) says every rendering engine sits behind **one rendering
interface**, with one **adapter** per engine, and that new code goes into its package folder.
When this plan was written (2026-12-15), we had not built the rendering interface or the adapter.
Every step from M0 to M4 was built around them: the records existed, but nothing reached rendering
through the interface, game code created Bevy meshes and materials itself, and engine decisions
(which body the shadow holds, which lights get shadow slots) lived outside any adapter. An
independent review (2026-12-15) rated the code about 15% of the way to "a new engine drops in".
The rendering interface and the Bevy adapter now exist, with the frame's light as their first
traffic (renderer-interface.md, sections 3b and 3d); everything else still goes around them, and
the ledger counts what is left.

**Our rule from now on: done wrong is not done.** Everything built since M0 counts as **not done**
until it passes through the rendering interface into an adapter. We keep that code as working
material (option C) instead of rolling back, because most of its content is right and only its
place and its seams are wrong. Each piece gets one of three verdicts in this plan: **keep**,
**move**, or **rebuild**.

**What this plan produces is a specification.** The rendering interface is more than a contract
between the client and Bevy: it is the specification our own C++ engine will later be built toward
([goals.md](goals.md)). Each phase below writes part of it, and each subsystem moved behind the
interface adds its chapter and its contract tests. The contract tests check the Bevy adapter today;
later they are the conformance suite our own engine must pass. We do not test the specification
with another engine until we have it: no second engine is part of this plan.

## The phases

```mermaid
flowchart TB
    P0["Phase 0: guardrails<br/>ledger of every rule break,<br/>an architecture test that fails the build,<br/>documents corrected"]
    P1["Phase 1: the rendering interface is born<br/>interface crate, contract tests,<br/>a headless test adapter,<br/>records without engine state"]
    P2["Phase 2: the Bevy adapter is born<br/>bevy-adapter crate behind the interface;<br/>the frame's light goes through it first"]
    P3["Phase 3: the M-era pieces get their homes<br/>adapter, Model, feeder, content;<br/>each piece's verdict carried out"]
    P4["Phase 4: every subsystem through the interface<br/>one subsystem per step:<br/>scenery, models, terrain, shadows,<br/>water, sky, effects, views, UI overlay"]
    P5["Phase 5: lighting resumes<br/>L3, L4 ... built inside the adapter,<br/>through the interface"]
    P0 --> P1 --> P2 --> P3 --> P4 --> P5
```

**The order we took (decided 2026-12-15).** Phase 1's design step was replaced by the Adapter
pattern itself: "it's just an interface adapter pattern; trace the calls, route each one through
the interface." So the interface crate (phase 1, step 3) and the Bevy adapter (phase 2, steps 1
and 2) were built together with their first traffic, the frame's light, before phase 1's other
steps. Those steps still come, before phase 3: the light records cleaned (step 2), the headless test
adapter (step 3), the calls add up (step 4), the contract tests (step 5) and one colour space
(step 6). The interface's calls and the adapter's inside are drawn in renderer-interface.md,
sections 3b and 3d.

### Phase 0: guardrails (no visual change; 3 steps)

1. **The ledger** ([ledger.md](ledger.md)). One public document listing every known place the
   code breaks the rendering architecture: the review's findings (F1 to F11), the breaks the M
   designs list, and the reach-in counts (game code creating Bevy meshes and materials,
   `MeshTag`, render layers, Bevy rendering imports outside the adapter). Each row names the phase
   and step that removes it. A row is closed only by the commit that removes the break. The
   Controller's rows join after phase 2. A separate check (`scripts/pins-only-go-down.py`) fails
   any commit that raises the build check's pinned numbers, except a recount: when we change how a
   list is counted, its counter's version goes up and it is measured again, recorded in the
   ledger (decided 2026-12-18).
2. **The architecture test.** A check that fails the build when:
   - the records crate gains any dependency;
   - an adapter depends on anything but the records, the rendering interface it implements and
     its own engine (never on a game crate);
   - a Model or Controller crate depends on Bevy's rendering, wgpu, or an adapter;
   - **a ratchet:** a new file appears in a mixed crate, or the number of rendering reach-ins
     outside the adapter goes **up**. Each step may only lower the counts, and lowers the
     ratchet with it.

   This is the check renderer-interface.md section 1b promised; it was built in 5f13fd93.

3. **The M1, M2 and M4 diagrams compared with the code**, box by box, as the M3 diagram was
   (ledger row L5). Each difference becomes a ledger row: the diagram is the architecture, so the
   code is what is wrong, unless a design step decides otherwise (decided 2026-12-15).

Also in phase 0: correct the documents that say something untrue (status lines that say "nothing
is built", the protocol split contradiction), compare the M3 diagram with the code (each
difference a ledger row), and use our terms everywhere: **rendering interface**, adapter,
records, feeder.

### Phase 1: the rendering interface is born (design step, then 5 build steps)

1. **Design**, diagrams first. *Replaced by the Adapter pattern (see "The order we took"); the
   calls are drawn in renderer-interface.md, section 3b, and its first calls are the frame's light,
   `submit_sky` and `submit_light`. What follows still holds for the records:*
   only the calls phase 2 uses (submit the frame, render, results, and the call counts), and the
   records they carry (decided 2026-12-15). The calls that create, update and release meshes,
   textures, materials and instances come in phase 4, each with the subsystem that first needs
   it. The light records are cleaned of engine state: `FrameLight` loses `directional_shadow` and
   `shadow_distance`; shadow costs become a `ShadowSettings` record; the glow tier moves to the
   settings, and the debug fog switch leaves the records (decided 2026-12-15). `PointLight` loses
   `shadow_slot` in phase 2, step 2, when the adapter picks the slots. Every call and record is
   written as **specification**: what it means and does, which need of the client asks for it,
   and nothing only Bevy would understand.
2. **The light records cleaned** as the design says, with records that are plain data (no
   functions of their own) and a fixed layout a C or C++ engine can read. *No visual change.*
3. **Build the interface crate** (`renderer`, in `crates/view/visual/`, per our naming table) and
   **a headless test adapter** that needs no GPU and keeps a record of every call it handles.
4. **The "calls add up" test, layer 1:** `Counting`, wrapped around the plugged-in adapter, counts
   every call sent through the rendering interface, by kind (built 2026-12-15); every adapter counts
   every call it receives. Every frame the two must be equal, in the
   contract tests and in the running game. With layer 3 this gives **three numbers per kind that
   must be the same**: the calls sent through the interface, the calls the adapter received, and the
   calls that actually happened in the engine, read from the engine's side. We keep all three
   counters ourselves (the third counted from the engine's record or trace), the same size, and
   they wrap around the same way when they overflow, so we compare only whether they match.
5. **Contract tests** every adapter must pass (later: the conformance suite for our own engine):
   results returned as a copy and labelled with their frame, a lost device reported, a refused
   call, and a scripted frame whose calls are compared with a stored expected sequence. The tests
   of handles (stale handles, release while in use) come in phase 4 with the handle calls.
6. **One colour space for every record** (decided 2026-12-15): every colour linear, and a point
   light's colour and strength apart. Its own step, because it is the same picture only within
   rounding: checked with screenshots at the same view.

### Phase 2: the Bevy adapter is born (2 to 3 steps)

1. **`bevy-adapter` crate** in `crates/view/visual/`. It implements the rendering interface: it
   depends on the interface, the records and Bevy. The launcher plugs it in behind the rendering
   interface. (Started 2026-12-15 with the light; since 2026-12-18 the launcher and the
   world viewer plug it in.)
2. **The first traffic through the interface: the frame's light.** The feeder (a Controller crate)
   submits `FrameLight`, the light table and `ShadowSettings` through the interface; the adapter
   packs them for the GPU. The shared shortcut slot (`SceneLight`) is deleted. (Started
   2026-12-15: the frame's light goes through the interface; the slot moved into the adapter and
   the packing has not yet, ledger rows L1a and L1b.) Which body the
   shadow map holds and which lights get shadow slots become the adapter's own decisions, and
   `PointLight` loses its `shadow_slot`.
3. **The "calls add up" test, layer 2:** the adapter marks everything it creates in Bevy's world
   (meshes, materials, lights, cameras) with a private stamp only it can write. A check counts the
   drawable things in Bevy's world without the stamp: it must be zero. Anything game code creates
   directly shows up, by name.
4. **The "calls add up" test, layer 3 (after a feasibility test):** the third number. What
   actually happened in the engine is read from a trace of the engine's own calls (buffers,
   textures, pipelines, draws), never from the adapter's word. One call of ours can cause several
   engine calls, and Bevy makes resources of its own, so this step first designs, kind by kind,
   which engine calls count as one call of ours (the adapter names everything it makes, so the
   trace shows whose each call is). Then sent, received and done must be the same.
5. **Fix the dawn/dusk shadow** (review F4) inside the adapter as part of step 2: a body's shadow is
   as strong as its light; the old map is kept until the new one is drawn. **Visible change**,
   checked in game.

### Phase 3: the M-era pieces get their homes (3 to 4 steps, no visual change)

| Piece (built in) | Verdict | New home |
|---|---|---|
| Package folders, crate names (M0, rename) | **keep** | as they are |
| Light records (M1) | **rebuild** the engine-state fields (phase 1), keep the rest | `render-records` |
| `scene.wgsl`, `scene_layout.wgsl`, `model_regions.wgsl`, `light_shadow.wgsl`, `scene_inputs.rs` (M2) | **move** | `bevy-adapter` |
| Material records (M3) | **keep** | `render-records` |
| `surface_bits.rs`, the GPU bit table (M3) | **move** | `bevy-adapter` |
| `materials.rs`, the model path's translation (M3) | **move** | `bevy-adapter` |
| The other translation pieces: the static path's bits (`static_gx/bake.rs`), the material cache key and the choice of twins (`model_render.rs`), and `world_assets`' GPU materials (M3) | **move** | `bevy-adapter` |
| WoW describing outside `wow_material.rs`: in `world_assets`, `terrain_stream` and `model_render` (M3) | **move** | the content crate for WoW translations |
| `wow_material.rs`, WoW words into material terms (M3) | **move**, without its Bevy types | a content crate for WoW translations |
| `Sky`, one sun and moon (M4) | **move** | the first Model crate |
| The Model's rules in `build_light_data` (which lights shine, how strong, their flicker) (M1) | **move** | the first Model crate |
| `describe_sky` and the describe half of `build_light_data` (M1, M4) | **move** | the renderer feeder (Controller) |
| Light admission and packing in `build_light_data` (M1) | **move**; the 300-yard radius and 255 cap stay leftovers row 26 | `bevy-adapter` |
| The zone light's rendering-only fields (glow, sky warp, disc size) (inherited, review F6) | **move** | `bevy-adapter`, delivered as records or settings |
| The L3 visibility draft | **rebuild** in phase 5, inside the adapter | — |

### Phase 4: every subsystem through the rendering interface (one subsystem per step, about 12 steps)

Each step: design (diagrams) → move the subsystem's rendering into the Bevy adapter, and write its
part of the specification (calls, records, contract tests) → game code reaches it only through the interface → ledger rows closed → architecture test ratchet lowered → checks →
in-game check. Proposed order, each built on the one before:

| Step | Subsystem | What the game side does instead | Removes |
|---|---|---|---|
| 4a | Static scenery (`static_gx`) | The Model decides what is seen (rooms, portals, fades); the adapter only culls by view. The cull stops creating game objects (review F3) | F3, part of F8, its `MeshTag` uses |
| 4b | Models and units: meshes, materials, poses, **Appearance** (fade, tint, highlight) | Sets Appearance facts in the Model; the feeder sends instance changes. `MeshTag` and material swaps leave game code | its `MeshTag`, `RenderLayers` and material reach-ins, part of F8, the per-model GPU regions, the relief path trick (F10d), `MaterialData`'s fields and functions (M3d, F10a) |
| 4c | Terrain and distant terrain | The feeder registers terrain meshes and textures | terrain reach-ins, its `MeshTag` uses |
| 4d | Shadows: sun rig and torch cubes | Shadows become adapter internals; casters come from the adapter's own instances, not from picking meshes | F2's ranking by the player, PickMesh/ShadowOccluder use, its `RenderLayers` uses (see "For us to decide", 1) |
| 4e | Water (`benilla-water`) | Water state (heights, weather, indoors) arrives through the scene snapshot | water's reach-ins into the World, its `MeshTag` and `RenderLayers` uses, the rain shelter grid |
| 4f | Sky, clouds, sun and moon discs, stars | Drawn from `FrameLight`; nothing reads the zone light directly | F6 readers, its `RenderLayers` uses |
| 4g | Particles, ribbons, spell effects | Effects as instances with appearance | effect reach-ins, their `MeshTag` and `RenderLayers` uses |
| 4h | Post-processing (exposure, bloom, tone, grading, fog volumes) | Settings as records | post reach-ins, the frame settings block (`MonkeyFrame`) |
| 4i | Other views: portraits, character pane, login scene, UI models | Camera views with their own light, drawn to render targets | their `RenderLayers` and `MeshTag` uses, the off-world pictures' own light buffers |
| 4j | The UI overlay | The UI layout becomes the overlay draw list | the UI's direct drawing, its `MeshTag` and `RenderLayers` uses |
| 4k | Tools and debug views: the debug panel, captures, the pipeline warm-up, the minimap | They draw through the rendering interface like everything else | their reach-ins |
| 4l | Content loaders (`benilla-assets`) | Loaders fill records; GPU work moves to the adapter | `benilla-assets`' reach-ins |

At the end of phase 4 the ledger's rendering rows are all closed and the architecture test's
ratchet stands at zero: no game code uses a Bevy rendering type.

### Phase 5: lighting resumes

L3 (our own sun shadows), L4, L3b and the rest, each built inside the adapter and reached only
through the rendering interface. The L3 draft is redone for that.

When the whole client runs through the rendering interface, the specification is complete. Our own
C++ engine is then built toward it, as a second adapter, and passes the same contract tests. That
is its own plan, after this one.

## What stays outside this plan

Splitting the game side of the mixed crates (gameplay, network, sound, the UI's script engine)
into Model and Controller crates, and the Audio interface. This plan creates only the Model and
Controller crates that rendering needs (the first Model crate for `Sky`, the renderer feeder).
The rest follows as its own plan, with the same guardrail.

## How we keep it honest

**The rule: if it does not match the architecture, it is not done in any way.** Every step, each
time, passes all of these before it is shown for approval:

1. **The build check** (crates/tools/build-check): the dependency rules of renderer-interface.md
   section 1b, and the ratchet on the mixed crates.
2. **An independent review**: one agent builds, a fresh read-only agent checks. The checker sees
   only the approved diagrams, the architecture documents and the code, never the builder's
   summaries, and never edits. It checks each design before we approve it, each piece during a
   step, and the end of every step; large steps get two checkers (architecture, and behaviour).
   Its reports go to us unedited.
3. **The box-by-box report**: every box and arrow of the approved diagram, mapped to the crate, file
   or call that implements it.
4. **The calls add up** (from phases 1 and 2): three numbers per kind of call must be the same (the
   calls sent through the interface, the calls the adapter received, and, once phase 2's feasibility
   test has shown how, the calls that actually happened in the engine); nothing drawable in Bevy's
   world lacks the adapter's stamp.

Also:

- Nothing is marked done until it goes through the rendering interface into an adapter.
- When the rendering interface and the adapter are done, their files are shown to us, with a report
  proving no call goes around them.
- Lighting we do not need is not carried through: it is deleted, not routed through the interface.
- The architecture test fails the build on any new reach-in; the ratchet only goes down, and a
  separate check (`scripts/pins-only-go-down.py`) fails any change that raises a pinned number,
  except a recount recorded in the ledger.
- Every known break is a row of [the ledger](ledger.md), closed only by the commit that removes it.
- Every step's package diagram shows real crates, and is checked against the approved diagrams
  before it is shown.
- The running total of open ledger rows is reported at the end of every step.

## For us to decide

1. **Shadows in phase 4d: move the current code, or build L3/L4 there.** Moving today's shadow
   code into the adapter means moving code we plan to replace. Recommended: move only what keeps
   shadows working (with the reach-ins cut), and replace it in phase 5 as planned, so lighting
   stays paused until every subsystem goes through the rendering interface.
2. **The first Model crate's name**, following our naming rule (named after its UML element), for
   example `world` in `crates/model/`.

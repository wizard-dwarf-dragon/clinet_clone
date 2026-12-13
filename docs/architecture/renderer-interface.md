# Renderer interface and the Model–View rule (DESIGN, for approval)

Status: **draft for the user's review, 2026-12-13.** Nothing here is built yet. Step M is the first
code built against it. Every diagram is Mermaid (GitHub draws it). No Rust in this file on purpose.

## In one paragraph

Today the game and the renderer are tangled: game code (units, spells, equipment, UI models) picks
GPU materials, packs bits into a per-model GPU number (`MeshTag`), and chooses render layers.
That makes it hard to change the renderer, hard to test, and hard to mod. We split the client
into three roles. The **Model** is what the game *is*: units, positions, what a unit wears and how
it looks. The **Controller** changes the Model: input, server messages, UI scripts and physics. The
**View** (the renderer, and audio) *draws* the Model and never changes it. The renderer sits behind
one **interface**: a short list of things anyone can ask a renderer to do. Our current renderer
(Rust, wgpu) is the first implementation; a C++ renderer can be a second one later, because the
interface uses only plain numbers, handles and simple records (C-compatible).

## 1. The layers

```mermaid
flowchart TB
    subgraph Game["Game layer (benilla-app) — Controller + Model"]
        NET[Server messages]
        INPUT[Input / camera]
        UI[UI scripts: FrameXML today, others later]
        PHYS[Physics]
        STATE[(Game state in the ECS:<br/>units, objects, what they wear,<br/>how they look — the MODEL)]
        NET --> STATE
        INPUT --> STATE
        UI --> STATE
        PHYS --> STATE
    end
    subgraph Content["Content loaders (WoW-specific, replaceable)"]
        M2[M2 models]
        WMO[WMO buildings]
        ADT[ADT terrain]
        GLTF[glTF — later, for mods]
    end
    subgraph Adapter["Bevy adapter (the ONLY code that knows both sides)"]
        COLLECT[Collect the frame:<br/>read the Model, build a FrameDescription]
    end
    subgraph Renderer["Renderer (our crate: wgpu, NO Bevy) — the VIEW"]
        IFACE{{"Renderer interface"}}
        IMPL[Rust/wgpu implementation<br/>today's lighting law, shadows, GI later]
        CPP[C++ implementation — later]
        IFACE --- IMPL
        IFACE -.- CPP
    end
    STATE -- read only --> COLLECT
    Content -- generic meshes, textures, materials --> COLLECT
    COLLECT -- "upload / submit frame" --> IFACE
```

**Plain English.** Arrows only point one way into the renderer. The game never reaches into the
renderer; the renderer never writes game state. WoW file formats are *loaders* that turn files into
generic meshes, textures and materials. A mod's glTF model takes the same road.

## 2. The Model–View rule

> **The View reads the Model and never changes it. The Model never names a View detail.**

What that means in practice, with today's real examples:

| Today (game code does this) | Under the rule |
|---|---|
| Swaps a model's GPU material to fade it, highlight it, or make it a ghost | Sets a plain **Appearance** fact on the unit: `fade 0.4`, `highlighted`, `tint`; the adapter turns it into GPU data |
| Packs bits into `MeshTag` (highlight bit, fade alpha, rig slot, indoor weight) in ~18 app files | `MeshTag` packing lives in one place, the adapter; game code never sees it |
| Picks `RenderLayers` for portraits and UI models (17 app files) | Asks for a **View** ("a portrait of unit X", "a model preview in this UI box"); the renderer owns layers |
| Spawns Bevy meshes/materials directly (`Mesh3d`, `MeshMaterial3d` in ~25 app files) | Asks for "show model M at this place"; the adapter uploads once and reuses the handle |
| Each off-world picture registers its own GPU light buffer | A View carries its own light; the renderer fills the shared parts (already one registry, `5e60a39e`) |

What is **not** a violation: game code may read *results* the renderer publishes (e.g. "what is
under the mouse" picking), as long as it reads them as plain facts.

New code follows the rule from now on. Old code is moved over gradually (section 6), one area at
a time, each step tested in game. We do not stop the lighting plan for it.

## 3. The renderer interface

```mermaid
classDiagram
    direction TB
    class Renderer {
        <<interface>>
        create_mesh(MeshData) MeshHandle
        create_texture(TextureData) TextureHandle
        create_material(MaterialData) MaterialHandle
        update_material(MaterialHandle, MaterialData)
        release(handle)
        submit(FrameDescription)
        render(Surface)
        results() FrameResults
    }
    class FrameDescription {
        views : list of View
        light : FrameLight
        lights : list of PointLight
        instances : list of Instance
        settings : RenderSettings
        overlay : OverlayDrawList
    }
    class View {
        camera : position, direction, lens
        target : the screen or an image
        light : FrameLight of its own, or the world's
        takes : which shared data it uses
    }
    class FrameLight {
        sun, moon : direction, colour, strength
        sky : colours
        fog : colour, distances
        exposure
        emissive switch
    }
    class PointLight {
        position, colour, strength, reach
        casts shadows
    }
    class Instance {
        mesh : MeshHandle
        material : MaterialHandle
        transform
        pose : bone set, or none
        appearance : fade, tint, highlight
        flags : indoors, wind, etc.
    }
    class MaterialData {
        base colour texture
        normal map, depth map
        roughness, metal, emissive
        blend : opaque, cutout, blended, additive
        WoW extras : named fields, no coded numbers
    }
    class FrameResults {
        picking : what is under the mouse
        timings
    }
    Renderer ..> FrameDescription : submit
    FrameDescription *-- View
    FrameDescription *-- FrameLight
    FrameDescription *-- PointLight
    FrameDescription *-- Instance
    Instance --> MaterialData : by handle
    Renderer ..> FrameResults : publishes
```

**Plain English.**
- **Handles.** The game side never holds GPU objects. It asks the renderer to create a mesh, a
  texture or a material and gets back a number (a handle). It passes that number back to draw or
  release it. Numbers cross a C boundary cleanly, which is what lets a C++ renderer plug in.
- **One frame description per frame.** Everything the renderer needs to draw a frame, in one
  record: the views to draw, the light, the point lights, what to draw and where, and the settings.
  It is a *description*, not commands, so the renderer is free to sort, cull, batch and bin lights
  its own way (this is where leftovers row 26's light binning lives).
- **Views.** The world camera is one view. A portrait, the character pane, the login scene and a UI
  model preview are views too, each with its own light. The registry we just built is the first
  piece of this.
- **Materials are generic.** A WoW M2 material, a WMO material, terrain layers and a mod's glTF
  material all become the same kind of record with named fields. The old "value-coded float lanes"
  (a number meaning a mode when it is above 1.5) go: modes become named flags.
- **Overlay.** A 2D draw list for any UI (FrameXML today, a new UI later), so the UI is swappable
  without touching the renderer.

## 4. One frame, end to end

```mermaid
sequenceDiagram
    participant C as Controller (net, input, UI, physics)
    participant M as Model (game state)
    participant A as Bevy adapter
    participant R as Renderer (interface)
    participant G as GPU
    C->>M: change state (a unit moves, a spell tints it)
    A->>M: read state (read only)
    A->>A: new model? upload once and keep its handle
    A->>R: create_mesh / create_texture / create_material (only new things)
    A->>R: submit(FrameDescription)
    R->>R: cull, sort, bin lights, shadows
    R->>G: draw every view
    R-->>A: FrameResults (picking, timings)
    A-->>M: publish plain facts (e.g. what is under the mouse)
```

## 5. Modding check (asked of every design step)

- A mod adds a model: a loader turns its file (glTF) into mesh + texture + material data. The
  interface does not care where it came from. **Yes.**
- A mod restyles light or materials: material records have named fields, not hidden codes. **Yes.**
- A mod replaces the UI: the overlay draw list and a read-only view of game state. **Yes, later**
  (UI interface step).
- A mod adds gameplay content: needs a server we host. Out of the client's scope.

## 6. How we get there (no big rewrite)

```mermaid
flowchart LR
    D[THIS DESIGN<br/>approved] --> M[M: the renderer crate is born<br/>FrameLight + light table + shadow inputs<br/>one scene.wgsl, named material fields]
    M --> L3[L3 / L4: sun cascades and<br/>light cubes as renderer internals]
    L3 --> H[H: linear HDR frame,<br/>tone + exposure for every View]
    H --> B[Option B: terrain + models<br/>drawn by our renderer like static_gx]
    B --> OFF[Bevy rendering off:<br/>Bevy = app and ECS host only]
    M -.-> MV[Gradual Model–View cleanup:<br/>Appearance instead of material swaps,<br/>MeshTag packing into the adapter,<br/>Views instead of render layers]
    MV -.-> OFF
```

**What M builds, against this design:**
1. A new crate for the renderer core, with **no Bevy dependency** (checked by the build).
2. `FrameLight` and the point-light table in that crate, as plain records. This closes leftovers
   rows 13 and 15, and gives row 26's binning its home.
3. One `scene.wgsl` that every surface shader reaches only through named functions (sun
   visibility, point lights, later indirect light), never through binding numbers.
4. Material parameters as named fields and flags defined once for Rust and the shaders.
5. Today's Bevy materials keep drawing, but they *read* these records through the adapter. That is
   what makes Option B later a change of who draws, not of what is drawn.

**What M does not do:** move every game system onto the rule. That is the gradual cleanup, which
runs alongside the lighting plan, area by area (equipment, spells, portraits, UI models), each one
deleting its old reach-in code in the same step.

## 7. Open questions for the user

1. **Name of the renderer crate.** Proposal: `benilla-render`.
2. **First Model–View cleanup area.** Proposal: the **Appearance** fact (fade, tint, highlight)
   replacing material swaps and `MeshTag` writes in game code. It is the most widespread reach-in
   and a small, testable change. It would come right after M.
3. **Where the diagrams live.** This file sits in `docs/architecture/` because it covers the whole
   client. Each renderer subsystem gets its own diagram file next to its code (like
   `crates/benilla-world/src/lighting/off_world.md`).

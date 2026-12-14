# Renderer interface and the Model–View rule (DESIGN, for approval)

Status: **draft for the user's review.** First draft 2026-12-13; revised 2026-12-14 after the user's
review of the sequence diagram (see "What changed in this revision" at the end). Nothing here is built
yet. Step M is the first code built against it. Every diagram is Mermaid (GitHub draws it). No Rust in
this file on purpose.

## In one paragraph

Today the game and the renderer are tangled: game code (units, spells, equipment, UI models) picks
GPU materials, packs bits into a per-model GPU number (`MeshTag`), and chooses render layers.
That makes it hard to change the renderer, hard to test, and hard to mod. We split the client
into roles. The **Model** package is what the game *is*: units, positions, what a unit wears and how
it looks. The **Controller** package changes the Model: input, server messages, UI scripts, physics,
and a frame builder that describes each frame for drawing. Both are *packages* (groups of classes),
not single classes. Rendering sits behind one **Renderer interface**: the **only door** between the
rest of the system and any rendering engine. Behind that door, an **adapter** per engine translates
the interface into that engine's own calls: Bevy's renderer while we migrate, our Rust/wgpu engine,
a C++ engine later. The interface uses only plain numbers, handles and simple records
(C-compatible), which is what lets a C++ engine plug in. The rendering side **never changes the
Model**: it writes its results (what is under the mouse, timings) into a **FrameResults** record on
the interface, and the Controller reads that at the end of the frame and decides what to change.

## 1. The layers

```mermaid
flowchart TB
    subgraph Game["Game side (benilla-app; Bevy hosts it as app + ECS)"]
        subgraph Controller["«package» Controller"]
            NET[Server messages]
            INPUT[Input / camera]
            UI[UI scripts: FrameXML today, others later]
            PHYS[Physics]
            FB[Frame builder<br/>reads the Model, describes the frame]
        end
        subgraph Model["«package» Model"]
            STATE[(Game state in the ECS:<br/>units, objects, what they wear,<br/>how they look)]
        end
        NET -- changes --> STATE
        INPUT -- changes --> STATE
        UI -- changes --> STATE
        PHYS -- changes --> STATE
        STATE -- read only --> FB
    end
    subgraph Content["Content loaders (WoW-specific, replaceable)"]
        M2[M2 models]
        WMO[WMO buildings]
        ADT[ADT terrain]
        GLTF[glTF — later, for mods]
    end
    IFACE{{"«interface» Renderer<br/>THE ONLY DOOR<br/>holds FrameResults"}}
    subgraph Rendering["Rendering side (swappable)"]
        AB[Bevy adapter<br/>temporary, during migration]
        AW[wgpu engine adapter]
        AC[C++ engine adapter — later]
        EB[Bevy's renderer]
        EW[Our Rust/wgpu engine<br/>lighting law, shadows, GI later]
        EC[C++ engine — later]
        AB --> EB
        AW --> EW
        AC -.-> EC
    end
    Content -- generic meshes, textures, materials --> FB
    FB -- "create / update / submit" --> IFACE
    IFACE -- implemented by --> AB
    IFACE -- implemented by --> AW
    IFACE -. implemented by .-> AC
    IFACE -- "FrameResults, read at end of frame" --> NET
```

**Plain English.**
- Everything that wants something drawn goes through the Renderer interface. Nothing on the game
  side knows which engine is plugged in, and the build checks it: game code cannot see engine code.
- Each engine gets one **adapter** that implements the interface and translates it into that
  engine's own calls (the Adapter pattern). Adding an engine means writing one adapter; the game side
  does not change.
- The Bevy adapter is temporary. Bevy's renderer expects to read Bevy's own entities, so this adapter
  turns our calls back into Bevy objects. It is the messiest piece, and it shrinks as Option B moves
  drawing to our own engine. When nothing draws through Bevy any more, it is deleted.
- WoW file formats are *loaders* that turn files into generic meshes, textures and materials. A mod's
  glTF model takes the same road.
- The only thing that comes back from rendering is **FrameResults**, held by the interface. The
  Controller reads it; the rendering side never writes to the Model or the Controller.

## 2. The Model–View rule

> **Only the Controller changes the Model. Rendering is reached only through the Renderer
> interface, and it never changes the Model. The Model never names a rendering detail.**

What that means in practice, with today's real examples:

| Today (game code does this) | Under the rule |
|---|---|
| Swaps a model's GPU material to fade it, highlight it, or make it a ghost | Sets a plain **Appearance** fact on the unit: `fade 0.4`, `highlighted`, `tint`; the frame builder passes it on as an instance change; the adapter turns it into engine data |
| Packs bits into `MeshTag` (highlight bit, fade alpha, rig slot, indoor weight) in ~18 app files | `MeshTag` packing lives in one place, inside the Bevy adapter; game code never sees it, and it disappears with that adapter |
| Picks `RenderLayers` for portraits and UI models (17 app files) | Asks for a **View** ("a portrait of unit X", "a model preview in this UI box"); the engine owns layers |
| Spawns Bevy meshes/materials directly (`Mesh3d`, `MeshMaterial3d` in ~25 app files) | Asks the interface to create an instance of model M at this place, once; later sends only changes |
| Each off-world picture registers its own GPU light buffer | A View carries its own light; the engine fills the shared parts (already one registry, `5e60a39e`) |
| Game code reads Bevy picking / render state directly | Reads **FrameResults** from the interface at the end of the frame, then changes the Model itself |

**The frame builder only reads.** It lives in the Controller package because it talks to the
interface, but its one job is reading the Model and describing the frame. It never changes the Model
and holds no game logic. If a decision needs making, another Controller class makes it.

New code follows the rule from now on. Old code is moved over gradually (section 6), one area at
a time, each step tested in game. We do not stop the lighting plan for it.

## 3. The renderer interface

### 3a. Who talks to whom

```mermaid
classDiagram
    direction LR
    namespace Controller {
        class FrameBuilder {
            reads the Model only
            creates and updates through the interface
            submits one FrameDescription per frame
        }
        class InputAndNetwork {
            reads FrameResults at end of frame
            changes the Model
        }
    }
    namespace Model {
        class GameState {
            units, objects, appearance
        }
    }
    class Renderer {
        <<interface>>
    }
    class BevyAdapter {
        temporary
    }
    class WgpuEngineAdapter
    class CppEngineAdapter {
        later
    }
    FrameBuilder ..> GameState : reads
    InputAndNetwork --> GameState : changes
    FrameBuilder --> Renderer : calls
    InputAndNetwork ..> Renderer : reads FrameResults
    Renderer <|.. BevyAdapter : implements
    Renderer <|.. WgpuEngineAdapter : implements
    Renderer <|.. CppEngineAdapter : implements
```

**Plain English.** The game side holds a Renderer and nothing else. Which adapter is behind it is
chosen once, at start-up. No arrow goes from an adapter to the Controller or the Model.

### 3b. What the interface offers

```mermaid
classDiagram
    direction TB
    class Renderer {
        <<interface>>
        create_mesh(MeshData) MeshHandle
        create_texture(TextureData) TextureHandle
        create_material(MaterialData) MaterialHandle
        update_material(MaterialHandle, MaterialData)
        create_instance(InstanceData) InstanceHandle
        update_instance(InstanceHandle, InstanceChange)
        release(handle)
        submit(FrameDescription)
        render(Surface)
        results() FrameResults
    }
    class FrameDescription {
        views : list of View
        light : FrameLight
        lights : list of PointLight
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
    class InstanceData {
        mesh : MeshHandle
        material : MaterialHandle
        transform
        pose : bone set, or none
        appearance : fade, tint, highlight
        flags : indoors, wind, etc.
    }
    class InstanceChange {
        only what changed:
        transform, pose, appearance, visible
    }
    class MaterialData {
        base colour texture
        normal map, depth map
        roughness, metal, emissive
        blend : opaque, cutout, blended, additive
        WoW extras : named fields, no coded numbers
    }
    class FrameResults {
        frame : which frame these came from
        picking : what is under the mouse
        timings
    }
    Renderer ..> FrameDescription : submit
    Renderer ..> InstanceData : create_instance
    Renderer ..> InstanceChange : update_instance
    Renderer *-- FrameResults : holds
    FrameDescription *-- View
    FrameDescription *-- FrameLight
    FrameDescription *-- PointLight
    InstanceData --> MaterialData : by handle
```

**Plain English.**
- **Handles.** The game side never holds GPU objects. It asks the interface to create a mesh, a
  texture, a material or an instance and gets back a number (a handle). It passes that number back
  to change or release it. Numbers cross a C boundary cleanly, which is what lets a C++ engine plug in.
- **Instances are created once, then only changes are sent.** A scene has thousands of objects; most
  do not change in a given frame. The frame builder creates each instance once, sends a small change
  when it moves, animates, fades or hides, and releases it when it goes. Nothing is resent every frame.
- **One frame description per frame,** for what is cheap and changes every frame: the views, the
  light, the point lights, the settings and the UI overlay. It is a *description*, not commands, so
  the engine is free to sort, cull, batch and bin lights its own way (this is where leftovers row 26's
  light binning lives).
- **Views.** The world camera is one view. A portrait, the character pane, the login scene and a UI
  model preview are views too, each with its own light. The registry we built (`5e60a39e`) is the
  first piece of this.
- **Materials are generic.** A WoW M2 material, a WMO material, terrain layers and a mod's glTF
  material all become the same kind of record with named fields. The old "value-coded float lanes"
  (a number meaning a mode when it is above 1.5) go: modes become named flags.
- **Overlay.** A 2D draw list for any UI (FrameXML today, a new UI later), so the UI is swappable
  without touching the engine.
- **FrameResults is held by the interface.** The adapter fills it; the Controller reads it. It is
  labelled with the frame it came from, because GPU results normally arrive one or two frames after
  that frame was submitted (every modern engine works this way). It always holds the latest results
  available.

## 4. One frame, end to end

```mermaid
sequenceDiagram
    box Game side
        participant C as «package» Controller
        participant M as «package» Model
    end
    participant R as «interface» Renderer (the only door)
    box Rendering side (swappable)
        participant A as Engine adapter (one per engine)
        participant E as Rendering engine (wgpu today, C++ later)
    end
    C->>M: 1. change state (a unit moves, a spell tints it)
    C->>M: 2. read state (frame builder, read only)
    M-->>C: state
    C->>R: 3. create_* for new things, update_instance for changes
    C->>R: 4. submit(FrameDescription)
    R->>A: 5. the same calls, implemented by the chosen adapter
    A->>E: 6. translated into the engine's own calls
    E->>E: 7. cull, sort, bin lights, shadows, draw every view on the GPU
    E-->>A: 8. results (picking, timings)
    A->>R: 9. fill FrameResults (held by the interface)
    Note over C,E: end of frame
    C->>R: 10. read FrameResults
    R-->>C: picking, timings (labelled with their frame)
    C->>M: 11. update state (e.g. the hovered unit)
```

**Plain English.**
1. A class in the Controller package (network, input, UI scripts, physics) changes the Model.
2. The Controller's frame builder reads the Model. It reads only and changes nothing.
3. It asks the interface to create anything new and sends changes for instances that changed.
4. It submits one FrameDescription for the frame.
5. The interface's calls are carried out by whichever adapter is plugged in.
6. The adapter translates them into its engine's own calls.
7. The engine does its own work: culling, sorting, lights, shadows, drawing every view on the GPU.
8. The engine hands its results back to the adapter.
9. The adapter writes them into the FrameResults record on the interface.
10. At the end of the frame, the Controller reads FrameResults.
11. The Controller decides what to change in the Model, for example which unit the mouse is over.

No arrow from the rendering side reaches the Model or the Controller.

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
    D[THIS DESIGN<br/>approved] --> M[M: the interface crate is born<br/>FrameLight + light table + shadow inputs<br/>one scene.wgsl, named material fields]
    M --> L3[L3 / L4: sun cascades and<br/>light cubes as engine internals]
    L3 --> H[H: linear HDR frame,<br/>tone + exposure for every View]
    H --> B[Option B: terrain + models<br/>drawn by our engine like static_gx]
    B --> OFF[Bevy adapter deleted:<br/>Bevy = app and ECS host only]
    M -.-> MV[Gradual Model–View cleanup:<br/>Appearance instead of material swaps,<br/>MeshTag packing into the Bevy adapter,<br/>Views instead of render layers,<br/>FrameResults instead of direct reads]
    MV -.-> OFF
```

**What M builds, against this design:**
1. A new crate for the Renderer interface and its records, with **no Bevy dependency** (checked by
   the build).
2. `FrameLight` and the point-light table in that crate, as plain records. This closes leftovers
   rows 13 and 15, and gives row 26's binning its home.
3. One `scene.wgsl` that every surface shader reaches only through named functions (sun
   visibility, point lights, later indirect light), never through binding numbers.
4. Material parameters as named fields and flags defined once for Rust and the shaders.
5. Today's Bevy materials keep drawing, but they *read* these records through the Bevy adapter. That
   is what makes Option B later a change of which adapter draws, not of what is drawn.

**What M does not do:** move every game system onto the rule. That is the gradual cleanup, which
runs alongside the lighting plan, area by area (equipment, spells, portraits, UI models), each one
deleting its old reach-in code in the same step. As each area moves, the Bevy adapter gets simpler.

## 7. Open questions for the user

1. **Name of the interface crate.** Proposal: `benilla-render`.
2. **First Model–View cleanup area.** Proposal: the **Appearance** fact (fade, tint, highlight)
   replacing material swaps and `MeshTag` writes in game code. It is the most widespread reach-in
   and a small, testable change. It would come right after M.
3. **Where the diagrams live.** This file sits in `docs/architecture/` because it covers the whole
   client. Each engine subsystem gets its own diagram file next to its code (like
   `crates/benilla-world/src/lighting/off_world.md`).

## What changed in this revision (2026-12-14, from the user's review)

- **Controller and Model are packages** of classes, not single classes, in every diagram.
- **The Renderer interface is the only door** between the system and rendering. Adapters moved
  *behind* it: one per engine (the Adapter pattern). The first draft had one "Bevy adapter" between
  the game and the interface; that is gone.
- **The rendering side never changes the Model.** The interface holds **FrameResults**; the
  Controller reads it at the end of the frame and updates the Model. The first draft's arrow
  "adapter publishes facts into the Model" is deleted.
- **The frame builder** is a read-only class in the Controller package.
- Added by Claude, for the user to confirm: **instances are handles** (created once, then only
  changes sent) instead of resending every instance each frame; FrameResults **labelled with their
  frame**, since GPU results arrive one or two frames late.

# Renderer interface and the Model–View rule (DESIGN, for approval)

Status: **draft, decisions taken; under a fresh independent review before merging.** First draft 2026-12-13; revised twice on 2026-12-14 after
the user's review (see "What changed" at the end). Nothing here is built yet. Step M is the first
code built against it. Every diagram is Mermaid (GitHub draws it). No Rust in this file on purpose.

## In one paragraph

Today the game and the renderer are tangled: game code (units, spells, equipment, UI models) picks
GPU materials, packs bits into a per-model GPU number (`MeshTag`), and chooses render layers.
That makes it hard to change the renderer, hard to test, and hard to mod. We split the client
into packages (groups of classes, not single classes). The **Model** package holds every **ground
truth** and the **rules** that change it: the world and its physics, the camera, and the UI's state.
The **Controller** package holds the classes that *do* the work: input, server messages, camera
control, running the UI scripts, and a frame builder that describes each frame for drawing. They
read and change the Model but keep no truth of their own. Rendering sits behind one **Renderer
interface**: the **only door** between the rest of the system and any rendering engine. Behind that
door, an **adapter** per engine translates the interface into that engine's own calls: Bevy's
renderer while we migrate, our Rust/wgpu engine, a C++ engine later. The interface uses only plain
numbers, handles and simple records (C-compatible), which is what lets a C++ engine plug in. The
rendering side **never changes the Model**: it writes its results (what is under the mouse,
timings) into a **FrameResults** record on the interface, and the Controller reads that at the end
of the frame and decides what to change.

## 1. The packages

```mermaid
flowchart TB
    SERVER[(OctoWoW server)]
    KEYS[(Keyboard, mouse)]
    subgraph Controller["«package» Controller — classes that do the work, no ground truth"]
        INPUT[Input<br/>keys held this instant]
        NET[Network<br/>packets in flight,<br/>session key and password:<br/>SEALED, never in the Model]
        CAM[Camera control<br/>mouse drag to angle and zoom]
        UIRUN[UI script runner<br/>FrameXML/Lua today]
        FB[Frame builder<br/>reads only; builds the frame<br/>and the UI overlay]
    end
    subgraph Model["«package» Model — every ground truth and its rules"]
        subgraph World["World"]
            WSTATE[(Units, objects, auras, chat,<br/>what the player is doing,<br/>connection status, server time)]
            PHYS[Rules incl. physics]
        end
        subgraph CameraState["Camera"]
            CSTATE[(Position, angles,<br/>zoom, mode)]
        end
        subgraph UiState["UI state"]
            USTATE[(Open windows, layout, text,<br/>key bindings, input mode,<br/>cursor position, addon settings)]
        end
        UiState -- reads, never the other way --> World
        PHYS -- keeps the camera out of walls --> CameraState
    end
    subgraph Content["Content loaders (WoW-specific, replaceable)"]
        M2[M2 / WMO / ADT]
        GLTF[glTF — later, for mods]
    end
    IFACE{{"«interface» Renderer<br/>THE ONLY DOOR<br/>holds FrameResults"}}
    subgraph Rendering["Rendering side (swappable)"]
        AB[Bevy adapter<br/>temporary, during migration] --> EB[Bevy's renderer]
        AW[wgpu engine adapter] --> EW[Our Rust/wgpu engine]
        AC[C++ engine adapter — later] -.-> EC[C++ engine — later]
    end
    KEYS --> INPUT
    SERVER <--> NET
    INPUT -- changes --> Model
    NET -- changes --> World
    CAM -- changes --> CameraState
    UIRUN -- changes --> UiState
    UIRUN -- game commands --> NET
    Model -- read only --> FB
    Content -- generic meshes, textures, materials --> FB
    FB -- "create / update / submit" --> IFACE
    IFACE -- implemented by --> AB
    IFACE -- implemented by --> AW
    IFACE -. implemented by .-> AC
    IFACE -- "FrameResults, read at end of frame" --> Controller
```

**Plain English.**
- **The Model holds the truth; the Controller does the work.** Every Controller class can be
  replaced without losing anything, because nothing it alone knows is part of the game.
- **The Model has three parts with one-way dependencies.** *World* is the game itself and its
  rules, physics included. *Camera* is where the eye is. *UI state* is what the interface shows and
  how it is set up. UI state may read World ("show the target's health"); World never refers to UI.
  That keeps the UI swappable and moddable: replacing FrameXML with a modern UI swaps the UI state
  part and its Controller class, and World stays untouched.
- **The UI is owned by the Model.** The UI script runner (a Controller class) runs the scripts;
  their effects land in UI state, and game commands (cast a spell, open a bag) go to the server
  through the Network class. A script never draws. The frame builder turns UI state into the
  overlay draw list and forwards it through the Renderer interface, like everything else.
- **Everything that wants something drawn goes through the Renderer interface.** Nothing on the game
  side knows which engine is plugged in, and the build checks it: game code cannot see engine code.
- **Each engine gets one adapter** that implements the interface and translates it into that
  engine's own calls (the Adapter pattern). Adding an engine means writing one adapter.
- **The Bevy adapter is temporary.** Bevy's renderer expects to read Bevy's own entities, so this
  adapter turns our calls back into Bevy objects. It is the messiest piece, and it shrinks as
  Option B moves drawing to our own engine. When nothing draws through Bevy any more, it is deleted.
- WoW file formats are *loaders* that turn files into generic meshes, textures and materials. A
  mod's glTF model takes the same road.

## 2. The rules

> **The Model holds every ground truth and the rules that change it. Only Controller classes and
> the Model's own rules change the Model. Rendering is reached only through the Renderer
> interface, and it never changes the Model. The Model never names a rendering detail.**

### Where state lives: the test

Something belongs in the **Model** if **both** are true:
1. the game, the UI, saving, or another class needs it, **and**
2. it is safe for any UI script or mod to read.

Otherwise it stays **inside its Controller class**, as short-lived scratch work or as a secret.

| Area | In the Model | Inside the Controller class |
|---|---|---|
| **Input** | Key bindings (saved, the UI edits them); cursor position (UI hover and picking need it); input mode, typing in chat or moving; what the player is doing (moving forward, turning, jumping: physics uses it, the server is told, animation shows it) | Which keys are physically down this instant (raw scratch; it becomes "moving forward" in the Model) |
| **Camera** | Position, angles, zoom, mode (follow, first person); staying out of walls is a physics rule in the Model | Turning a mouse drag into an angle change (no state of its own) |
| **Server messages** | Connection status, realm, character list, logged in or not (the login screens show them); server time (day and night lighting); everything the server tells us (units, positions, auras, chat) | Half-received packets, the outgoing queue; **the session key, password and encryption state: sealed, never in the Model**, because any addon could read them there |
| **UI** | Open windows, layout, text, addon settings | The script runner's own interpreter state while a script runs |

### Rendering reach-ins today, and under the rules

| Today (game code does this) | Under the rules |
|---|---|
| Swaps a model's GPU material to fade it, highlight it, or make it a ghost | Sets a plain **Appearance** fact on the unit in the Model: `fade 0.4`, `highlighted`, `tint`; the frame builder passes it on as an instance change; the adapter turns it into engine data |
| Packs bits into `MeshTag` (highlight bit, fade alpha, rig slot, indoor weight) in ~18 app files | `MeshTag` packing lives in one place, inside the Bevy adapter; game code never sees it, and it disappears with that adapter |
| Picks `RenderLayers` for portraits and UI models (17 app files) | Asks for a **View** ("a portrait of unit X", "a model preview in this UI box"); the engine owns layers |
| Spawns Bevy meshes/materials directly (`Mesh3d`, `MeshMaterial3d` in ~25 app files) | Asks the interface to create an instance of model M at this place, once; later sends only changes |
| Each off-world picture registers its own GPU light buffer | A View carries its own light; the engine fills the shared parts (already one registry, `5e60a39e`) |
| Game code reads Bevy picking / render state directly | Reads **FrameResults** from the interface at the end of the frame, then changes the Model itself |

**The frame builder only reads.** It lives in the Controller package because it talks to the
interface, but its one job is reading the Model and describing the frame (the world, the camera
and the UI overlay). It never changes the Model and holds no game logic.

**The server has the final say.** Our physics is the client's local version: it predicts the
player's own movement and settles creatures on the ground. Server messages correct it; the Network
class hands the correction to the Model, and the Model applies it.

**Testing gets easier.** Game rules can be tested with no renderer and no input: step the Model and
check where things end up.

New code follows the rules from now on. Old code is moved over gradually (section 6), one area at
a time, each step tested in game. We do not stop the lighting plan for it. Today's FrameXML keeps
its UI state inside its own scripting engine; moving that state into the Model is part of the later
UI step, not of M.

## 3. The renderer interface

### 3a. Who talks to whom

```mermaid
classDiagram
    direction LR
    namespace Controller {
        class InputHandler {
            keys held this instant
        }
        class NetworkClient {
            packets in flight
            session key: sealed
        }
        class CameraControl
        class UiScriptRunner
        class FrameBuilder {
            reads the Model only
            submits one frame
        }
    }
    namespace Model {
        class World {
            game state and rules
            physics
        }
        class CameraState
        class UiState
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
    InputHandler --> World : changes
    InputHandler --> UiState : cursor, input mode
    NetworkClient --> World : changes
    CameraControl --> CameraState : changes
    UiScriptRunner --> UiState : changes
    UiScriptRunner --> NetworkClient : game commands
    UiState ..> World : reads
    World --> CameraState : physics keeps it out of walls
    FrameBuilder ..> World : reads
    FrameBuilder ..> CameraState : reads
    FrameBuilder ..> UiState : reads
    FrameBuilder --> Renderer : calls
    InputHandler ..> Renderer : reads FrameResults
    Renderer <|.. BevyAdapter : implements
    Renderer <|.. WgpuEngineAdapter : implements
    Renderer <|.. CppEngineAdapter : implements
```

**Plain English.** The game side holds a Renderer and nothing else. Which adapter is behind it is
chosen once, at start-up. No arrow goes from an adapter to the Controller or the Model. (Picking
results are shown here read by the input handler, since "what is under the mouse" is input; any
Controller class may read FrameResults.)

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
- **Views.** The world camera is one view, built from the Model's camera state. A portrait, the
  character pane, the login scene and a UI model preview are views too, each with its own light. The
  registry we built (`5e60a39e`) is the first piece of this.
- **Materials are generic.** A WoW M2 material, a WMO material, terrain layers and a mod's glTF
  material all become the same kind of record with named fields. The old "value-coded float lanes"
  (a number meaning a mode when it is above 1.5) go: modes become named flags.
- **Overlay.** The 2D draw list the frame builder makes from the Model's UI state, so the UI is
  swappable without touching the engine.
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
    C->>M: 1. hand over inputs and server updates (moving forward, unit X is here)
    M->>M: 2. step the rules: physics, camera out of walls
    C->>M: 3. read world, camera and UI state (frame builder, read only)
    M-->>C: state
    C->>R: 4. create_* for new things, update_instance for changes
    C->>R: 5. submit(FrameDescription incl. the UI overlay)
    R->>A: 6. the same calls, implemented by the chosen adapter
    A->>E: 7. translated into the engine's own calls
    E->>E: 8. cull, sort, bin lights, shadows, draw every view on the GPU
    E-->>A: 9. results (picking, timings)
    A->>R: 10. fill FrameResults (held by the interface)
    Note over C,E: end of frame
    C->>R: 11. read FrameResults
    R-->>C: picking, timings (labelled with their frame)
    C->>M: 12. update state (e.g. the hovered unit)
```

**Plain English.**
1. Controller classes (input, network, camera control, UI scripts) hand what happened to the Model:
   "the player is moving forward", "unit X is now here", "the camera was dragged".
2. The Model steps its own rules: physics moves things and keeps the camera out of walls.
3. The Controller's frame builder reads the world, the camera and the UI state. It changes nothing.
4. It asks the interface to create anything new and sends changes for instances that changed.
5. It submits one FrameDescription for the frame, including the UI overlay.
6. The interface's calls are carried out by whichever adapter is plugged in.
7. The adapter translates them into its engine's own calls.
8. The engine does its own work: culling, sorting, lights, shadows, drawing every view on the GPU.
9. The engine hands its results back to the adapter.
10. The adapter writes them into the FrameResults record on the interface.
11. At the end of the frame, the Controller reads FrameResults.
12. The Controller hands the result to the Model, for example which unit the mouse is over.

No arrow from the rendering side reaches the Model or the Controller.

## 5. Modding check (asked of every design step)

- A mod adds a model: a loader turns its file (glTF) into mesh + texture + material data. The
  interface does not care where it came from. **Yes.**
- A mod restyles light or materials: material records have named fields, not hidden codes. **Yes.**
- A mod replaces the UI: it swaps the Model's UI state part and its script runner; the World is
  untouched, and drawing still goes through the overlay. **Yes, later** (UI step).
- A mod reads game state: it reads the Model, which by the test in section 2 holds nothing secret.
  **Yes, safely.**
- A mod adds gameplay content: needs a server we host. Out of the client's scope.

## 6. How we get there (no big rewrite)

```mermaid
flowchart LR
    D[THIS DESIGN<br/>approved] --> M[M: the interface crate is born<br/>FrameLight + light table + shadow inputs<br/>one scene.wgsl, named material fields]
    M --> L3[L3 / L4: sun cascades and<br/>light cubes as engine internals]
    L3 --> H[H: linear HDR frame,<br/>tone + exposure for every View]
    H --> B[Option B: terrain + models<br/>drawn by our engine like static_gx]
    B --> OFF[Bevy adapter deleted:<br/>Bevy = app and ECS host only]
    M -.-> MV[Gradual Model–View cleanup:<br/>Appearance instead of material swaps,<br/>MeshTag packing into the Bevy adapter,<br/>Views instead of render layers,<br/>FrameResults instead of direct reads,<br/>ground truths moved into the Model]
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

**What M does not do:** move every game system onto the rules. That is the gradual cleanup, which
runs alongside the lighting plan, area by area (equipment, spells, portraits, UI models, then the
camera, input and UI state moving into the Model), each one deleting its old reach-in code in the
same step. As each area moves, the Bevy adapter gets simpler.

## 7. Decisions (the user, 2026-12-14)

1. **Name of the interface crate:** `benilla-render`.
2. **First Model–View cleanup area:** the **Appearance** fact (fade, tint, highlight) replacing
   material swaps and `MeshTag` writes in game code, right after M.
3. **Where the diagrams live:** whole-client designs in `docs/architecture/`; each engine subsystem
   gets its own diagram file next to its code (like `crates/benilla-world/src/lighting/off_world.md`).
4. **Instances are handles** (registered once, then only changes sent) and **FrameResults are
   labelled with their frame**: approved.

## What changed

### Second revision (2026-12-14, the user's decisions on the packages)
- **Physics is in the Model.** Rules live with the state they change.
- **Every ground truth is in the Model; Controller classes do the work.** Input, camera control,
  server messages and UI scripts are Controller classes; their state (key bindings, cursor, what
  the player is doing, camera position, connection status, server time, UI layout) is in the Model.
- **The UI is owned by the Model.** The Controller runs the scripts and forwards UI state to the
  renderer as the overlay.
- **The Model has three parts:** World, Camera, UI state; UI state reads World, never the reverse.
- **The test for where state lives** (section 2), with its exception: **secrets** (session key,
  password, encryption state) stay sealed in the Network class, because the Model is readable by
  UI scripts and mods.
- The sequence diagram gained step 2 (the Model steps its own rules).

### First revision (2026-12-14, from the user's review of the sequence diagram)
- **Controller and Model are packages** of classes, not single classes, in every diagram.
- **The Renderer interface is the only door** between the system and rendering. Adapters moved
  *behind* it: one per engine (the Adapter pattern). The first draft had one "Bevy adapter" between
  the game and the interface; that is gone.
- **The rendering side never changes the Model.** The interface holds **FrameResults**; the
  Controller reads it at the end of the frame and updates the Model. The first draft's arrow
  "adapter publishes facts into the Model" is deleted.
- **The frame builder** is a read-only class in the Controller package.
- Added by Claude, approved by the user 2026-12-14: **instances are handles** (created once, then only
  changes sent) instead of resending every instance each frame; FrameResults **labelled with their
  frame**, since GPU results arrive one or two frames late.

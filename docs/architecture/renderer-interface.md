# Renderer interface and the Model–View rules (design)

Status: **Accepted, 2026-12-14.** First draft 2026-12-13; revised on 2026-12-14; sixth revision (names) accepted;
seventh and eighth revisions (2026-12-15) waiting for review (see "Revision history" at the end). Our goals, which
come before this design, are in [goals.md](goals.md). Ninth revision (2026-12-18) accepted. Built so far: the records (`render-records`), the build check (`crates/tools/build-check`), the rendering interface (`renderer`) with its first calls, `submit_sky` and `submit_light`, then the world's objects and the camera (`create_mesh`, `create_material`, `create_instance`, `update_instance`, their releases and `submit_view`; [l3-sun-shadows.md](l3-sun-shadows.md), section 7), the weather and the cutouts' textures (`submit_weather`, `create_texture`, `release_texture`; the same document, section 10), and the Bevy adapter (`bevy-adapter`) that implements them (sections 3b and 3d). The rest of the interface is built call by call ([restructure-plan.md](restructure-plan.md)). Step M went around the interface and is not done. Every
diagram is Mermaid (GitHub draws it). No Rust in this file on purpose.
The packages as a whole, the View's Audio half and the folder layout are in
[client-packages.md](client-packages.md).

## In one paragraph

Today the game and the renderer are tangled: game code (units, spells, equipment, UI models) picks
GPU materials, packs bits into a per-model GPU number (`MeshTag`), and chooses render layers.
That makes it hard to change the renderer, hard to test, and hard to mod. We split the client
into packages (groups of classes, not single classes). The **Model** package holds every **ground
truth** and the **rules** that change it: the world and its physics, the camera, the UI's state,
and the rule that decides **what is seen**: each frame the Model builds a **scene snapshot** in its
own terms (game ids, asset names, positions, appearance, what changed; no rendering details).
The **Controller** package holds the classes that *do* the work: input, server messages, camera
control, world streaming, running the UI scripts, and a thin **renderer feeder** that triggers the
snapshot and delivers it. They read and change the Model but keep no truth of their own.
**The Model decides what is seen; the Controller only delivers it.** Rendering sits behind one
**rendering interface**: the **only way** between the rest of the system and any rendering engine.
Behind it sits one **adapter** per engine: Bevy's renderer today, our own C++ engine later. The
interface is also the **specification** our own engine is built toward ([goals.md](goals.md)). This is the classic **Adapter pattern**: each
adapter **implements** the interface, so a call on the interface *is* a call on the plugged-in
adapter, and the adapter **translates** the records it is handed into its own engine's calls. The
adapter never calls the game; it only knows the interface it implements and the shape of the records. The interface uses only
plain numbers, handles and simple records (C-compatible), which is what lets a C++ engine plug in.
The rendering side **never changes the Model**: the adapter keeps its latest results (what is under
the mouse, timings) in a **FrameResults** record, and the Controller asks for a copy at the end of
the frame and decides what to change.

## 1. The packages

```mermaid
flowchart TB
    SERVER[(OctoWoW server)]
    KEYS[(Keyboard, mouse)]
    subgraph Controller["«package» Controller — classes that do the work, no ground truth"]
        INPUT[Input<br/>keys held this instant]
        NET[Network<br/>packets in flight,<br/>session key and password:<br/>SEALED, never in the Model]
        CAM[Camera control<br/>mouse drag to angle and zoom]
        STREAM[World streaming<br/>decides what loads and unloads<br/>around the player]
        UIRUN[UI script runner<br/>FrameXML/Lua today]
        FEED[Renderer feeder<br/>triggers the snapshot; handle cache;<br/>translates, no game decisions]
    end
    subgraph Model["«package» Model — every ground truth and its rules"]
        subgraph World["World"]
            WSTATE[(Units, objects, auras, chat,<br/>what the player is doing,<br/>connection status, server time,<br/>collision shapes)]
            PHYS[Rules incl. physics]
        end
        subgraph CameraState["Camera"]
            CSTATE[(Position, angles,<br/>zoom, mode)]
        end
        subgraph UiState["UI state"]
            USTATE[(Open windows, layout, text,<br/>key bindings, input mode,<br/>cursor position, addon settings)]
        end
        UiState -- reads --> World
        PHYS -- keeps the camera out of walls --> CameraState
        SCENE[Scene snapshot<br/>decides what is seen this frame,<br/>in game terms: no handles]
        World -- read --> SCENE
        CameraState -- read --> SCENE
        UiState -- read --> SCENE
    end
    subgraph Content["Content loaders (WoW-specific, replaceable)"]
        M2[M2 / WMO / ADT]
        GLTF[glTF — later, for mods]
    end
    IFACE{{"«interface» Renderer<br/>the rendering interface:<br/>the only way to rendering"}}
    subgraph Rendering["Rendering side (swappable)"]
        AB[Bevy adapter<br/>today] --> EB[Bevy's renderer]
        AC[C++ engine adapter — later] -.-> EC[Our own C++ engine — later]
    end
    KEYS --> INPUT
    SERVER <--> NET
    INPUT -- changes --> Model
    NET -- changes --> World
    CAM -- changes --> CameraState
    UIRUN -- changes --> UiState
    UIRUN -- game commands --> NET
    STREAM -- "load / unload, by the player's position" --> Content
    Content -- collision shapes --> World
    Content -- generic meshes, textures, materials --> FEED
    FEED -- "1. build this frame's snapshot" --> SCENE
    SCENE -- "2. snapshot (read only)" --> FEED
    FEED -- "3. create / update / submit / render" --> IFACE
    AB -- implements --> IFACE
    AC -. "implements, later" .-> IFACE
    Controller -- "reads FrameResults (a copy), end of frame" --> IFACE
```

**Plain English.**
- **The Model holds the truth; the Controller does the work.** Every Controller class can be
  replaced without losing anything, because nothing it alone knows is part of the game.
- **The Model has three parts with one-way dependencies.** *World* is the game itself and its
  rules, physics included. *Camera* is where the eye is. *UI state* is what the interface shows and
  how it is set up. UI state may read World ("show the target's health"); Camera depends on World
  (physics keeps it out of walls); World refers to neither. That keeps the UI swappable and
  moddable: replacing FrameXML with a modern UI swaps the UI state part and its Controller class,
  and World stays untouched.
- **The UI is owned by the Model.** The UI script runner (a Controller class) runs the scripts;
  their effects land in UI state, and game commands (cast a spell, open a bag) go to the server
  through the Network class. A script never draws. The UI's layout goes into the scene snapshot;
  the renderer feeder turns it into the overlay draw list and forwards it through the Renderer
  interface, like everything else.
- **The Model decides what is seen.** Whether a unit is visible or stealthed, which model it
  wears, whether it is faded or highlighted, which lights are on, what the UI shows: these are game
  rules, so the Model's **scene snapshot** decides them. It lists every visible object by its game
  id and asset name, with position, pose and appearance, plus the lights, the camera, the UI layout
  and what changed since the last frame. It contains **no handles** and uses no renderer types, so
  it can be tested with no renderer at all.
- **The Controller only delivers.** The **renderer feeder** asks the Model for the snapshot,
  translates it (asset name to mesh and material handle, game id to instance handle) and calls the
  interface. It makes no game decisions; its only memory is its handle cache.
- **Content reaches two places.** The World streaming class decides what is loaded around the
  player (today's `terrain_stream`). Loaders give the World its **collision shapes** (physics needs
  them) and give the renderer feeder the **meshes, textures and materials** to register for
  drawing. When streaming unloads an area, both go: the World drops its shapes, the feeder releases
  its handles.
- **Everything that wants something drawn goes through the Renderer interface.** Nothing on the game
  side knows which engine is plugged in (see "The build check" in section 1b).
- **The Adapter pattern on the rendering boundary.** The **records** are plain data shapes
  (handles, `FrameLight`, `InstanceData`, `FrameResults`...): a description, with no behaviour and
  no engine. The **rendering interface** (`Renderer`) is the list of calls the game makes, carrying
  the records. Each **adapter implements the interface**: it gets the records as the contents of
  each call and **translates them into its engine's own calls**. The translator lives in the
  adapter, never in the interface. The game holds "a `Renderer`" and never knows which adapter is
  behind it.
- **Adding an engine means writing one adapter** that implements the same interface; the game
  does not change. An adapter never calls the game: it answers the calls it is given, keeps its
  results, and hands over a copy when asked.
- **Counting the calls.** `Counting` implements the interface too: it wraps any renderer, counts
  every call by kind, and passes it on unchanged. The program may plug in an adapter wrapped in it;
  neither the game nor the adapter can tell.
- **The Bevy adapter is today's implementation.** Bevy's renderer expects to read Bevy's own
  entities, so this adapter turns our calls back into Bevy objects. Its job is to prove that the
  whole client can run through the interface, which makes the interface a complete specification.
  When our own C++ engine passes the same contract tests and draws the whole client, the Bevy
  adapter can be retired.
- WoW file formats are *loaders* that turn files into generic meshes, textures and materials. A
  mod's glTF model takes the same road.

## 1b. Where today's code goes

**The Model lives in Bevy's ECS** (its game database: entities, components, resources), as agreed
on 2026-12-13. Bevy stays the app host and the ECS; only Bevy's *rendering* parts are kept away
from the game side.

**The build check.** The game side (Model and Controller crates) may depend on `bevy_ecs` and
`bevy_app` (the database and the app host), **never on `bevy_render`, `bevy_pbr` or wgpu**, and
never on an engine crate. **The Model does not depend on `render-records` either**: its scene
snapshot uses the Model's own types, and only the renderer feeder (Controller) knows the
interface. `render-records` holds the **records** and depends on **neither Bevy nor wgpu**. The
**rendering interface**, `renderer`, is its own small crate that depends on the records only. Each
**adapter implements the rendering interface**: it depends on the interface and the records, and
on its engine; an engine of ours depends on the records only; the interface never depends on an
adapter. **Content loaders may use the records**: they fill them in general terms (a WoW batch or a
mod's glTF material becomes a `MaterialData`), and never see the interface (decided 2026-12-15).
The app's start-up code is the one place that plugs the chosen adapter in behind the rendering
interface. **Until the mixed crates are split**, they may call the interface, and their rendering
code may use the adapter; every file of theirs that uses an adapter is counted in the ledger
(rows L1 and L1b). Since 2026-12-18 the routing rule, not a falling count, keeps this from eroding
([ledger.md](ledger.md), "How the rows are kept honest"). The build fails if any of these is broken, so the rule cannot slowly
erode.

Crate names follow this design's names, with no prefix (the table in
[client-packages.md, section 3b](client-packages.md#3b-names)). The table below lists the crates as
they are named today.

| Crate today | What it holds today | Where it goes |
|---|---|---|
| `formats`, `mpq`, `blp`, `dbc`, `adt`, `wdt`, `wmo`, `m2`, `byte-reader` | File formats | Already clean: content loaders. No change. |
| `benilla-protocol` | Wire protocol and game vocabulary | Splits in two: the game vocabulary goes to the Model, the wire to the Controller ([client-packages.md](client-packages.md)). |
| `benilla-ui` | Engine-free FrameXML parsing, anchors, z-order | Already engine-free: becomes part of the UI state (Model) and the UI script runner (Controller). |
| `benilla-assets` | Bevy asset loaders over the MPQs, and the shaders | Splits: the loaders become content loaders; the shaders move to the engine side. |
| `benilla-world` | **Mixed**: rendering (`static_gx`, `lighting`, `model_render`, `mesh_tag.rs`, sky, particles) next to game rules (`collision`, `terrain_stream`, `interact`, `rig_anim`) | Splits over time: rendering moves behind the interface (engine + Bevy adapter); collision and other rules go to the Model; `terrain_stream` becomes the World streaming class. |
| `benilla-water` | Improved water rendering + wave simulation | Engine side (the wave simulation that only looks good is rendering, not game rules). |
| `benilla-app` | **Mixed**: everything else, in one crate: net, player, camera, UI glue (`ui_*`), entities, and render reach-ins (`post`, `portrait`, `torch_shadow`, ~31 files spawning Bevy meshes) | Splits over time into Model, Controller and the Bevy adapter, area by area (section 6). |
| `world-viewer` | The world viewer: the engine with no game attached | Stays useful: a second user of the interface, proving the engine works without the game. |
| `launcher`, `buildstamp` | Launcher, build stamp | No change. |
| `image-compare`, `depthgen` | Test and offline tools | No change. |

M created `render-records` (born as `benilla-render`). The splits of `benilla-world` and `benilla-app` happen gradually, one
area at a time (section 6), never as one big move.

## 2. The rules

> **The Model holds every ground truth and the rules that change it. Only Controller classes and
> the Model's own rules change the Model. Rendering is reached only through the Renderer
> interface, and it never changes the Model. The Model never names a rendering detail.**

### Where state lives: the test

Something belongs in the **Model** if **both** are true:
1. the game, the UI, saving, or another class needs it, **and**
2. it is safe for any UI script or mod to read.

Otherwise it stays **inside its Controller class**, as working memory or as a secret.

| Area | In the Model | Inside the Controller class |
|---|---|---|
| **Input** | Key bindings (saved, the UI edits them); cursor position (UI hover and picking need it); input mode, typing in chat or moving; what the player is doing (moving forward, turning, jumping: physics uses it, the server is told, animation shows it) | Which keys are physically down this instant (raw scratch; it becomes "moving forward" in the Model) |
| **Camera** | Position, angles, zoom, mode (follow, first person); staying out of walls is a physics rule in the Model | Turning a mouse drag into an angle change (no state of its own) |
| **Server messages** | Connection status, realm, character list, logged in or not (the login screens show them); server time (day and night lighting); everything the server tells us (units, positions, auras, chat) | Half-received packets, the outgoing queue; **the session key, password and encryption state: sealed, never in the Model**, because any addon could read them there |
| **World streaming** | What is loaded (the World's collision shapes) | Its load queue |
| **UI** | Open windows, layout, text, addon settings | The script runner's own interpreter state while a script runs |
| **What is seen** | The scene snapshot: visible objects by game id and asset name, position, pose, appearance; lights; camera; UI layout; what changed | — |
| **Renderer feeder** | Nothing of its own | Its **handle cache**: asset name to mesh/material handle, game id to instance handle. Handles are rendering details, so the Model may not hold them; nothing else needs them, so the test allows them here. |

**Mods read the Model and change it only through commands.** A mod (or any UI script) may read
anything in the Model, which by the test holds nothing secret. It never writes the Model directly:
it asks, through the same commands the UI uses, and Controller classes decide. That leaves room for
WoW-style protected actions (for example, an addon may not cast a spell by itself).

**Visual facts are allowed in the Model.** Fade, tint and highlight are things the game decides
("this unit is a ghost", "this is the target"), so they are Model facts. What is *not* allowed is
engine data: materials, GPU bits, render layers, handles.

### Rendering reach-ins today, and under the rules

| Today (game code does this) | Under the rules |
|---|---|
| Swaps a model's GPU material to fade it, highlight it, or make it a ghost | Sets a plain **Appearance** fact on the unit in the Model: `fade 0.4`, `highlighted`, `tint`; the scene snapshot reports the change and the feeder sends it as an instance change; the adapter turns it into engine data |
| Packs or reads bits of `MeshTag` (highlight bit, fade alpha, rig slot, indoor weight), mentioned in 18 app files (some only read it) and 19 `benilla-world` files | `MeshTag` lives in one place, inside the Bevy adapter; game code never sees it, and it disappears with that adapter |
| Picks `RenderLayers` for portraits and UI models (17 app files) | Asks for a **CameraView** ("a portrait of unit X", "a model preview in this UI box"); the engine owns layers |
| Spawns Bevy meshes/materials directly (`Mesh3d`, `MeshMaterial3d` in 31 app files, 24 in `benilla-world`, 4 in `benilla-water`) | The object exists in the Model; the scene snapshot lists it, and the feeder registers it once, then sends only changes |
| Each off-world picture registers its own GPU light buffer | A CameraView carries its own light; the engine fills the shared parts (already one registry, `5e60a39e`) |
| Game code reads Bevy picking / render state directly | Reads **FrameResults** at the end of the frame, then changes the Model itself |

**Building the snapshot changes nothing.** It is a question the Model answers about itself
("what is seen this frame?"), so it reads World, Camera and UI state and never changes them.

**How the snapshot finds what changed.** The Model marks what changed since the last frame. Bevy's
ECS already does this for every component (its built-in change detection), so this costs no copy
of the world. The snapshot lists objects that are **new**, **changed** or **gone**; the feeder turns
them into `create_instance`, `update_instance` and `release_instance`.

**The feeder holds no game logic.** It only translates and delivers. If a decision about what is
seen needs making, it is made in the Model's snapshot rules, never in the feeder.

**The server has the final say.** Our physics is the client's local version: it predicts the
player's own movement and settles creatures on the ground. Server messages correct it; the Network
class hands the correction to the Model, and the Model applies it.

**Testing gets easier.** Game rules can be tested with no renderer and no input: step the Model and
check where things end up.

**We start with the architecture.** Every new piece of work follows these rules completely, from
its first line: new rendering reaches the engine only through the rendering interface, into an
adapter. If the rendering interface or the adapter it needs does not exist yet, they are built
**first**, before the new work (seventh revision, 2026-12-15). Only **old** code may wait: it is
moved over gradually (section 6), one area at a time, each step tested in game. Today's FrameXML keeps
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
        class WorldStreaming {
            load queue
        }
        class UiScriptRunner
        class RendererFeeder {
            handle cache
            translates, no game decisions
        }
    }
    namespace Model {
        class World {
            game state and rules
            physics, collision shapes
        }
        class CameraState
        class UiState
        class SceneSnapshot {
            what is seen, in game terms
            new, changed, gone
            no handles
        }
    }
    class Renderer {
        <<interface>>
    }
    class BevyAdapter {
        today
        keeps latest FrameResults
    }
    class CppEngineAdapter {
        later
    }
    class Counting {
        counts each call by kind
        passes it on unchanged
    }
    InputHandler --> World : changes
    InputHandler --> UiState : cursor, input mode
    NetworkClient --> World : changes
    CameraControl --> CameraState : changes
    WorldStreaming --> World : loads collision shapes
    UiScriptRunner --> UiState : changes
    UiScriptRunner --> NetworkClient : game commands
    UiState ..> World : reads
    CameraState ..> World : physics keeps it out of walls
    SceneSnapshot ..> World : reads
    SceneSnapshot ..> CameraState : reads
    SceneSnapshot ..> UiState : reads
    RendererFeeder --> SceneSnapshot : triggers, receives
    RendererFeeder --> Renderer : calls
    InputHandler ..> Renderer : asks for FrameResults
    BevyAdapter ..|> Renderer : implements
    CppEngineAdapter ..|> Renderer : implements, later
    Counting ..|> Renderer : implements
    Counting --> Renderer : wraps any renderer
```

**Plain English.** The game side holds a Renderer and nothing else. Which adapter is behind it is
chosen once, at start-up, and may be wrapped in `Counting` to count the calls. Each adapter
implements the interface (the Adapter pattern); no arrow goes from an adapter to the Controller or
the Model. (Picking
results are shown here read by the input handler, since "what is under the mouse" is input; any
Controller class may ask for FrameResults.)

### 3b. What the interface offers

```mermaid
classDiagram
    direction TB
    class Renderer {
        <<interface>>
        submit_sky(sky colour, sun SkySource, moon SkySource)
        submit_light(FrameLight, LightTable)
        submit_weather(FrameWeather)
        create_mesh(MeshData) MeshHandle
        create_texture(TextureData) TextureHandle
        create_render_target(size, format) TextureHandle
        create_material(MaterialData) MaterialHandle
        update_material(MaterialHandle, MaterialData)
        create_instance(InstanceData) InstanceHandle
        update_instance(InstanceHandle, InstanceChange)
        release_mesh(MeshHandle)
        release_texture(TextureHandle)
        release_material(MaterialHandle)
        release_instance(InstanceHandle)
        submit(FrameDescription)
        render(Surface)
        results() FrameResults
    }
    class Handle {
        index
        generation : detects a stale handle
    }
    class FrameDescription {
        frame : number
        views : list of CameraView
        settings : RenderSettings
        overlay : OverlayDrawList
    }
    class CameraView {
        camera : position, direction, lens
        subject : what the camera is about, and how far around it
        target : the screen, or a render-target TextureHandle
        picture : its width and height in pixels
        light : FrameLight of its own, or the world's
        takes : which shared data it uses
    }
    class SkySource {
        direction : toward the body
        kind : at infinity, or a point
        angular size : how wide it looks
        colour, strength
    }
    class FrameLight {
        sun, moon : SkySource
        sky : colour
        fog : light, distances
        exposure, tone curve
        bounced light : what finding it may cost
        emissive switch
    }
    class FrameWeather {
        wind : direction, gust, distance travelled, sway of grass and leaves
    }
    class LightTable {
        every point light, nearest the camera first
    }
    class PointLight {
        position, colour, strength, reach
        casts shadows
    }
    class InstanceData {
        owner : the game's id for its object
        mesh : MeshHandle
        material : MaterialHandle
        transform
        foot : the point it stands on, which its sway turns on
        pose : bone set, or none
        appearance : fade, tint, highlight
        flags : indoors, wind, etc.
    }
    class InstanceChange {
        changed : a bit mask of the fields below
        transform with foot, pose, appearance, visible
    }
    class OverlayDrawList {
        rectangles : position, colour, TextureHandle, UV
        text runs : font, size, colour, string
        clip rectangles
        in draw order
    }
    class MaterialData {
        base colour texture
        normal map, depth map
        roughness, metal, emissive
        blend : opaque, cutout, blended, additive, modulate
        general terms only, no format words
    }
    class FrameResults {
        frame : which frame these came from
        status : ok, or device lost
        picking : owner id under the mouse
        timings
    }
    Renderer ..> SkySource : submit_sky
    Renderer ..> FrameLight : submit_light
    Renderer ..> LightTable : submit_light
    Renderer ..> FrameWeather : submit_weather
    Renderer ..> FrameDescription : submit
    Renderer ..> InstanceData : create_instance
    Renderer ..> InstanceChange : update_instance
    Renderer ..> FrameResults : results returns a copy
    Renderer ..> Handle : every handle is one
    FrameDescription *-- CameraView
    FrameLight *-- SkySource
    LightTable o-- PointLight
    FrameDescription *-- OverlayDrawList
    InstanceData --> MaterialData : by handle
```

**Plain English.**
- **These are the records.** Everything in this diagram except the `Renderer` interface is plain data
  in `render-records`. The `Renderer`'s list of calls is also what every adapter answers. Each adapter
  implements the rendering interface and translates the records into its own engine's terms.
- **Handles.** The game side never holds GPU objects. It asks the interface to create a mesh, a
  texture, a material or an instance and gets back a handle: a number plus a **generation** stamp.
  When a handle is released and its number reused, the generation changes, so an old handle (for
  example in a late result) is recognised as stale instead of pointing at the wrong thing. Each
  kind has its own release call, which a C boundary needs.
- **Instances are registered once, then only changes are sent.** A scene has thousands of objects;
  most do not change in a given frame. The feeder creates each instance once, sends a small
  change when it moves, animates, fades or hides, and releases it when it goes. An `InstanceChange`
  carries a bit mask saying which fields changed, so it crosses C as one plain record.
- **Each instance carries its owner,** the game's own id for the object it shows. Picking reports
  that id, so "what is under the mouse" leads straight back to a unit.
- **One frame description per frame,** for what is cheap and changes every frame: the views, the
  settings and the UI overlay. The description is a *description*, not commands, so the engine is
  free to sort, cull and batch its own way.
- **The frame's light comes in two calls of its own,** because the game knows it in two parts.
  `submit_sky` carries the sky's colour, the sun and the moon (each a `SkySource`): they are known
  early in the frame, and much of the frame depends on them (the sky itself, the clouds, the water,
  the shadow's direction). `submit_light` carries the whole light, a `FrameLight` and the
  `LightTable` of every point light, once fog and the point lights are gathered, late in the frame.
  Its sky, sun and moon are those of the same frame's `submit_sky` (the game describes both from one
  sky), so an engine that wants the light once a frame may use `submit_light` alone. **Point lights
  are a deliberate exception** to "register once": there are at most a few hundred, they are small,
  and the engine re-bins them every frame anyway, so they are resent each frame, and the engine bins
  them its own way (this is where leftovers row 26's light binning lives).
- **The weather is one small record a frame,** `FrameWeather`: the wind now, rain and wetness when a
  step needs them. Everything that sways, and its shadow, moves by it
  ([l3-sun-shadows.md](l3-sun-shadows.md), section 10).
- **Camera views.** The world camera is one `CameraView`, built from the Model's camera state. A portrait, the
  character pane, the login scene and a UI model preview are views too, each with its own light,
  drawn into a **render target** made with `create_render_target`. That returns an ordinary
  TextureHandle, so the UI overlay shows the picture like any other texture. The registry we built
  (`5e60a39e`) is the first piece of this.
- **Materials are generic.** A WoW M2 material, a WMO material, terrain layers and a mod's glTF
  material all become the same kind of record with named fields in **general terms**: no WMO, M2
  or MOMT words in the records. Each format's **loader** translates its own words into these terms
  (a WMO's vertex colours become "baked light", its MOMT night glow an emission colour "at night");
  **engine tricks** (Bevy's fade and depth-prime twins) stay private to their adapter. The old
  "value-coded float lanes" (a number meaning a mode when it is above 1.5) go: modes become named
  fields. Step M3 gives `MaterialData` its first fields (`render-records/DESIGN.md`).
- **Overlay.** The 2D draw list the feeder makes from the UI layout in the scene snapshot: rectangles
  (coloured or textured), text runs and clip rectangles, in draw order. Fonts and the exact layout
  are defined in the UI step; the outline above is what M reserves.
- **FrameResults is kept by the adapter.** The interface holds nothing; the adapter keeps the
  latest results it has, and `results()` returns a **copy**. It is labelled with the frame it came
  from, because GPU results normally arrive one or two frames after that frame was submitted
  (every modern engine works this way). Its `status` also reports a lost GPU device (see 3c).

### 3c. Lifetimes, timing and errors

- **Data is copied on the call.** `create_mesh`, `create_texture` and the other create and update
  calls copy what they are given; the caller may free its data as soon as the call returns. Nothing
  crosses the boundary as a borrowed pointer that must stay alive.
- **Releasing something still in use is safe.** Releasing a mesh, texture or material that
  instances still use, or that the GPU is still drawing, only marks it: the engine frees it once
  nothing uses it any more. The handle is dead at once (its generation is retired).
- **One thread calls the interface.** The frame loop calls it from one thread, in this order each
  frame: `submit_sky`, `submit_weather`, `submit_light`, `submit`, `render(Surface)`, `results()`. The
  create/update/release calls may come before or after `submit_light`, because the light does not
  depend on the objects; `submit_weather` may come at any point before `submit`. The engine may
  draw frame N on its own render thread while the game builds frame N+1 (pipelining, as Bevy does
  today); that is the engine's business and invisible to the game side.
- **Errors are returned, never thrown across the boundary.** A create call that fails (out of
  memory, a bad format) returns an error code instead of a handle; the feeder logs it and
  skips that object. Nothing panics or unwinds across the interface, which a C boundary forbids.
- **A lost GPU device is recoverable.** If the device is lost, `FrameResults.status` says so. The
  Controller clears the feeder's handle cache and registers everything again **from the
  Model**. This works precisely because the Model holds every ground truth: nothing is lost with
  the GPU.

### 3d. Inside the Bevy adapter

```mermaid
classDiagram
    direction TB
    namespace game {
        class ProgramStartUp {
            launcher, world viewer
            chooses the adapter, once
        }
        class RendererFeeder {
            describe_sky : early in the frame
            build_light_data : late in the frame
        }
        class Delivery {
            Sky : straight after describe_sky
            Light : straight after build_light_data
            place() gives schedule and set
        }
        class Rendering {
            the game's hold on the interface
            knows only a Renderer
        }
    }
    namespace renderer {
        class Renderer {
            <<interface>>
            submit_sky
            submit_light
        }
        class Counting {
            counts each call by kind
            passes it on unchanged
            counts() CallCounts
        }
    }
    namespace bevy_adapter {
        class BevyAdapter {
            takes each call
            puts its records in the inbox
        }
        class BevyAdapterPlugin {
            adds Inbox and SceneLight to Bevy
            schedules the delivery steps
            sky : Slot
            light : Slot
        }
        class Slot {
            schedule
            set
        }
        class Inbox {
            the calls taken, not yet delivered
            at most one sky, one light
        }
        class DeliverySteps {
            deliver_sky
            deliver_light
            write only what changed
        }
        class SceneLight {
            frame : FrameLight
            table : LightTable
            to_sun()
            to_moon()
            shadow_travel()
        }
    }
    class BevyRenderingCode {
        light packer, fog, sky, clouds
        water
    }
    ProgramStartUp --> Rendering : hands the renderer to
    ProgramStartUp --> Counting : wraps the adapter in
    ProgramStartUp --> BevyAdapter : makes, with its plugin
    ProgramStartUp --> BevyAdapterPlugin : hands it the places, adds it to the app
    ProgramStartUp ..> Delivery : reads the places
    RendererFeeder --> Delivery : orders the places in the frame
    BevyAdapterPlugin *-- Slot
    RendererFeeder --> Rendering : calls through
    Rendering --> Renderer : holds one
    Counting ..|> Renderer : implements
    Counting --> Renderer : wraps any renderer
    BevyAdapter ..|> Renderer : implements
    BevyAdapter --> Inbox : puts calls in
    BevyAdapterPlugin --> Inbox : shares
    BevyAdapterPlugin --> DeliverySteps : schedules
    DeliverySteps --> Inbox : takes the calls out
    DeliverySteps --> SceneLight : writes
    BevyRenderingCode ..> SceneLight : reads
    class DebugPanel {
        light readout
    }
    DebugPanel ..> SceneLight : reads (ledger L1b)
```

**Plain English.**
- **Program start-up** (the launcher and the world viewer) is the one place that chooses the
  adapter, once. It makes the Bevy adapter together with its plugin, wraps the adapter in `Counting`,
  and hands the result to `Rendering`.
- **`Rendering` is the game's hold on the interface.** It knows only "a Renderer", never which
  engine is behind it. The renderer feeder's steps call through it: `describe_sky` early in the
  frame, `build_light_data` late.
- **`Counting`** implements the interface too: it wraps any renderer, counts each call by kind and
  passes it on unchanged. Its counts are the "sent" numbers of "the calls add up".
- **`BevyAdapter` implements the interface.** Bevy's rendering code runs inside Bevy's frame and
  reads Bevy's own data, so the adapter does not draw when called: it puts each call's records in
  the **Inbox**, a letterbox it shares with its plugin. The Inbox holds at most one sky and one light,
  the latest of each.
- **`BevyAdapterPlugin`** adds the Inbox and `SceneLight` to Bevy and schedules the adapter's two
  **delivery steps**. The adapter knows nothing of the game, so it does not know on its own where
  "straight after `describe_sky`" is. The game names two places in its frame, **`Delivery`** `Sky`
  and `Light`, and its lighting plugin orders them: `Sky` straight after `describe_sky`, `Light`
  straight after `build_light_data`. Program start-up reads those places and hands them to the
  adapter as two **`Slot`s** (a schedule and a set), and adds the plugin to the app. So `deliver_sky`
  runs straight after `describe_sky`, `deliver_light` straight after `build_light_data`, and every reader sees this frame's light at the same point in the frame.
  Each takes its call out of the Inbox and writes into `SceneLight` only what changed, so a reader
  that watches for changes sees one only when the light moved.
- **`SceneLight`** is the frame's light as the adapter delivered it. **Bevy's rendering code** reads
  it: the light packer, the fog, the sky, the clouds and the water. Outside the
  rendering code only the debug panel reads it (ledger row L1b).
- No arrow goes from the adapter to the game. The adapter knows only the interface it implements
  and the records.

## 4. One frame, end to end

```mermaid
sequenceDiagram
    box Game side
        participant C as «package» Controller
        participant M as «package» Model
    end
    participant R as «interface» Renderer (the rendering interface)
    box Rendering side (swappable)
        participant A as Engine adapter (one per engine)
        participant E as Rendering engine (Bevy's today, our own C++ engine later)
    end
    Note over C,E: frame N
    C->>M: 1. hand over inputs and server updates (moving forward, unit X is here)
    M->>M: 2. step the rules: physics, camera out of walls
    C->>M: 3. build this frame's scene snapshot (renderer feeder asks)
    M->>M: the snapshot rules decide what is seen (reads only)
    M-->>C: snapshot: new, changed, gone, lights, camera, UI layout
    C->>R: 4. submit_sky, then create_* for new things, update_instance for changes, release_* for gone things
    C->>R: 5. submit_light, and submit(FrameDescription for frame N, incl. the UI overlay)
    C->>R: 6. render(Surface)
    R->>A: 7. each call lands in the plugged-in adapter, which implements the interface
    A->>E: 8. the adapter translates the records into its engine's own calls
    E->>E: 9. cull, sort, bin lights, shadows, draw every view on the GPU
    E-->>A: 10. results of an EARLIER frame (N-1 or N-2) arrive from the GPU
    A->>A: 11. keep them as the latest FrameResults
    C->>R: 12. results()
    R->>A: results() lands in the adapter
    A-->>R: a copy of its latest FrameResults, labelled with its frame (e.g. N-1)
    R-->>C: the copy, through the interface
    C->>M: 13. update state (e.g. the hovered unit)
    Note over C,E: the change of step 13 is drawn in frame N+1
```

**Plain English.**
1. Controller classes (input, network, camera control, UI scripts) hand what happened to the Model:
   "the player is moving forward", "unit X is now here", "the camera was dragged".
2. The Model steps its own rules: physics moves things and keeps the camera out of walls.
3. The renderer feeder asks the Model for this frame's scene snapshot. The Model decides what is
   seen (reading only) and hands back the snapshot in its own terms.
4. The feeder translates it into handles: it registers new things, sends changes for objects that
   changed, and releases what is gone.
5. It submits the frame's light in its two calls (the sky early in the frame, the whole light
   late; section 3b) and one FrameDescription for the frame, including the UI overlay.
6. It asks for the frame to be drawn to the window.
7. The Controller holds only the interface, but the object behind it is the plugged-in adapter,
   which implements it: each call lands in the adapter, with its records.
8. The adapter translates the records into its engine's own calls. The translation is the
   adapter's job; the interface only names the calls.
9. The engine does its own work: culling, sorting, lights, shadows, drawing every view on the GPU.
10. Results come back from the GPU a frame or two late, so what arrives now belongs to an earlier
    frame.
11. The adapter keeps them as its latest FrameResults.
12. At the end of the frame, the Controller calls `results()` on the interface. Like every other
    call, it lands in the adapter, which hands back a copy of its latest FrameResults, labelled with
    the frame it came from. The copy comes back through the interface: the Controller knows only
    the interface, never the adapter.
13. The Controller hands the result to the Model, for example which unit the mouse is over. That
    change is drawn in the next frame.

No arrow from the rendering side reaches the Model or the Controller.

### 4b. One frame's light, through the Bevy adapter

```mermaid
sequenceDiagram
    box Game side
        participant F as Renderer feeder
        participant H as Rendering (the game's hold)
    end
    participant R as «interface» Renderer
    box Bevy adapter
        participant A as BevyAdapter
        participant I as Inbox
        participant D as Delivery steps
        participant S as SceneLight
    end
    participant B as Bevy's rendering code
    Note over F,B: frame N, early: the sky
    F->>H: 1. describe_sky reads the Model's sky
    H->>R: 2. submit_sky(sky, sun, moon)
    R->>A: the call lands in the adapter (Counting counts it on the way)
    A->>I: 3. keep the sky
    D->>I: 4. deliver_sky takes it out (straight after describe_sky)
    D->>S: 5. write sky, sun, moon if they changed
    B->>S: 6. sky, clouds, water, shadow direction read it
    Note over F,B: frame N, late: the whole light
    F->>H: 7. build_light_data gathers fog and every point light
    H->>R: 8. submit_light(FrameLight, LightTable)
    R->>A: the call lands in the adapter (Counting counts it on the way)
    A->>I: 9. keep the light
    D->>I: 10. deliver_light takes it out
    D->>S: 11. write the light and the table if they changed
    B->>S: 12. the light packer reads it, every surface is lit
```

**Plain English.**
1. Early in the frame, the feeder's `describe_sky` reads the Model's sky.
2. It calls `submit_sky` through `Rendering`, the game's hold on the interface.
3. `Counting` counts the call and passes it on; the adapter keeps the sky in its Inbox.
4. The adapter's `deliver_sky` runs straight after `describe_sky` and takes the sky out.
5. It writes the sky, sun and moon into `SceneLight`, if they changed.
6. The sky, the clouds, the water and the shadow's direction read them.
7. Late in the frame, the feeder's `build_light_data` gathers the fog and every point light.
8. It calls `submit_light` through `Rendering`.
9. Counted and passed on, the light lands in the Inbox.
10. `deliver_light` runs straight after `build_light_data` and takes it out.
11. It writes the frame's light and the light table into `SceneLight`, if they changed.
12. The light packer reads them, and every surface is lit by them.

## 5. Modding check (asked of every design step)

- A mod adds a model: a loader turns its file (glTF) into mesh + texture + material data. The
  interface does not care where it came from. **Yes.**
- A mod restyles light or materials: material records have named fields, not hidden codes. **Yes.**
- A mod replaces the UI: it swaps the Model's UI state part and its script runner; the World is
  untouched, and drawing still goes through the overlay. **Yes, later** (UI step).
- A mod reads game state: it reads the Model, which by the test in section 2 holds nothing secret.
  **Yes, safely.** It changes the game only through commands, never by writing the Model.
- A mod adds gameplay content: needs a server we host. Out of the client's scope.

## 6. How we get there (no big rewrite)

```mermaid
flowchart LR
    D[THIS DESIGN<br/>accepted] --> M[M: render-records is born<br/>built around the interface: not done]
    M --> RI[The rendering interface and<br/>the Bevy adapter, built first<br/>restructure-plan.md phases 0 to 2]
    RI --> SUB[Every subsystem through the interface;<br/>each writes its part of the specification]
    SUB --> L3[Lighting resumes inside the adapter:<br/>L3 / L4, H, W, C]
    L3 --> CPP[Our own C++ engine<br/>built to the specification,<br/>passes the contract tests]
    CPP --> OFF[Bevy adapter retired:<br/>Bevy = app and ECS host only]
    M -.-> MV[Gradual Model–View cleanup:<br/>Appearance instead of material swaps,<br/>MeshTag packing into the Bevy adapter,<br/>CameraViews instead of render layers,<br/>FrameResults instead of direct reads,<br/>ground truths moved into the Model,<br/>benilla-world and benilla-app split]
    MV -.-> OFF
```

**What M builds, against this design:**
1. `render-records`: the records, with **no Bevy and no wgpu dependency**, and the build check of
   section 1b. The rendering interface itself (the `Renderer` calls), in its own small crate,
   `renderer`: **not built in M**, which is why M's later steps went around it. Seventh revision:
   it is built before any new rendering work. Ninth revision: it is built, with its first two calls
   (`submit_sky`, `submit_light`), and the Bevy adapter implements it (sections 3b, 3d).
2. `FrameLight` and the point-light table in that crate, as plain records. This closes leftovers
   rows 13 and 15, and gives row 26's binning its home.
3. One `scene.wgsl` that every surface shader reaches only through named functions (sun
   visibility, point lights, later indirect light), never through binding numbers.
4. Material parameters as named fields and flags in the records; the Bevy adapter (phase 2 of
   the restructure plan) translates them into its own GPU bits, defined once for its Rust and its
   shaders.
5. Today's Bevy materials keep drawing; once the Bevy adapter exists, it translates these
   records into them. That
   is what makes our own engine later a change of which adapter draws, not of what is drawn.

**What M does not do:** move every old game system onto the rules. That is the gradual cleanup of
old code, which runs alongside new work (new work itself always follows the rules), area by area (equipment, spells, portraits, UI models, then the
camera, input and UI state moving into the Model, and the splits of section 1b), each one deleting
its old reach-in code in the same step. As each area moves, the Bevy adapter gets simpler.

## 7. Decisions (2026-12-14)

1. **Name of the interface crate:** `benilla-render`, renamed `render-records` (sixth revision). It
   holds the records; the rendering interface has **its own small crate**, `renderer`. Each adapter
   depends on both, because it implements the interface (ninth revision, which replaces the fifth
   revision's "adapters never see the interface").
2. **First Model–View cleanup area:** the **Appearance** fact (fade, tint, highlight) replacing
   material swaps and `MeshTag` writes in game code. Decided as "right after M"; the
   restructure plan now places it in phase 4b.
3. **Where the diagrams live:** whole-client designs in `docs/architecture/`; each engine subsystem
   gets its own diagram file next to its code (like `crates/benilla-world/src/lighting/off_world.md`).
4. **Instances are handles** (registered once, then only changes sent) and **FrameResults are
   labelled with their frame**.
5. **Every finding of the independent review is taken** (third revision, below).
6. **The Model decides what is seen** (scene snapshot in the Model; a thin renderer feeder in the
   Controller delivers it): fourth revision.
7. **Names follow this design** (sixth revision): crates, programs and records carry the names in
   these diagrams, with no prefix.

## Revision history

### Ninth revision (2026-12-18): the Adapter pattern, as built
- **Each adapter implements the rendering interface** (the classic Adapter pattern), so a call on
  the interface *is* a call on the plugged-in adapter. Each adapter depends on the interface crate
  `renderer` and on the records. This **replaces** the fifth revision's three pieces (an interface
  that "forwards calls" and adapters that "depend on the records only, never on the interface"):
  the interface names the calls, the adapter translates them, and nothing sits in between.
- **`Counting`** wraps any renderer, counts each call by kind and passes it on unchanged (section 3a).
- **The frame's light is its own two calls,** `submit_sky` and `submit_light` (section 3b), because
  the game knows it in two parts: the sky, sun and moon early in the frame, the whole light late.
  `FrameDescription` no longer carries the light. The record `SkySource` (one sky body) is drawn.
- **New section 3d** draws the Bevy adapter's inside: the adapter, its plugin, the Inbox, the
  delivery steps and `SceneLight`; the game's hold, `Rendering`; and program start-up, the one place
  that plugs the adapter in. The adapter's own plugin schedules its delivery steps.
- **New section 4b:** one frame's light, step by step, through the Bevy adapter.
- 3c's call order includes the two light calls.
- **Section 4, every call and every answer crosses the interface:** step 7 is an arrow from the
  interface to the adapter, and the copy of FrameResults goes back from the adapter to the
  interface, then to the Controller, which never hears from the adapter directly.

### Eighth revision (2026-12-15): the interface is our specification
- Our goals now come first, in [goals.md](goals.md): well-engineered software; work that comes with
  us to new projects, above all the rendering engine; the interfaces as our specifications; this
  client as the proving ground.
- The rendering interface is the **specification** our own C++ engine is built toward. The Bevy
  adapter is today's implementation; it proves the specification complete.
- There is **no in-between Rust/wgpu engine** (the old "Option B" and its `WgpuEngineAdapter`): the
  engine after Bevy is our own C++ engine. No ready-made test engine either, for now: we do not test
  the specification with another engine until we have it.
- Section 6 now follows [restructure-plan.md](restructure-plan.md).

### Seventh revision (2026-12-15): we start with the architecture
- What we put off was moving **old** code; new work was always meant to follow the architecture.
  M's steps M1 to M4 instead went around the rendering interface, which was deferred to "its first
  caller" and never built, and their diagrams showed it as if it were there. From now on: every
  new piece of work starts with the architecture; the rendering interface and the adapter it needs
  are built first; the diagrams are the architecture, and a step is done only when the code
  matches every box and arrow (no "honest about today" notes).
- Our term is **the rendering interface** (the crate stays `renderer`, the UML element
  «interface» Renderer). Older text that said "the door" meant the same thing; it was corrected on 2026-12-15, in
  phase 0 of docs/architecture/restructure-plan.md.

### Sixth revision (2026-12-14): names follow the UML
- The record for one camera's picture is `CameraView`, no longer `View`, which is a package name.
- `FrameDescription` carries a `LightTable` (every point light, nearest first), as built in M1;
  the diagram said "list of PointLight".
- Crate names follow the diagrams with no prefix: `render-records` (was `benilla-render`), and
  `renderer` for the rendering interface. The full table is in client-packages.md, section 3b.

### Fifth revision, correction (2026-12-14): the translator lives in the adapter
- The sequence diagram had the direction right: the interface calls the adapter, the adapter keeps
  its data, the interface retrieves it. Three places said otherwise and are fixed: the build check
  ("each engine and its adapter depend on `benilla-render`", which `benilla-render` then also
  held the interface), the class diagram ("implements" arrows from each adapter to the interface)
  and the package diagram's "implemented by" labels.
- The boundary now has three named pieces: the **records** (plain data and the list of calls, in
  `benilla-render`), the **interface** (forwards calls, retrieves results, translates
  nothing, its own small crate) and the **adapters** (each translates the records into its engine).
  Adapters depend on the records only, never on the interface.
- The records use **general terms only** (section 3b): WoW words stay in the loaders, engine tricks
  in the adapter.

### Fourth revision, correction (2026-12-14)
- Sequence diagram: `results()` now goes through the interface **to the adapter**, which returns
  the copy. The interface never answers by itself; every call reaches the adapter.

### Fourth revision (2026-12-14): the Model decides what is seen
- **The Model decides what is seen.** The frame builder is gone. In its place: a **scene
  snapshot** built by the Model (what is visible, by game id and asset name, with position, pose,
  appearance, lights, camera, UI layout and what changed; no handles, no renderer types), and a
  thin Controller class, the **renderer feeder**, that triggers the snapshot, translates it into
  handles and delivers it through the interface. Game decisions about what is seen can no longer
  leak into the Controller.
- **Build check tightened:** the Model does not depend on `benilla-render`; only the feeder does.

### Third revision (2026-12-14): findings of an independent review
- **New section 1b:** the Model lives in Bevy's ECS; a table placing every crate of today; the build
  check (game side may use `bevy_ecs`/`bevy_app`, never `bevy_render`/`bevy_pbr`/wgpu;
  `benilla-render` uses neither Bevy nor wgpu).
- **The handle cache** (now the renderer feeder's) is allowed working memory; changes are found through the
  Model's change marks (Bevy's built-in change detection).
- **Every instance carries its owner id**; picking reports it. **Handles carry a generation** so
  stale ones are detected; **typed release calls**; `InstanceChange` has a **field mask**.
- **New section 3c:** data copied on the call, safe deferred release, one calling thread with the
  engine free to pipeline, errors returned (never thrown), device loss recovered from the Model.
- **FrameResults is kept by the adapter** and `results()` returns a copy; the sequence diagram now
  shows results of an earlier frame, `render(Surface)`, and that step 13's change is drawn next frame.
- **`create_render_target`** for portraits and previews; an outline of the **overlay draw list**.
- **Physics gets its geometry:** loaders give the World its collision shapes; a **World streaming**
  Controller class decides what loads and unloads.
- Small fixes: Camera depends on World (stated); the FrameResults arrow reads as a pull; point
  lights are a stated exception to "register once"; the engine today is Bevy's renderer; code counts
  corrected (31 app files spawn Bevy meshes, plus 24 in `benilla-world` and 4 in `benilla-water`;
  `MeshTag` is in 18 app files, some only reading it).
- Also taken: **visual facts** (fade, tint, highlight) are allowed in the Model, engine data is not;
  **mods read the Model and change it only through commands**.

### Second revision (2026-12-14): ground truths in the Model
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
- The sequence diagram gained a step where the Model steps its own rules.

### First revision (2026-12-14): the interface is the only door
- **Controller and Model are packages** of classes, not single classes, in every diagram.
- **The Renderer interface is the only door** between the system and rendering. Adapters moved
  *behind* it: one per engine (the Adapter pattern). The first draft had one "Bevy adapter" between
  the game and the interface; that is gone.
- **The rendering side never changes the Model.** FrameResults come back through the interface; the
  Controller reads them at the end of the frame and updates the Model. The first draft's arrow
  "adapter publishes facts into the Model" is deleted.
- **The frame builder** is a read-only class in the Controller package.
- Also decided: **instances are handles** (created once, then only
  changes sent) instead of resending every instance each frame; FrameResults **labelled with their
  frame**, since GPU results arrive one or two frames late.

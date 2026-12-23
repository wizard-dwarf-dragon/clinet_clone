# L3: the sun's and moon's own shadows (design)

Status: **Design approved, 2026-12-18.** Steps L3.1 and L3.2 are built (sections 7 and 8); section 9 finishes L3.2; section 10 (L3.3) is approved; section 13 makes the edges hard. L3 builds the near map of
[sun-and-visibility.md](sun-and-visibility.md) (decisions 4, 6, 7a, 8 and 10) inside the Bevy adapter and
behind the rendering interface. The distant mountains are L3b (section 12); rain and snow are L3c.

## In one paragraph

Today the processor copies scenery and characters every time they change and hands the copies to
Bevy's own shadow light. L3 replaces that. The game describes each object once, through the
rendering interface. The adapter keeps one table of them on the graphics card, which picks what
each shadow map needs and draws it, with one command from the processor per map slice. Every
surface asks one question: how much of the sun, or the moon, reaches this point?

## 1. Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    SKY[Sky<br/>sun and moon from the server time]
    WORLD[World<br/>scenery, terrain, characters]
  end
  subgraph Controller["Controller: delivers"]
    FEED[Renderer feeder]
  end
  subgraph View["View, Visual half"]
    IF{{"«interface» Renderer<br/>submit_light (exists)<br/>create / release mesh, material<br/>create / update / release instance<br/>submit_view (the camera)"}}
    subgraph AD["Bevy adapter"]
      TABLE[(World table, on the GPU<br/>every object that can cast:<br/>mesh, material, place, bounds, pose)]
      PICK[Picker, on the GPU<br/>which objects each map needs]
      NEAR[(Near map<br/>depth as seen from the sun<br/>or the moon, true every frame)]
    end
    Q["scene.wgsl<br/>sun_visibility(point)"]
    SURF[Every surface, fog,<br/>light shafts, water]
  end
  SKY --> FEED
  WORLD --> FEED
  FEED --> IF
  AD -- implements --> IF
  TABLE --> PICK
  PICK -- draw list --> NEAR
  NEAR --> Q
  SURF -- ask --> Q
```

- **The game never mentions shadows.** It says which objects exist, where they are, where the sun
  and moon are, and where the camera is. Maps, slices and filters are the adapter's business.
- **The calls are the ones the accepted interface already lists** (renderer-interface.md, section
  3b): mesh, material and instance. `submit_view` is the camera's part of `submit`, as its own call
  until the whole frame description exists.
- **The world table is the foundation for later steps:** L4 draws torch shadows from it, and ray
  tracing would build its copy of the world from it.

## 2. One frame

```mermaid
sequenceDiagram
  participant G as Game (feeder)
  participant I as Rendering interface
  participant A as Bevy adapter
  participant GPU as GPU
  Note over G,A: only when something loads, changes or unloads
  G->>I: create_mesh, create_material, create_instance
  I->>A: the same calls
  A->>GPU: add rows to the world table
  Note over G,A: every frame
  G->>I: submit_light(sun, moon)
  G->>I: submit_view(camera)
  G->>I: update_instance (only what moved)
  I->>A: the same calls
  A->>A: which body is up? fit the map's slices to the view
  A->>GPU: one command per slice that is no longer true (section 9)
  GPU->>GPU: pick the objects, pose the characters, draw depth
  GPU->>GPU: shade: each surface asks sun_visibility
```

## 3. The rules

1. **No light without its shadow.** A body lights the world only while part of its disc is above the
   horizon, and all of that light goes through the map. Nothing fades the shadow at low sun any
   more, so a low sun cannot shine through walls (ledger row F4).
2. **One map serves both bodies.** The moon rises as the sun sets, so the map changes hands when
   both discs are at the horizon and give no direct light.
3. **An edge is hard:** about 2.4 to 2.8 texels wide across the light, whatever casts it and however far
   away (section 13). No tuned softness constant.
4. **The near map is split into slices,** sharpest near the camera. A slice is kept from frame to
   frame and drawn again only when its picture is no longer true (section 9). It reaches
   the view distance, the far slices skipping objects too small to show.
5. **Everything solid casts:** terrain, buildings, scenery, leafy cards cut to their leaf shape, and
   characters in the pose the picture shows. Objects behind the camera cast into view too.
6. **One setting, `sunShadows`,** scales cost (the size of the depth pictures). It is never an off switch.

## 4. What it replaces

```mermaid
flowchart LR
  subgraph T["Today: CPU"]
    direction TB
    T1[world_shadow.rs<br/>copies of scenery meshes]
    T2[character_shadow.rs<br/>copies of posed characters]
    T3[static_gx/shadow.rs]
    T4[shadow_core.rs<br/>Bevy's directional light]
    T1 --> T4
    T2 --> T4
    T3 --> T4
  end
  subgraph N["After L3: GPU, in the adapter"]
    direction TB
    N1[(World table)] --> N2[Picker] --> N3[(Near map)]
  end
  T == "replaced and deleted" ==> N
```

The old code goes in the same step as its replacement. This closes leftovers row 6 and ledger rows
F4 and L2. The settings `worldShadows` and `characterShadows` become `sunShadows`.

## 5. Order of work, each checked in game

1. **L3.1, the world table:** the calls, the table and the picker. Nothing changes on screen; the
   calls counted at the interface equal the rows in the table.
2. **L3.2, terrain, buildings and scenery** cast from the new map.
3. **L3.3, characters and foliage** cast from it; the old code and Bevy's shadow light are deleted.

**Check for L3.2 (seen in game, 2026-12-18):** moonlight passes through mountains. Today terrain casts
no sun or moon shadow at all, and shadows end at `shadowDistance` (80 yards by default). After L3.2 the side
of a mountain facing away from the moon, and the ground in its shadow, get no moonlight; the same by
day with the sun.

We compare frame cost against the build before, in a quiet spot and in a busy city.

## 6. Decided: (a), share the memory

**How the scenery's shapes reach the table.** They are already on the graphics card, in the
scenery renderer's own memory.
- **(a) Share that memory (chosen 2026-12-18).** The mesh call hands over the place where the shape already
  is. No second copy. The call carries a graphics-card type until the scenery renderer itself moves
  behind the interface, as option A allows.
- **(b) Send the shapes again (not chosen).** The call is clean from the start, but every shape is stored twice
  until that move.

## 7. L3.1 as built

```mermaid
flowchart LR
  subgraph Game["Game side"]
    SCEN[Scenery and buildings<br/>static_gx/feed.rs]
    GROUND[Ground and camera<br/>world_feed.rs]
    WF[WorldFeeder<br/>remembers the handles<br/>renderer-feeder/world.rs]
  end
  subgraph R["Rendering interface"]
    COUNT[Counting<br/>counts each call]
    METER[(Meter<br/>the counts)]
  end
  subgraph AD["Bevy adapter"]
    WT[(World table<br/>handles, who uses what,<br/>what changed)]
    GPU[(World table, on the GPU<br/>instances, meshes, materials)]
    LIGHT[(SceneLight<br/>the delivered light)]
    SL[Near slices<br/>which body is up,<br/>4 slices fitted to the view]
    PICK[Picker, on the GPU]
    LIST[(Draw lists<br/>one per slice)]
  end
  SCEN -- objects of a region --> WF
  GROUND -- ground cells --> WF
  WF -- create, update, release --> COUNT
  GROUND -- submit_view --> COUNT
  COUNT -- adds to --> METER
  COUNT -- the same calls --> WT
  WT -- only changed rows --> GPU
  COUNT -- the camera --> SL
  LIGHT -- sun and moon --> SL
  GPU --> PICK
  SL --> PICK
  PICK --> LIST
  METER -- must equal the rows held --> WT
```

- **The calls add up, every frame.** The adapter compares the counts at the interface with what its
  table holds, and logs an error if they ever differ. `WOW_WORLD_TABLE=1` prints both, and how many
  objects each slice picked.
- **In the table now:** the ground, buildings, their furnishings and the outdoor scenery that the
  scenery renderer draws. An object that faded out with distance is hidden. **Not yet:** characters
  (L3.3), and the models drawn one by one (game objects, animated scenery), which join before the
  old shadow code goes.
- **An instance's pose** arrives with the characters (L3.3), and **a material's texture** with the
  leafy cards (L3.3).
- **One draw list per slice, in parts:** a draw can only follow shapes that lie in the same piece of
  graphics memory, so each list has one part per piece. The ground and the scenery lie in different
  pieces.

## 8. L3.2, the near map (approved 2026-12-18)

The ground, buildings and solid scenery cast from the new near map, out to the view distance. No
call is added to the rendering interface: everything new is behind it.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    SKY[Sky<br/>sun and moon]
    WORLD[World<br/>ground, buildings, scenery]
  end
  subgraph Controller["Controller: delivers"]
    FEED[Renderer feeder]
  end
  subgraph View["View, Visual half"]
    IF{{"«interface» Renderer<br/>no new calls in this step"}}
    subgraph AD["Bevy adapter"]
      TABLE[(World table, on the GPU)]
      SL[Near slices<br/>which body is up,<br/>4 slices of the view]
      PICK[Picker, on the GPU<br/>solid objects only,<br/>until L3.3]
      LIST[(Draw lists<br/>one per slice,<br/>one part per memory block)]
      DRAW["Near map pass<br/>NEW<br/>one draw command per slice<br/>per memory block"]
      NEAR[("Near map<br/>NEW<br/>4 depth pictures")]
    end
    OLD[("Old shadow map<br/>characters, leafy cards,<br/>models drawn one by one<br/>(deleted in L3.3)")]
    Q["scene.wgsl: sun_visibility(point)<br/>NEW<br/>the one question"]
    SURF[Every surface, water,<br/>fog, light shafts]
  end
  SKY --> FEED
  WORLD --> FEED
  FEED --> IF
  AD -- implements --> IF
  TABLE --> PICK
  SL --> PICK
  PICK --> LIST
  LIST --> DRAW
  TABLE -- shapes and places --> DRAW
  SL --> DRAW
  DRAW --> NEAR
  NEAR --> Q
  SL -- where each slice is --> Q
  OLD --> Q
  SURF -- ask --> Q
```

### One frame

```mermaid
sequenceDiagram
  participant G as Game (feeder)
  participant I as Rendering interface
  participant A as Bevy adapter
  participant GPU as GPU
  G->>I: submit_light(sun, moon), submit_view(camera)
  I->>A: the same calls
  A->>A: which body is up? fit the 4 slices to the view
  A->>GPU: run the picker
  GPU->>GPU: write each slice's draw list
  loop each of the 4 slices
    loop each memory block (2 outdoors)
      A->>GPU: one draw command: follow this part of the list
    end
    GPU->>GPU: draw the slice's depth picture
  end
  GPU->>GPU: draw the world: each point asks sun_visibility
  Note over GPU: sun_visibility finds the point's slice in the near map,<br/>averages four samples close around it,<br/>and multiplies by the old map's answer (until L3.3)
```

### What changes hands

```mermaid
flowchart LR
  subgraph B["Before L3.2"]
    direction TB
    B1[CPU copies of buildings<br/>and solid scenery]
    B2[CPU copies of leafy cards<br/>and models drawn one by one]
    B3[CPU copies of characters]
    B4[(Old shadow map<br/>80 yards by default)]
    B1 --> B4
    B2 --> B4
    B3 --> B4
  end
  subgraph N["After L3.2"]
    direction TB
    N1[World table<br/>ground, buildings,<br/>solid scenery]
    N2[(Near map<br/>to the view distance)]
    N3[CPU copies of leafy cards<br/>and models drawn one by one]
    N4[CPU copies of characters]
    N5[(Old shadow map)]
    N1 --> N2
    N3 --> N5
    N4 --> N5
  end
  B == "copies of solid scenery deleted" ==> N
```

- **One question.** Every reader asks `sun_visibility`. It multiplies the two maps' answers until
  L3.3 deletes the old one, so L3.3 changes one place.
- **Water, fog and light shafts ask it in this step,** not in L3.3. They read only the old map
  today, so they would lose the shadows of buildings the moment those leave it.
- **The body not in the map gives no direct light** (rules 1 and 2): around sunset and sunrise, while
  both discs are partly up, the lower one is not drawn in. The fog's sun glow and the sun's shafts
  end when its disc has set.
- **No fade at low sun in the near map** (rule 1). The old map keeps its fade and its
  `shadowDistance` until it goes.
- **`sunShadows` arrives here** and scales the near map's cost; it has no off position.
  `worldShadows` and `characterShadows` steer only what is left in the old map, until L3.3.
- **Reach.** Ground that is loaded casts. Mountains further away, in the coarse distant
  terrain, cast since L3b (section 12).

### Where each part lives

| In the diagram | In the code |
|---|---|
| Sky, World, Renderer feeder, Renderer | As in L3.1 (section 7). No call was added. The setting `sunShadows` travels in the light record, as `FrameLight.sun_shadows` |
| World table, on the GPU | `bevy-adapter/src/world_table.rs`, uploaded by `picker.rs` |
| Near slices | `near_slices.rs`: `body_up`, `needs`, `Need::slice` (kept by `SliceKeeper`, section 9) |
| Picker, draw lists | `picker.rs`, `picker.wgsl` |
| Near map pass | `near_map.rs` (`NearMapPass`), `near_map.wgsl` |
| Near map | `near_map.rs` (`NearMap`): one depth picture with 4 layers |
| `sun_visibility` | `benilla-assets/src/shaders/scene.wgsl`; the lookup in a slice is `shadow_hook.wgsl` |
| Every surface | `terrain.wgsl`, `wow_model.wgsl`, `static_gx.wgsl`. Not yet: lit particles (`wow_effect.wgsl`), ledger row L7 |
| Water | `liquid.wgsl`, its surface and its mist |
| Fog, light shafts | `volumetric_fog.rs`, `froxel.wgsl`, `volumetric_light.wgsl`, through `air_visibility`: the same question for a point in the air |
| Old shadow map | Deleted in L3.3 (section 10) |

- **A surface and its own shadow.** The map holds true depths. The lookup compares each texel with
  the depth the surface itself has there, from the true direction of its face, so it needs to ask
  only a quarter of a texel off the surface. A wider margin, or pushing the casters back, lets light
  in under whatever stands close to a surface that the sun grazes.

## 9. Finishing L3.2: keep each slice (2026-12-21)

A problem with L3.2 as first built, its **frame time:** the picker and all four slices ran every
frame, although almost nothing changes from one frame to the next. Nothing new is
added to the rendering interface. This step also softened edges with distance, by a search through a
pyramid of each picture; section 13 took both out again.

### Where it sits

```mermaid
flowchart LR
  subgraph AD["Bevy adapter"]
    TABLE[(World table, on the GPU)]
    CH["What changed<br/>NEW<br/>the box of every object<br/>added, moved or removed"]
    SL[Near slices<br/>which body is up,<br/>what the view needs]
    KEEP["Slice keeper<br/>NEW<br/>which slices are still true"]
    PICK[Picker, on the GPU<br/>only the slices to redraw]
    LIST[(Draw lists)]
    DRAW[Near map pass<br/>only the slices to redraw]
    NEAR[("Near map<br/>4 depth pictures")]
  end
  Q["scene.wgsl: sun_visibility(point)"]
  TABLE --> CH
  CH --> KEEP
  SL --> KEEP
  KEEP -- slices to redraw --> PICK
  TABLE --> PICK
  PICK --> LIST
  LIST --> DRAW
  KEEP -- slices to redraw --> DRAW
  DRAW --> NEAR
  NEAR --> Q
  KEEP -- where each slice is --> Q
```

### One frame

```mermaid
sequenceDiagram
  participant A as Bevy adapter
  participant K as Slice keeper
  participant GPU as GPU
  A->>A: take the frame's changes, note the box of each object that changed
  A->>K: what the view needs, the body's direction, the changed boxes
  loop each of the 4 slices
    K->>K: redraw it if the view has left its box,<br/>something changed inside it, the setting changed,<br/>or the body moved on (one such slice a frame)
  end
  alt any slice to redraw
    A->>GPU: run the picker for those slices
    loop each slice to redraw
      A->>GPU: draw its depth picture (one command per memory block)
    end
  end
  GPU->>GPU: draw the world: each point asks sun_visibility
```

### Rules of keeping

- **Kept slices are a little larger than the view needs** (one eighth on each side), with the same
  texel. The picture is that much larger, so the shadows look the same and the camera can move
  inside the box before the slice must be redrawn.
- **A slice is never shown untrue.** If the view has left its box or something changed in it, it is
  redrawn in the same frame. Only the body's slow move is spread out, one slice a frame. A redraw
  that could not reach every block of memory, or a new picture, is drawn again the next frame.

### Where each part lives

| In the diagram | In the code |
|---|---|
| What changed | `picker.rs`: `Table` notes the box of each object it adds, moves or removes |
| Slice keeper | `near_slices.rs`: `SliceKeeper` |
| Picker, only the slices to redraw | `picker.rs`, `picker.wgsl` (`Pick.redraw`) |
| Near map pass | `near_map.rs` (`NearMapPass`), `near_map.wgsl` |
| Near map | `near_map.rs` (`NearMap`) |

**Measured (2026-12-21, 1600 x 900, camera still, three alternating runs each):** Stormwind 6.52 ms a
frame before, 5.82 ms after; the overlook at noon 7.83 ms before, 7.75 ms after. Both were measured with the
search still in.

## 10. L3.3, characters, leafy cards and the rest (approved 2026-12-21)

(The diagrams of this section first showed a pyramid built for each picture. Section 13 took it out.)

Everything that still casts into the old map moves to the near map: characters and their mounts,
the models drawn one by one (game objects, doors, distance-faded scenery, props in buildings) and
the leafy cards. Then the old map and Bevy's shadow light are deleted, with every setting that
steered them. After this step `sun_visibility` has one answer, the near map's.

One call is added to the rendering interface, `submit_weather`, which carries the wind ("The wind",
below). The rest of the step uses calls the interface already lists (section 3b of
[renderer-interface.md](renderer-interface.md)) that the game has not used yet: `create_texture`,
a material's base colour texture, and an instance's pose.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    WORLD[World<br/>ground, buildings, scenery]
    UNITS["Units and objects<br/>characters, mounts,<br/>game objects, props"]
    ANIM[Animation<br/>each rig's pose]
  end
  subgraph Controller["Controller: delivers"]
    FEED["Renderer feeder<br/>NEW: models drawn one by one,<br/>leafy cards with their texture"]
  end
  subgraph View["View, Visual half"]
    IF{{"«interface» Renderer<br/>NEW: submit_weather; first use of<br/>create_texture, material texture,<br/>instance pose"}}
    subgraph AD["Bevy adapter"]
      TABLE[("World table, on the GPU<br/>NEW: textures, poses")]
      KEEP[Slice keeper<br/>which slices are still true]
      PICK["Picker, on the GPU<br/>NEW: two lists a slice,<br/>still things and movers"]
      DRAW["Near map pass<br/>NEW: cutouts sample their texture,<br/>posed shapes are posed"]
      STILL[("Kept picture<br/>still things, kept<br/>as in section 9")]
      SHOWN[("Shown picture<br/>NEW: the kept picture<br/>with the movers on top")]
    end
    Q["scene.wgsl: sun_visibility(point)<br/>the near map only"]
    SURF[Every surface, water,<br/>fog, light shafts]
  end
  WORLD --> FEED
  UNITS --> FEED
  ANIM --> FEED
  FEED --> IF
  AD -- implements --> IF
  TABLE --> PICK
  KEEP --> PICK
  PICK --> DRAW
  TABLE --> DRAW
  DRAW -- still things,<br/>only when untrue --> STILL
  STILL -- copied, in a slice<br/>with a mover --> SHOWN
  STILL -- a slice with<br/>no mover --> Q
  DRAW -- movers, each frame --> SHOWN
  SHOWN --> Q
  SURF -- ask --> Q
```

- **Movers.** A mover is an instance with a pose, one whose material moves in the wind, or one
  whose place changed in the last second. Movers are left out of the kept picture and drawn on top of a copy of it every frame, so a
  walking crowd never makes a slice untrue. A mover that comes to rest is drawn into the kept
  picture once, when its slice is next redrawn, and stops being drawn on top.
- **Poses.** The posed shape is drawn in the pose the picture shows: the near map pass poses each
  vertex from the instance's bones, as the model shader does. The pose names where the game has
  already put those bones on the graphics card (decision 1 below).
- **Wind.** Leaves cast in the pose the wind gives them, by the same law as the picture, so their
  shadows sway with them (decision 3).
- **Leafy cards and other cutouts** are cut to their texture's shape: the near map pass reads the
  material's base colour texture and leaves out the see-through texels, as the picture does.
- **The shown picture costs memory and a copy:** four more depth pictures the size of the kept ones,
  one copy of each slice that holds a mover each frame. A
  slice with no mover in it is not copied: its kept picture is shown.
- **The near map goes into the GPU timer,** so the frame cost we measure includes it (section 9
  found it outside).

### One frame

```mermaid
sequenceDiagram
  participant G as Game (feeder)
  participant I as Rendering interface
  participant A as Bevy adapter
  participant GPU as GPU
  G->>I: update_instance: place, pose (only what moved or animated)
  I->>A: the same calls
  A->>A: note the changed boxes, sort movers from still things
  A->>A: slice keeper: which kept pictures are untrue (section 9)
  A->>GPU: run the picker: still list for slices to redraw, movers list for every slice
  loop each slice whose kept picture is untrue
    A->>GPU: draw the still things into the kept picture
  end
  loop each slice with a mover in it
    A->>GPU: copy the kept picture into the shown picture
    A->>GPU: draw the movers on top
  end
  GPU->>GPU: draw the world: each point asks sun_visibility
```

### The wind (approved 2026-12-21)

The leaves' shadows need the wind the leaves themselves move in. It travels in `FrameWeather`, the
record [sun-and-visibility.md](sun-and-visibility.md), section 4, already names; rain and wetness
join it with the steps that need them.

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    WEATHER["Weather<br/>one wind field:<br/>heading, gusts, distance travelled"]
  end
  subgraph Controller["Controller: delivers"]
    FEED["Renderer feeder<br/>NEW: describes the weather,<br/>once a frame"]
  end
  subgraph View["View, Visual half"]
    IF{{"«interface» Renderer<br/>NEW: submit_weather(FrameWeather)"}}
    subgraph AD["Bevy adapter"]
      HELD[("Delivered weather<br/>NEW: this frame's wind,<br/>the only copy the shaders read")]
      PICK["Picker<br/>NEW: a swaying object's box<br/>grows by the widest sway"]
      DRAW["Near map pass<br/>moves each leaf,<br/>then draws its shadow"]
    end
    LAW["wind_hook.wgsl<br/>the one sway law"]
    PICTURE["Leaves and grass<br/>in the picture"]
  end
  WEATHER --> FEED
  FEED --> IF
  AD -- implements --> IF
  HELD -- how wide --> PICK
  PICK --> DRAW
  HELD -- wind --> DRAW
  HELD -- wind --> PICTURE
  DRAW -- asks --> LAW
  PICTURE -- asks --> LAW
```

```mermaid
classDiagram
  direction LR
  class Renderer {
    <<interface>>
    submit_sky(...)
    submit_light(...)
    submit_view(...)
    submit_weather(FrameWeather) NEW
  }
  class FrameWeather {
    wind : WindState
  }
  class WindState {
    direction : where it blows now
    prevailing : its usual direction
    gust : 0 lull, 1 peak
    travelled : yards the air has moved
    grass sway : how far grass swings, 0 none
    leaf sway : how far leaves swing, 0 none
  }
  class MaterialData {
    wind : none, grass or tree (exists)
  }
  Renderer ..> FrameWeather : submit_weather
  FrameWeather *-- WindState
  MaterialData ..> WindState : says which sway applies
```

```mermaid
sequenceDiagram
  participant W as Weather (Model)
  participant F as Renderer feeder
  participant I as Rendering interface
  participant A as Bevy adapter
  participant G as GPU
  W->>W: move the wind on by this frame's time
  F->>W: read the wind
  F->>I: submit_weather(FrameWeather)
  I->>A: the same call
  A->>G: write this frame's wind, once
  A->>G: near map: leaves moved by the sway law, drawn on top of the kept picture
  A->>G: picture: the same leaves moved by the same law and the same wind
```

- **One wind for everything that sways.** The picture's leaves and grass and the leaves' shadows
  read the adapter's one copy and ask one sway law. The game's own road for the wind goes.
- **Room to swing.** The picker grows a swaying object's box by the widest sway, so a shadow is not
  cut off at a slice's edge.
- **Grass parting around characters** is about where units stand, not the wind, and stays as it is.
- **What a leaf's shadow needs besides the wind.** The sway law turns on the point a plant stands on,
  so each instance carries it, its `foot`. A cutout's material names its texture, and the shadow is
  cut where the picture is cut.
- **While the wind blows, what sways is a mover:** it is in no kept picture and is drawn on top each
  frame. When the wind stops it goes back into the kept pictures.
- **One draw command per slice, per memory block, for solid shapes, and one for cutouts.** All cutout
  textures are bound as one list. A graphics card without such lists draws no cutout shadows, and the
  log says so.

| In the wind diagrams | In the code |
|---|---|
| Weather | `benilla-world/src/wind/mod.rs` (`WindField`) |
| Renderer feeder, describes the weather | `benilla-world/src/world_feed.rs` (`describe_weather`) |
| `submit_weather`, `FrameWeather`, `WindState` | `renderer/src/lib.rs`, `render-records/src/weather.rs` |
| Delivered weather | `near_map.rs` (`Shown.wind`), the buffer every surface already reads |
| Picker, room to swing | `picker.rs`, `picker.wgsl` (`Pick.sway`), `near_map.rs` (`widest_sway`) |
| Near map pass, moves each leaf | `near_map.rs` (`Cutouts`), `near_map.wgsl` (`card_vertex`, `card_fragment`) |
| The one sway law | `bevy-adapter/src/wind_hook.wgsl` |
| Leaves and grass in the picture | `wow_model.wgsl`, `static_gx.wgsl`, through `scene::wind()` |

### Poses, as built

- **A posed object is always a mover.** Its bones change on the graphics card with no call, so it is in
  no kept picture. The feeder calls `update_instance` only when it moves, takes other bones, or
  outgrows the room its pose was given.
- **Where a pose is.** The mesh names the memory its instances' bones are in, and which of its vertex
  attributes name a point's bones and their weights. An instance's `Pose` says where in that memory
  its bones begin, how many there are, and how far from its place the posed shape reaches. The picker
  uses that reach in place of the unposed shape's box.
- **A lazily posed prop** (animated scenery) is an unposed object until its rig wakes, and is then
  registered again as a posed one.

| In the diagrams | In the code |
|---|---|
| Animation, each rig's pose | `benilla-world/src/rig_palette.rs` (`RigPalettes`), final after `RigsPosed` |
| Renderer feeder: characters, mounts, gear, posed objects | `benilla-world/src/model_render/feed.rs` (`feed_models`, `pose_of`) |
| `update_instance`: place, pose | `renderer-feeder/src/world.rs` (`WorldFeeder::pose`) |
| Instance pose | `render-records/src/world.rs` (`Pose`), `renderer/src/lib.rs` (`BonesData` in `MeshData`) |
| World table: poses | `world_table.rs` (`InstanceRow`), `picker.rs` (`Table::posed`, `Table::bones`) |
| Picker: movers | `picker.rs` (`mover_slices`), `picker.wgsl` |
| Near map pass: posed shapes are posed | `near_map.wgsl` (`posed_vertex`, `posed_card_vertex`) |

### What changes hands

```mermaid
flowchart LR
  subgraph B["Before L3.3"]
    direction TB
    B1[World table: ground,<br/>buildings, solid scenery]
    B2[(Near map)]
    B3[CPU copies of leafy cards,<br/>models drawn one by one,<br/>posed characters]
    B4[("Old shadow map, Bevy's<br/>directional light, 80 yards")]
    B1 --> B2
    B3 --> B4
  end
  subgraph N["After L3.3"]
    direction TB
    N1[World table: everything<br/>that casts, with textures<br/>and poses]
    N2[(Near map: kept<br/>and shown pictures)]
    N1 --> N2
  end
  B == "old map, its copies and<br/>its settings deleted" ==> N
```

**Deleted in this step:** `shadow_core.rs`, `world_shadow.rs`, `character_shadow.rs`,
`static_gx/shadow.rs`, the old map's half of `sun_visibility` and its fade at low sun, and the
settings that steered only that map: `worldShadows`, `characterShadows`, `worldShadowRate`,
`characterShadowRate`, `shadowDistance`, `shadowFilter`, `shadowMapSize` and `shadowCasterReach`. `sunShadows` stays, the one setting (rule 6). Ledger rows F4
and L2 and leftovers row 6 close.

### The old map deleted, as built

- **`sun_visibility` is the near map's answer** and nothing else, for every surface, the water, the
  fog and the light shafts. The passes in the air bind four inputs, no longer six.
- **The light record lost two fields,** the hand-over weight and the reach (ledger row F1).
- **A light's own shadow** (lamps, torches) no longer waits for the old map to be up, and no longer
  ends at `shadowDistance` from the camera. It is drawn when the player is within four reaches of the
  light, as before.
- **The relief's own shade** joins the sun's visibility at full strength at every height of the sun
  (rule 1). It used to fade with the old map.
- **The night fraction and the light shafts** keep their ramp with the body's height
  (`height_fade`). They are not shadows; the shafts are replaced in step W2.

### Where each part lives

| In the diagram | In the code |
|---|---|
| Renderer feeder, models drawn one by one | `renderer-feeder/src/world.rs`, fed from `benilla-world/src/model_render.rs` and the rig palette |
| Renderer feeder, leafy cards | `static_gx/feed.rs`, as for solid scenery, now with the card's texture |
| World table: textures, poses | `world_table.rs`, `picker.rs` |
| Picker: still things and movers | `picker.rs`, `picker.wgsl` |
| Near map pass: cutouts, poses | `near_map.rs`, `near_map.wgsl` |
| Kept and shown pictures | `near_map.rs` (`NearMap`) |
| `sun_visibility`, the near map only | `scene.wgsl`, `shadow_hook.wgsl` |

### Decided (2026-12-21)

1. **A pose shares the memory.** The game already writes every rig's bones to the graphics card for
   the model shader; the pose names where they are, as the mesh call does for shapes (decision (a),
   section 6). No second copy. It carries a graphics-card place until the model renderer itself
   moves behind the interface, as option A allows.
2. **Camera-facing cards cast no shadow,** as before. They are left out of the world table's casters.
3. **Leaves sway in their shadows,** with the wind. Every slice with trees in it holds movers, so we
   measure the frame cost in a forest and in a city, against the build before.

## 11. The close-up picture (approved 2026-12-21)

**What is wrong.** Beside a fire, a character's shadow from the fire shows legs and beard; the one
from the moon is a smudge. A light draws a picture of its own of the small area around it. The sun and
the moon have one picture for the first 24 yards of the view: one texel is about 1.4 inches, and
the filter spreads every edge over a few of them. A real edge that close is under half an inch wide.

**The change.** The sun and the moon get what a fire has: a small picture of their own of the area
around the character. The near map gets a fifth slice, the close-up. It is drawn around what the
camera is about, the player's character, and covers 6 yards in every direction, so whoever stands
that close is as sharp as the player. A texel is about 0.3 inches at the middle setting. The slice is
as long as the light's path. It is the same kind of picture, filled and read in the same way as the
other four. A fire needs six pictures, one a side; the light of the sun and the moon comes from one
direction, so one is enough.

The rendering interface gets no new call. The view record that `submit_view` already carries gains the
view's subject: a place, and how far around it the view is about. A renderer decides alone what to do with it.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    CAM[Camera<br/>place, direction]
    PLAYER[Player's character<br/>place, mount, gear, pose]
  end
  subgraph Controller["Controller: delivers"]
    FEED["Renderer feeder<br/>NEW: the view's subject,<br/>its place and the<br/>6 yards around it"]
  end
  subgraph View["View, Visual half"]
    IF{{"«interface» Renderer<br/>submit_view, as before<br/>NEW in its record: subject"}}
    subgraph AD["Bevy adapter"]
      KEEP["Slice keeper<br/>four slices of the view<br/>NEW: a fifth, the close-up,<br/>6 yards around the subject,<br/>as long as the light's path"]
      PICK[Picker, on the GPU<br/>one more slice to fill]
      DRAW[Near map pass]
      MAP[("Near map<br/>NEW: the close-up's<br/>kept and shown pictures")]
    end
    Q["scene.wgsl: sun_visibility(point)<br/>NEW: asks the close-up first,<br/>then the four slices"]
    SURF[Every surface, water,<br/>fog, light shafts]
  end
  CAM --> FEED
  PLAYER --> FEED
  FEED --> IF
  AD -- implements --> IF
  KEEP --> PICK
  PICK --> DRAW
  DRAW --> MAP
  Q -- reads --> MAP
  SURF -- asks --> Q
```

### One frame

```mermaid
sequenceDiagram
  participant G as Renderer feeder
  participant I as Rendering interface
  participant A as Bevy adapter
  participant GPU as GPU
  G->>I: submit_view(camera, subject)
  I->>A: the same call
  A->>A: fit four slices to the view, as before
  A->>A: fit the close-up to the subject:<br/>as wide as the area around it,<br/>as long as the light's path
  A->>GPU: redraw the close-up's kept picture<br/>only if the subject left its box<br/>or something in it changed
  A->>GPU: draw characters and other movers on top,<br/>in this frame's pose
  GPU->>GPU: each point asks: am I in the close-up?<br/>if so it answers, handing over<br/>to the next slice at its edge
```

### Rules

1. **An edge is as hard as in the other slices** (section 13), and narrower, since the texels are finer.
2. **A view without a subject** (a free camera, a scene without a player) has no close-up and costs
   nothing more.
3. **`sunShadows` scales it** like the other slices. There is no new setting.
4. **Past the 6 yards** the four slices answer, as before, and the close-up hands over at its edge.

### What it costs

About 56 MB more graphics memory. Few objects stand in so small a box, so we expect little time; we
measure it against the build before, standing and running, in Stormwind and in a forest.

### As built

- **The slice.** The close-up is slice 0, before the view's four, near to far. A view without a
  subject has an empty slice there, which holds no point and draws nothing.
- **The subject** is the avatar while the eye follows it. A free camera, a cinematic and a scene
  without an avatar have none. A test scene that shows one unit is about that unit.
- **At a picture's end** its last texel answers for where that texel is. It used to be compared with
  the surface beyond it, which drew shade where there was none.

### Where each part lives

| In the diagram | In the code |
|---|---|
| Player's character | `benilla-world/src/terrain_stream.rs` (`ViewFocus::followed`) |
| Renderer feeder, the subject | `benilla-world/src/world_feed.rs` (`describe_view`, `SUBJECT_REACH`) |
| Rendering interface, the record | `render-records/src/world.rs` (`CameraView`) |
| Slice keeper, the close-up | `near_slices.rs` (`needs`, `SliceKeeper`) |
| Picker, near map pass, near map | `picker.rs`, `near_map.rs` and their shaders, one slice more |
| `sun_visibility`, close-up first | `scene.wgsl` (`near_visibility`, `near_lit`), `shadow_hook.wgsl` |

## 12. L3b, distant mountains cast (approved 2026-12-22)

**What is missing.** The near map shows shadows out to the view distance, cast by all the ground,
buildings and scenery that is loaded. Past that there are mountains out to about 2,700 yards, loaded
as coarse ground and drawn as a backdrop. They stop no light: with the sun low behind a range, the
valley in front of it stays sunlit.

**The change.** The coarse ground is described to the renderer like the rest of the world, and each
shadow picture looks as far toward the body as the farthest thing that stands in the world.

**What it replaces.** A far map of its own, built up over many frames from a rotating disc of rays
(sun-and-visibility.md, decision 7 as it was). That was planned when a shadow picture had to be drawn
again every frame. Since section 9 a picture is kept, so the mountains cost little in the pictures we
have.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    SKY["Sky: sun and moon<br/>unchanged"]
    NEARG["Ground near the player,<br/>in full detail<br/>unchanged"]
    FARG["Distant mountains,<br/>coarse, to 2,700 yards<br/>already loaded, unchanged"]
  end
  subgraph Controller["Controller: delivers"]
    FEED["Renderer feeder<br/>NEW: also describes the<br/>distant mountains, only where<br/>no detailed ground is loaded"]
  end
  subgraph Visual["View, Visual"]
    IF["Rendering interface<br/>unchanged: the same<br/>create and release calls"]
    subgraph AD["Bevy adapter"]
      T["World table<br/>unchanged"]
      K["Slice keeper<br/>NEW: each shadow picture looks<br/>as far toward the sun as the<br/>farthest mountain"]
      P["Picker and near map pass<br/>unchanged"]
      M["Near map<br/>same pictures, same size"]
    end
    LAW["sun_visibility: the one question<br/>unchanged"]
  end
  SKY --> FEED
  NEARG --> FEED
  FARG --> FEED
  FEED --> IF
  AD -- implements --> IF
  T --> P
  K --> P
  P --> M
  M --> LAW
```

### As it runs

```mermaid
sequenceDiagram
  participant F as Renderer feeder
  participant I as Rendering interface
  participant A as Bevy adapter
  participant S as Every surface
  Note over F,A: only when ground loads or unloads
  F->>I: create: a piece of distant mountain
  F->>I: release it when the detailed ground arrives there
  I->>A: the same calls
  Note over A,S: every frame
  A->>A: is each shadow picture still true?
  A->>A: only if not: draw it again, mountains included
  S->>A: how much of the sun reaches me?
  A-->>S: 0 to 1, past every mountain in the way
```

### Rules

1. **A hill casts once.** A tile of coarse ground is in the world only while none of its detailed
   ground is.
2. **A mountain's edge is as hard as any other** (section 13).
3. **The renderer finds the reach itself,** from the box around all that stands in its world table.
   Nobody tells it a number. The box is measured again only when something at its side comes or goes.
4. **A map without distant ground has none.** Such a map used to keep the last map's.
5. **They only cast.** The mountains are drawn as before, a flat backdrop, until step W.

### Where each part lives

| In the diagram | In the code |
|---|---|
| Distant mountains | `benilla-world/src/wdl.rs` (`WdlTile`) |
| Renderer feeder, the distant mountains | `benilla-world/src/world_feed.rs` (`feed_far_ground`) |
| World table | `world_table.rs`, and the box around it: `picker.rs` (`Table::extent`) |
| Slice keeper, the reach | `near_slices.rs` (`Extent`, `needs`, `covers`) |
| Picker, near map pass, near map, `sun_visibility` | unchanged |

## 13. Hard edges (approved 2026-12-23)

Shadows of the sun and moon break apart and flicker. The softening of section 9 causes it. This step
removes the softening and changes nothing else.

### Terms

| Symbol | Meaning |
|---|---|
| p | a point on a surface |
| L | the direction from p to the sun or moon |
| N | the normal used for shading at p |
| V | visibility: the share of the body's light that reaches p, from 0 to 1 |
| t | the width of one texel of the depth picture that is read, in yards |

The diffuse direct light at p is proportional to V × max(0, N · L). This step changes only V.

### The fault

Softening the edges made shadows flicker: V was an average over a disc whose size followed the average
distance d of everything between p and the body. When something moved, d jumped, and the shadow of a
near thing switched between a dark shape and a faint smear within a frame or two. With a fixed size, as
below, it stays whole (both seen in game, Loch Modan by night).

### The change

V is the average of 4 samples at 0.71 t from p, at right angles to each other. Each sample blends its 4
nearest texels by distance.

- From dark to lit, the edge of a shadow is about 2.4 to 2.8 t wide, by how it lies on the picture's
  grid, whatever casts it and however far away it is. That is measured across the light; on a surface
  the light meets at a slant the edge is longer.
- t depends on the slice, so an edge is narrowest close to the character and wider farther off.
- In the last 8 percent of a slice, V is blended with that of the next slice, as today.
- A point in the air is compared once, as today.

### Where it sits

```mermaid
flowchart LR
  subgraph Model["Model: what is true"]
    W["Ground, trees, buildings, characters<br/>unchanged"]
  end
  subgraph Controller["Controller: delivers"]
    F["Renderer feeder<br/>unchanged"]
  end
  subgraph Visual["View, Visual"]
    I["Rendering interface<br/>unchanged"]
    subgraph AD["Bevy adapter"]
      T["World table<br/>unchanged"]
      P["Near map pass<br/>CHANGED: draws the depth pictures,<br/>no longer builds their pyramids"]
      M["Near map<br/>CHANGED: 5 depth pictures,<br/>no pyramids"]
    end
    L["sun_visibility: the one question<br/>CHANGED: V from 4 samples<br/>at a fixed distance"]
    S["Surfaces, water, fog, light shafts<br/>unchanged: they ask as before"]
  end
  W --> F
  F --> I
  AD -- implements --> I
  T --> P
  P --> M
  M --> L
  S -- ask --> L
```

### How V is found at a point on a surface

```mermaid
flowchart TB
  A["A point p on a surface"] --> B{"Is N · L above 0?<br/>N: the normal used for shading"}
  B -- no --> D["No direct light.<br/>V is not asked"]
  B -- yes --> C["Take the finest slice that holds p.<br/>Its texel is t yards wide"]
  C --> E["Take 4 samples around p,<br/>each 0.71 t away"]
  E --> G["Each sample compares its 4 nearest texels:<br/>1 if the depth there is not nearer the body<br/>than the surface, 0 if it is.<br/>Blend the 4 by distance"]
  G --> R["V = the average of the 4 samples"]
```

### Rules

1. **Deleted in the same step:** the search for what stands in the way, the pyramid pass, the smaller
   levels of the depth pictures, and the choice of a coarser slice for a wide edge.
2. **The setting `sunShadows` changes only the size of the depth pictures.** Every level takes 4 samples.

### What it costs

| 1600 x 900, camera still, average of 3 runs taken in turn | Before | Hard edges |
|---|---|---|
| Ashenvale steps, day | 7.94 ms | 6.19 ms |
| Loch Modan, night | 8.78 ms | 6.73 ms |

### What this step does not do

- **Shadows do not soften with distance.** Real ones do. That is to come out of the light calculation
  itself, V = the share of lines from p to places all over the body's disc that arrive. Hard edges are
  the same rule with one line.
- **Dark ground triangles stay.** They come from the shape of the ground, not from the way V is found,
  and belong to the step that makes the ground finer.

### As built

| In the diagrams | In the code |
|---|---|
| Near map pass | `near_map.rs` (`NearMapPass`); `near_pyramid.wgsl` is gone |
| Near map | `near_map.rs` (`NearMap`): 5 kept and 5 shown pictures, one level each |
| `sun_visibility` | `scene.wgsl` (`near_visibility`, `near_lit`) |
| Is N · L above 0? | `scene.wgsl` (`faces_body`), asked by the shaders of the ground, models and scenery before they ask V. Water asks V for the ground below it, taken as level, which faces every body above the horizon |
| The finest slice that holds p | `scene.wgsl` (`near_visibility`) |
| 4 samples, the average | `shadow_hook.wgsl` (`near_seen`) |
| The 4 nearest texels, compared and blended | `shadow_hook.wgsl` (`near_four`) |

The edge test (`near_map/tests.rs`) checks on a graphics card, at every quality, that an edge is the
same whether what casts it stands 2 or 350 yards away, that it runs from dark to lit as the 4 samples
make it, and that a second thing 100 yards farther up the light does not change it.

# Bounced light (approved 2026-12-23)

It serves goal 5 (lighting that looks real) and goal 1: one calculation takes the place of three guesses.
Built, except the setting's new name and the message at the start for cards that cannot trace rays.

## Terms

| Symbol | Meaning |
|---|---|
| p | a point on a surface that the camera sees |
| q | the point where a ray from p lands |
| direct light | light that comes straight from the sun, the moon or a lamp. "Lamp" is every torch, fire, candle, lantern and spell light in the light table |
| E(p) | all other light that arrives at p: the sky's, and light that has bounced |
| c(q) | the average colour of the surface at q: the share of red, green and blue light it sends back, 0 to 1 |

The light p sends to the eye = direct light + E(p), each times p's own colour, by the one lighting law. This
step changes only E(p).

## What is wrong

E(p) is guessed today, from three numbers that nothing measures:

1. **The share of sky.** 1 outdoors, a fixed 0.15 on every surface marked "indoors". Measured with rays on the way
   into the Thunderbrew inn, the air gets 12 % of the sky 8 yards before the door, 1.4 % in the doorway, 0.3 % 3.4 yards
   in and 0.0 % from 6 yards on.
2. **The ground's bounce.** A fixed 0.2 of the sun's and moon's light from below, even where the ground lies in shade.
3. **The dark in corners.** Found from the picture's depth alone, within 3 yards. It also dims the ground's bounce,
   and counts the ground twice at the foot of a wall.

Torchlight does not bounce at all.

## The change

Rays leave p in all directions, more of them near the way p faces. E(p) is the average of what they bring back.

```mermaid
%%{init: {"flowchart": {"wrappingWidth": 340}}}%%
flowchart TD
  A["A ray leaves point p in direction d"] --> H{"Does it hit anything?"}
  H -- no --> SKY["It brings back the sky's light from d"]
  H -- "yes, the back of a surface" --> ZERO["It brings back nothing"]
  H -- "yes, the front, at point q" --> Q["Light arriving at q"]
  Q --> S1["Sun and moon:<br/>one ray toward the body that is up"]
  Q --> S2["Torches, fires, lamps:<br/>one lamp picked by chance, stronger ones more often;<br/>one ray toward it, past the lamp's own body"]
  Q --> S3["Light that has bounced before:<br/>read from the light grid"]
  S1 --> SUM["Add the three, times q's average colour:<br/>the light q sends back to p"]
  S2 --> SUM
  S3 --> SUM
  SKY --> E["E(p) = the average over all rays of p"]
  ZERO --> E
  SUM --> E
```

- **Torches bounce.** At q one lamp is picked by chance, in proportion to the light it would give there, and what
  it gives is divided by its chance. The average over many rays is then right for all lamps, for the price of one ray.
- **A lamp's own body does not block it,** as in its shadow today: lamp and body carry the same number.
- **Only the light table makes light.** A flame, lamp glass or lava that glows adds nothing by itself, since a lamp
  usually stands for it already, and it would count twice. Glowing surfaces get their own step.
- **More than one bounce:** the light grid holds the light passing places all around the camera, on screen or not.
  Its own rays read it too, so each round adds a bounce. Each place also holds how far it sees in each direction, so
  that a place behind a wall does not light this side of it.
- **Average colours** are worked out once, at loading, from the surface's own texture. The ground gets one for
  each chunk (33 yards), from the textures mixed on it.
- **The sky's light** is a quarter of the zone's ambient colour (changed 2026-12-23, after seeing it in the game). That
  one colour stood for all light that bounced as well, which the rays now add themselves. A quarter was chosen by eye:
  what clean air would scatter comes to 20 to 78 % of it at noon and almost nothing at sunrise, and in some zones has no
  blue. The zone keeps its own colour.

### Where it sits

```mermaid
%%{init: {"flowchart": {"wrappingWidth": 380}}}%%
flowchart TB
  subgraph Model["Model: what is true"]
    W["World<br/>ground, buildings, scenery, characters<br/>unchanged"]
    S["Sky<br/>sun, moon, sky light<br/>unchanged"]
    L["Lights in the world<br/>torches, fires, candles, lamps, spells<br/>unchanged"]
  end
  subgraph Controller["Controller: delivers"]
    F["Renderer feeder<br/>NEW: each surface's average colour,<br/>which things a lamp is part of"]
  end
  subgraph Visual["View, Visual"]
    IF{{"«interface» Renderer<br/>NEW: those facts in the records"}}
    AD["Bevy adapter<br/>NEW: finds the bounced light<br/>(next diagram)"]
    LAW["The one lighting law<br/>sun + moon + lamps + bounced light<br/>DELETED: the indoor 15 %,<br/>the made-up ground bounce"]
    AD -- implements --> IF
    AD -- bounced light --> LAW
  end
  W --> F
  S --> F
  L --> F
  F --> IF
```

### Inside the adapter

```mermaid
%%{init: {"flowchart": {"wrappingWidth": 380}}}%%
flowchart TD
  T[("World table<br/>NEW: average colour, what belongs to what")]
  RW[("Ray world<br/>NEW: every shape, ready for rays")]
  D["Eye depth pass<br/>also writes which way<br/>each surface looks"]
  G["Light grid pass<br/>NEW: rays from places in the air<br/>around the camera"]
  GRID[("Light grid<br/>NEW: the light passing each place,<br/>by direction, on screen or not")]
  B["Bounce pass<br/>NEW: rays from what the camera sees,<br/>1 pixel in 4"]
  SM["Smoothing pass<br/>NEW: over near pixels and past frames"]
  P[("Bounced light picture<br/>NEW: colour and main direction")]
  LAW["The one lighting law"]
  OLD["Sky visibility pass<br/>DELETED"]
  T --> RW
  RW --> G
  RW --> B
  D -- where --> B
  G --> GRID
  GRID -- light where a ray lands --> G
  GRID -- light where a ray lands --> B
  B --> SM --> P --> LAW
  GRID -- "for what is not in the eye depth" --> LAW
```

### One frame

```mermaid
sequenceDiagram
  participant F as Renderer feeder
  participant I as Rendering interface
  participant A as Bevy adapter
  participant G as Graphics card
  F->>I: what changed in the world, the camera, the light, every lamp
  I->>A: the same
  A->>G: ray world: place what moved, reshape nearby characters
  A->>G: eye depth, and which way each surface looks
  A->>G: light grid: a share of its places send new rays
  A->>G: bounce: rays from 1 pixel in 4
  A->>G: smooth over near pixels and past frames
  A->>G: draw the world
  G->>G: each surface: sun + moon + lamps + bounced light
```

### The records

```mermaid
classDiagram
  direction LR
  class Renderer {
    <<interface>>
    submit_light(FrameLight, LightTable)
    create_material(MaterialData)
    create_instance(InstanceData)
  }
  class MaterialData {
    average colour : NEW, share of light it sends back
    indoors : no longer read by any light
  }
  class InstanceData {
    belongs to : NEW, a number shared by one thing's parts, 0 none
  }
  class PointLight {
    belongs to : NEW, the thing it is part of, 0 none
  }
  class FrameLight {
    bounced light : NEW, what it may cost, 1 or 2
    sky visibility : DELETED
  }
  Renderer ..> MaterialData
  Renderer ..> InstanceData
  Renderer ..> FrameLight
  Renderer ..> PointLight : in the light table
  PointLight ..> InstanceData : same number, does not block it
```

## Decided

- **A card that can trace rays is needed,** through Vulkan: about RTX 20, RX 6000 or Arc and newer; no Macs. The game
  says so at the start. A second lighting for other cards would be two lighting systems.
- **Trees** stop bounced light in their still shape; their shadows in direct light go on swaying.
- **Characters** near the camera stop it in the pose they are drawn in, which keeps the soft dark under their feet.
- **Not screen-space radiance cascades** (chosen earlier): they do not see a lamp behind the camera, so a room would
  change as the view turns.
- **Cost:** at most 1.5 ms a frame more than today at Thunderbrew, Kharanos and the Loch, 1600 x 900, on an RTX 3070.

## What it does, place by place

| Where | What changes |
|---|---|
| Room with lamps | Their light reaches corners and shadows. In a closed room bounces multiply the lamps' total light by about 1 / (1 - c): 1.25 for c = 0.2, 1.4 for c = 0.3. The false 15 % goes, so by day it may still end darker than now. The trial shows it |
| Room without lamp or opening | Really dark, day and night. Painted windows let no daylight in |
| Doorway, looking in or out | Sky light fades over the first yards, with no line where "indoors" begins |
| Outdoors, sun | Sunlit ground and walls light the shade beside them; ground in shade no longer does so falsely |
| Outdoors, shade or overcast | Walls get what the ground really sends back in place of a fixed half of the sky's light: darker over dark ground, brighter over snow. Under trees it is darker, since leaves now block the sky |
| Night | The same law: fires light their surroundings further; far from them little changes |
| Storm | The blue veil in rooms stays until the storm step, and stands out more where walls get darker |

## Bad sides

- Bounced light follows a change (a door, a spell, a lamp) a little late.
- A place just uncovered shows grain for a moment; the smoothing hides it as frames add up.
- A surface with a strongly mixed texture, or ground that is half path, half grass, bounces one mixed colour.
- Water, smoke and spell effects do not take bounced light yet. Portraits have no world around them: they keep
  the plain sky light and lose the made-up bounce from below.
- Shade under trees is darker than today, until leaves let light through.
- The ability to trace rays is still marked experimental in the graphics library we use.

## The trial, before any engine code

The throwaway ray program gets colours, lamps, the light grid and smoothing, and must show:

1. **Thunderbrew by day and at night,** today beside the trial. Too dark is settled by how strong the lamps are, never by a
   new fill light.
2. **Its doorway,** in and out; **Kharanos** and **the Loch,** day and night.
3. **Time** for each pass, and memory.
4. **A turning, moving camera,** for grain and trails.

If it misses the look or the 1.5 ms, this design comes back for review.

## What the trial showed (2026-12-23)

- The passes take 1.5 to 1.7 ms; with the list of placed things and 30 characters, less today's corner shading, about +1.4 to
  +1.6 ms a frame.
- Average miss against a slow, exact calculation: 3 to 12 %, where today's lighting misses by 22 to 84 %.
- **The sky must stay a source.** Without its light the Loch is black at sunrise, when the moon has set and the sun is not yet
  up, and almost black under trees by day. Leaving it out saves no time: the same rays are sent.
- A bounce more adds nothing to build: the light grid already feeds itself, so light goes on bouncing. Without the sky one bounce
  gives 78 % of all bounced light in Thunderbrew, 75 % in Kharanos and 92 % at the Loch; this design gives 95, 98 and 94 %.

## Measured in the game (2026-12-23)

In Thunderbrew's common room (1600 x 900, RTX 3070) a frame takes about 2.3 ms more than before, over the 1.5 ms above.
Making it cheaper is open.

## How we check it

- A closed box with no lamp gets no light. With a hole, the share of sky matches the hole's true size.
- A closed white-furnace box (every wall c, light made evenly) comes out 1 / (1 - c) times as bright.
- One lamp in a box: the picking by chance gives the same light as asking every lamp.
- A lantern lights the room through its own body. A wall between two rooms lets nothing through.
- The calls add up: every casting object of the world table is in the ray world.

## What it deletes

`INDOOR_SKY_VIS`, `GROUND_BOUNCE`, `sky_visibility.rs` and `.wgsl`, `FrameLight.sky_visibility`, and the indoor
gate on relief. The "Ambient Occlusion" setting becomes "Bounced Light", which sets what it may cost. The indoor
mark is then read only by wet surfaces.

## Later

Dark places get a light that comes from the player's character. It is one more lamp in the light table, so it
bounces and casts shadows like any other, and it belongs to the character, whose own body does not block it. When it
comes on and how strong it is are for that step. It is not built here.

**Leaves let light through.** A leaf passes on part of the light that lands on its far side, in the leaf's own colour: sun
and moon light straight, and bounced light too. It needs a new number for each leaf material, the share it lets
through; the alpha channel of today's textures only cuts out the leaf's shape. It puts real light under trees, by day. It is its own step, with its own diagram.

The storm step can ask the light grid how much light reaches a point in the air. It is not built here.

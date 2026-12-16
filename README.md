# modernclient

**A modern client for World of Warcraft 1.12, and the proving ground for an engine of our own.**
By blackmesa_RD_1.

modernclient plays the full game on the [OctoWoW](https://octowow.st) server. Above everything else
we are crafting **well-engineered software**: work that comes with us to new projects, above all a
rendering engine of our own. This client is the real, demanding program we build it against. Our
goals, in order, are in [docs/architecture/goals.md](docs/architecture/goals.md).

- **A clean engine underneath.** The game, its rules and its rendering are separated by clear
  interfaces. Each interface is the **specification** for what comes after it: the rendering
  interface, built now on the Rust and Bevy we have, is what our own C++ engine will be built toward.
  The UI follows the same way.
- **Realistic, modern lighting**: every light real-time and physically based, real shadows,
  nothing baked. The goal is "Path of Exile or better", with every piece built so that ray tracing
  can replace it later.
- **Moddable throughout.** New models and materials go through the same generic path as the game's
  own, and mods get a safe way in.

It started as a fork of [benilla](https://github.com/samwhosung/benilla), a from-scratch 1.12.1
client in Rust and [Bevy](https://bevy.org), by way of its OctoWoW forks (see
[Credits](#credits)). We owe that work a great deal, but we no longer aim for faithfulness to the
1.12 look: this is a place to get creative.

> **Status: in active development.** We are putting the rendering behind its interface first; the
> lighting work resumes on top of it. See [Where we are](#where-we-are).

## Where we are going

### Light that behaves like light
- **One lighting law for every surface,** indoors and out. Indoors is darker only because light
  cannot get in, never because a separate indoor path or setting applies.
- **Nothing baked.** Walls block light through real shadows; bounced light will come from real-time
  global illumination, not painted-in vertex colours or planted "daylight" lights.
- **Physically based shading** in linear light: diffuse and specular (GGX) from every light, HDR,
  a filmic tone curve (AgX), normal maps and parallax.
- **Ray-tracing ready:** one light table, one visibility function and one indirect-light input, so
  each can later be swapped for its ray-traced version without touching the rest.

### An engine, not a patch
The client is organised as **Model, Controller and View**:
- the **Model** holds every ground truth and the rules that change it (the world and its physics,
  the camera, the UI's state) and decides what is seen and heard each frame;
- the **Controller** does the work (input, the server connection, streaming, UI scripts) and
  delivers what the Model decides;
- the **View** (visual and audio) is reached only through interfaces, with an adapter behind them
  for each engine: Bevy's renderer today, our own C++ engine later. This is the Adapter pattern:
  each adapter implements the interface and translates the plain records it is handed into its own
  engine, so adding an engine means writing one adapter.

The interfaces are our specifications. Today's implementations (Bevy, FrameXML) prove that the
whole client can run through them; our own engine is then built to them, and passes the same
contract tests.

The full design, with diagrams, is in
[docs/architecture/renderer-interface.md](docs/architecture/renderer-interface.md). Every design
starts as a diagram in [docs/architecture](docs/architecture/), and a change to a subsystem's
structure updates its diagram in the same commit.

### Moddable from the start
- The renderer takes generic meshes, textures and materials; WoW's file formats are just loaders,
  and room is kept for modern formats such as glTF.
- Mod folders layer over the game's own files, as the normal and depth maps already do.
- Mods read the game's state and act through commands, never by reaching inside it.

## Where we are

**Done**
- Normal maps and parallax occlusion mapping (with self-shadowing) on terrain, buildings and
  props, from normal and depth maps generated for every world texture.
- The modern light model: linear light, GGX specular, HDR bloom, the AgX tone curve.
- Every light lit per pixel with inverse-square falloff, with no nearest-lights pick.
- Real-time shadows from lights: up to 128 lights share a shadow atlas, each sized by how much of
  the screen it covers.
- One lighting law indoors and out: the baked interior lighting, room light gates and planted
  daylight fixtures are gone.
- The old fakes removed: blob shadows under characters, baked terrain shadows, and the switches
  that brought back the 1.12 look.
- The renderer-interface design (Model, Controller, View) accepted.
- A build check that fails when a crate depends the wrong way across the rendering interface.

**Not done yet.** Our first steps on the new design (the renderer's records, one shared scene
module, general material records, and one sun and moon) were built around the rendering interface
instead of through it. Built that way they do not count as done; their content is kept and moved
behind the interface.

**Next**, each step designed first and checked in game before the next one starts (the plan:
[docs/architecture/restructure-plan.md](docs/architecture/restructure-plan.md)):
1. **The rendering interface** and the **Bevy adapter** behind it, with contract tests.
2. **Every rendering subsystem through the interface**, one at a time: scenery, models, terrain,
   shadows, water, sky, effects, post-processing, other views and the UI overlay. Each adds its
   part of the specification.
3. **Lighting resumes** inside the adapter: our own GPU sun shadows (L3, L4), a fully linear HDR
   frame (H), a physical atmosphere and water (W), and real-time global illumination (C).

After that: the UI behind its own interface, material maps (metal and roughness), reflections,
higher-resolution textures, and our own C++ engine, built to the rendering interface.

Still from the old client, until the step that replaces it: the sun shadows (L3), the gamma-space
frame (H), the sky, fog and water (W), and a fixed amount of sky light indoors (C).

## Playing it

On Linux or macOS (Windows is not supported yet), with an English 1.12.1 client (build 5875) for
the game data:

```sh
git clone https://github.com/wizard-dwarf-dragon/clinet_clone.git benilla-octo
cd benilla-octo
./install.sh
```

The script installs what is missing, asks where your game folder is, and builds the client. The
first start connects to OctoWoW and picks graphics settings for your graphics card; change them
any time under **Options**. [`SETUP.md`](SETUP.md) has the details, including where the normal
and depth maps go.

modernclient reads the game's data from your own install and ships **no Blizzard content**.

## Addon support

The extensions OctoWoW's addons expect are built into the client, so addons that depend on them
run with nothing extra to install:

- **SuperWoW:** its functions and events, the extra unit ids, mouseover casting and its settings.
- **nampower:** the spell queue, all 63 functions of nampower 4.6.1, its events and its settings.
- **UnitXP_SP3:** line of sight, distances, "behind" checks, target cycling and timers.
- **ClassicAPI:** the later clients' API brought back to 1.12 (the `C_` namespaces, Lua 5.1
  syntax, later-client XML and templates).
- **VanillaHelpers:** custom minimap blips for units.

Addons tested include pfUI, pfQuest, BigWigs, Decursive, WIM, SuperCleveRoidMacros, SuperMacro,
MikScrollingBattleText, ShaguDPS, TWThreat, QuickHeal, DoiteAuras, LoseControl, Atlas, Advanced
Trade Skill Window 2, BetterCharacterStats, TrinketMenu, SortBags, FishingBuddy, unitscan, the
SoftSpoken and AI VoiceOver quest voices, and HCDeaths, HCWarn and HCQuest. The function-by-function
record is in [`docs/ADDON_COMPAT.md`](docs/ADDON_COMPAT.md).

## How we work

- **Design first.** A new system starts as a diagram and a plain-English description, agreed before
  any code is written. The diagrams are the architecture: a step is done only when the code matches
  them.
- **Architecture first.** New work reaches an engine only through its interface. If the interface
  or its adapter is missing, it is built first.
- **Replace, don't stack.** When a modern system arrives, the old one it replaces is deleted in the
  same step, so nothing old keeps drawing behind the new.
- **Judged in game.** Every step is built, looked at in game against the previous build, and
  measured for its cost before the next one starts.
- **No hacks.** If something looks wrong, we fix the cause, not the symptom.

Issues and pull requests are welcome. Documents inherited from upstream, including its developer
instructions for the test probes, are kept in [`docs/upstream/`](docs/upstream/); they describe
upstream's goals, not ours.

## Credits

- **[benilla](https://github.com/samwhosung/benilla)** by samwhosung: the from-scratch 1.12.1 client
  this all stands on (formats, networking, the FrameXML/Lua interface engine, the world).
- **The OctoWoW forks** by grom and pkuzic: OctoWoW support, the built-in addon extensions, and the
  graphics work we started from.
- **Improved Water**, ported from deepthought84's
  [benilla-watershader](https://github.com/deepthought84/benilla-watershader).
- **[WarcraftXL](https://github.com/WarcraftXL)** by iThorgrim: code and techniques credited file by
  file in [`THIRD-PARTY.md`](THIRD-PARTY.md).
- **[DeepBump](https://github.com/HugoTini/DeepBump)** by Hugo Tini: used offline to generate the
  normal and depth maps (a separate tool, not part of this repository).
- Early file-format guidance came from the [wowemulation-dev](https://github.com/wowemulation-dev)
  community and [warcraft-rs](https://github.com/wowemulation-dev/warcraft-rs).

## Legal

modernclient is an independent fan project, not affiliated with or endorsed by Blizzard
Entertainment. It ships no Blizzard content: no art, models, sounds, maps, MPQ contents or
FrameXML. You provide your own legally obtained 1.12.1 client. World of Warcraft is a trademark of
Blizzard Entertainment, Inc.

Our own code is licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option,
as upstream benilla is. The vendored components under `third_party/` (the kira audio engine, a Lua
5.1 patched to the 1.12 client's dialect, and the mlua FFI layer) keep their own licences,
alongside each. Ported code is credited in [`THIRD-PARTY.md`](THIRD-PARTY.md).

# Client packages, the View, and the folder layout (design)

Status: **Draft for review, 2026-12-14.** Builds on the accepted
[renderer interface design](renderer-interface.md), which covers the Visual half of the View in
detail. Every diagram is Mermaid (GitHub draws it). No Rust in this file on purpose.

## In one paragraph

The client is three packages. The **Model** holds every ground truth and the rules that change it,
and decides each frame **what is seen and what is heard**. The **Controller** does the work and
delivers what the Model decides. The **View** has two halves, **Visual** and **Audio**, and each is
reached only through its own interface, with an adapter behind it for each engine. The two halves
mirror each other: the Model builds a *scene snapshot* for Visual and a *sound snapshot* for Audio,
both in its own terms; a thin Controller *feeder* for each translates the snapshot into handles and
delivers it. The code's folders are named after these packages, so the design can be seen in the
file tree.

## 1. The packages

```mermaid
flowchart TB
    subgraph Controller["«package» Controller — does the work, no ground truth"]
        INPUT[Input]
        NET[Network<br/>secrets sealed here]
        CAM[Camera control]
        STREAM[World streaming]
        UIRUN[UI script runner]
        RFEED[Renderer feeder]
        AFEED[Audio feeder]
    end
    subgraph Model["«package» Model — every ground truth and its rules"]
        WORLD[(World + physics)]
        CAMS[(Camera)]
        UIS[(UI state)]
        SCENE[Scene snapshot<br/>what is seen]
        SOUND[Sound snapshot<br/>what is heard]
    end
    subgraph View["«package» View"]
        subgraph Visual["Visual"]
            RIF{{"«interface» Renderer"}}
            RAD[Renderer adapters<br/>Bevy today, ours next, C++ later]
        end
        subgraph Audio["Audio"]
            AIF{{"«interface» Audio"}}
            AAD[Audio adapters<br/>kira mixer today]
        end
    end
    Content[(Content loaders)]
    INPUT --> Model
    NET --> WORLD
    CAM --> CAMS
    UIRUN --> UIS
    STREAM --> Content
    Content -- collision shapes --> WORLD
    Content -- meshes, textures, materials --> RFEED
    Content -- sound files --> AFEED
    RFEED -- asks --> SCENE
    SCENE -- snapshot --> RFEED
    AFEED -- asks --> SOUND
    SOUND -- snapshot --> AFEED
    RFEED --> RIF
    AFEED --> AIF
    RIF -- implemented by --> RAD
    AIF -- implemented by --> AAD
```

**Plain English.**
- **Model** decides; **Controller** delivers; **View** presents. Nothing in the View changes the
  Model; each interface returns results the Controller reads (FrameResults for Visual,
  AudioResults for Audio).
- **Visual and Audio are separate halves of the View,** each behind its own interface. A visual
  engine and an audio engine can be swapped independently.
- **Content loaders** are shared: they give the World its collision shapes, the renderer feeder its
  meshes and textures, and the audio feeder its sound files.

## 2. Audio

### What the Model decides
The **sound snapshot** is the Model's answer to "what is heard this frame?", in its own terms
(game ids and sound asset names, no handles):

- **Ongoing sounds:** music, zone ambience, weather, water, loops on objects (a forge, a fire),
  each with its game id, asset, position, volume and whether it loops; new, changed and gone since
  the last frame, exactly as the scene snapshot reports objects.
- **This frame's cues:** one-shot sounds the game's rules decided on this frame: a footstep, a loot
  pickup, an NPC greeting, a spell impact, a UI click. Each has an asset, a position (or "on the
  listener" for UI sounds) and a volume.
- **The listener:** where the ears are (from the Model's camera).
- **The environment:** the reverb of the place (zone, interior, cave) and whether the listener is
  underwater.

The rules that decide these (which footstep sound fits the ground, when an NPC greets, which music
plays in a zone) are **game rules**, so they are Model rules.

### The interface

```mermaid
classDiagram
    direction TB
    class Audio {
        <<interface>>
        create_sound(SoundData) SoundHandle
        release_sound(SoundHandle)
        start_voice(VoiceData) VoiceHandle
        update_voice(VoiceHandle, VoiceChange)
        stop_voice(VoiceHandle, fade)
        play_cue(CueData)
        set_listener(position, orientation)
        set_environment(Environment)
        results() AudioResults
    }
    class SoundData {
        encoded file, or a stream source
    }
    class VoiceData {
        owner : the game's id
        sound : SoundHandle
        position, or on the listener
        volume, pitch, looping
        bus : music, ambience, effects, UI, voice
    }
    class VoiceChange {
        changed : a bit mask
        position, volume, pitch
    }
    class CueData {
        sound : SoundHandle
        position, or on the listener
        volume, bus
    }
    class Environment {
        reverb : the place's preset
        underwater
    }
    class AudioResults {
        status : ok, or device lost
        finished : owner ids of voices that ended
        timings, levels
    }
    Audio ..> VoiceData : start_voice
    Audio ..> VoiceChange : update_voice
    Audio ..> CueData : play_cue
    Audio ..> Environment : set_environment
    Audio ..> AudioResults : results returns a copy
```

**Plain English.**
- It follows every rule of the renderer interface: handles with a generation stamp, typed release
  calls, data copied on the call, errors returned and never thrown, one calling thread, a
  C-compatible boundary, results kept by the adapter and returned as a copy.
- **Voices** are the ongoing sounds: started once, then only changes sent, then stopped (with a
  fade). **Cues** are fire-and-forget one-shots. Both carry a **bus** (music, ambience, effects, UI,
  voice), which is where the player's volume sliders apply.
- **Audio has its own real-time thread.** The sound card needs samples every few milliseconds,
  whatever the frame rate. The interface is called once per frame from the frame loop; the engine
  keeps mixing on its own thread in between. That is the engine's business and invisible to the
  game side, as the render thread is for Visual.
- **AudioResults** tells the Controller which voices have finished (a one-time sound effect that
  ended, a music track that ran out) so the Model can decide what comes next, and reports a lost
  audio device. As with the GPU, recovery is: register everything again from the Model.

### One frame, for Audio

```mermaid
sequenceDiagram
    participant C as «package» Controller
    participant M as «package» Model
    participant I as «interface» Audio
    participant A as Audio adapter
    C->>M: 1. build this frame's sound snapshot (audio feeder asks)
    M->>M: the sound rules decide what is heard (reads only)
    M-->>C: snapshot: voices new, changed, gone; cues; listener; environment
    C->>I: 2. create_sound for new assets; start, update, stop voices; play cues
    C->>I: 3. set_listener, set_environment
    I->>A: 4. the same calls, implemented by the chosen adapter
    A->>A: 5. the mixer thread plays them, continuously
    C->>I: 6. results()
    I->>A: results(), implemented by the adapter
    A-->>I: a copy of its latest AudioResults
    I-->>C: the copy (finished voices, device status)
    C->>M: 7. hand over what finished
```

### Where audio is today
- All of it lives in one folder, `benilla-app/src/sound` (about 37 files, 15,600 lines). It uses
  the **kira** mixing library with our own output backend; Bevy's audio is not used. In effect it
  is already a small audio engine: the future kira adapter.
- About **40 game files outside that folder** use it, mostly by sending "play this sound now"
  messages (`MessageSounds`, `EmoteSounds`, `LootPickupSound`, `NpcGreetingRequest`, `GlueSound`).
  Under the design these become **cues decided by Model rules** and listed in the sound snapshot;
  game code stops talking to the audio code directly.
- Inside the folder, two kinds of code are mixed:
  - **decisions** (`footsteps`, `spell`, `combat`, `greeting`, `zone`, `weather`, `water`,
    `emote`, `mount`, ...): which sound plays when. These move to the Model's sound rules.
  - **playback** (`mixer`, `reverb`, `limiter`, `meter`, `output/`, `http_stream`,
    `emitter_pool`): how sound reaches the speakers. This becomes the kira adapter behind the
    Audio interface.

## 3. The folder layout

Every crate lives in a folder named after its package, so the design is visible in the file tree.

```
crates/
  model/            the World, Camera and UI state, the snapshot rules
  controller/       input, network, camera control, streaming, UI script runner, feeders
  view/
    visual/         the Renderer interface (benilla-render), engines and their adapters
    audio/          the Audio interface, engines and their adapters
  content/          loaders shared by Model and View: game file formats, later glTF
  tools/            developer tools that are not part of the client
  app/              the launcher and other programs that assemble the client
```

| Crate today | Package folder | Why |
|---|---|---|
| `benilla-mpq`, `benilla-blp`, `benilla-dbc`, `benilla-adt`, `benilla-wdt`, `benilla-wmo`, `benilla-m2`, `benilla-bytes`, `benilla-formats` | `content/` | File formats: read by both the Model (collision) and the View (meshes, textures, sounds) |
| `benilla-protocol`, `benilla-srp` | `controller/` | The server's message formats and login cryptography; used only by the Network class, which keeps the secrets sealed |
| `benilla-render` (created in M) | `view/visual/` | The Renderer interface and its records |
| `benilla-water` | `view/visual/` | Water rendering and its wave simulation |
| `benilla-depthgen`, `benilla-visual` | `tools/` | Map generation and image comparison for development |
| `benilla`, `benilla-buildstamp`, `benilla-worldview` | `app/` | The launcher, the build stamp, and the world viewer (the engine with no game attached) |
| `benilla-app`, `benilla-world`, `benilla-ui`, `benilla-assets` | **stay in `crates/` until split** | Each mixes packages today (see below) |

**The mixed crates.** `benilla-app` (691 files, about 436,000 lines), `benilla-world`,
`benilla-ui` (the FrameXML engine: UI state and the script runner together) and `benilla-assets`
(loaders and shaders together) mix packages. Each first sorts its own files into `model/`,
`controller/` and `view/` folders *inside* itself: a cheap step that makes the later split into
separate crates a matter of moving folders. They leave `crates/` as they are split, so whatever
still sits at the top of `crates/` is, by its position, work not yet done.

**Build note.** The workspace lists its members by folder (for example `crates/content/*`) instead
of one `crates/*` pattern, and the paths between crates follow the move. Git keeps each file's
history across the move.

## 4. Order (proposed)

1. **From M on, new code goes in its package folder.** `benilla-render` is born in `view/visual/`.
2. **Move the clean crates** into `content/`, `controller/`, `view/visual/`, `tools/` and `app/`:
   a mechanical change with no behaviour change, done with M or just before it.
3. **Appearance** (fade, tint, highlight), the first Model–View cleanup, right after M (already
   decided).
4. **Audio**, as its own step after Appearance: the Audio interface, the kira adapter, the sound
   snapshot, and the 40 outside callers moved to cues.
5. **The mixed crates** are sorted and split gradually, area by area, alongside the lighting plan.

## 5. Modding check

- A mod adds sounds: a loader reads its file into SoundData; the interface does not care where it
  came from. **Yes.**
- A mod plays sounds: through commands (a UI script asks), decided by Model rules, never by calling
  the audio code. **Yes.**
- A mod replaces music or ambience: data for the Model's sound rules. **Yes, later.**
- A mod finds its way around the code: the folders say which package each part belongs to.
  **Yes.**

## 6. Open points

None at the time of writing. The folder homes for content loaders, the protocol, tools and the
launcher were agreed on 2026-12-14.

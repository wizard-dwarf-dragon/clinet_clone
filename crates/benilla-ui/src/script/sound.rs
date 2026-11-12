//! The sound bindings: `PlaySound`, `PlaySoundFile`, `PlayMusic` and `StopMusic` each queue a
//! plain request for the app to drain, since the engine does not touch the app's mixer.
//!
//! `PlaySound` takes a kit name, as the reference's binding does (`0x4586d0` reaches only
//! `PlaySoundByName`, `0x458030`), and answers nothing for one, as the reference does. It also
//! takes a numeric kit id, which 1.12's binding does not (the client plays a kit id internally
//! through `0x458850`); that form and `PlaySoundFile` answer `willPlay, soundHandle`.
//!
//! **Handles.** A handle is minted when the play is queued, because the caller reads it on the
//! same line, and the app binds it to the voice it opens when it drains the queue. The VM holds
//! a handle as live from the mint until the app reports the voice gone
//! ([`UiScript::retain_sound_handles`]), so `willPlay` is what the VM can know by itself: the
//! kit id exists and the file is not muted. A play the mixer then refuses (the voice
//! ceiling, a duplicate) reads as a handle that ends on the next frame.
//!
//! The music pair drives its own slot: the reference gives Lua a stream of its own (`[0xb06ccc]`,
//! opened in `0x460450` at `0x4604a7`) beside the zone track's (`[0xb06cc4]`), one of the client's
//! two endlessly looping streams (`0x7a5592`). `StopMusic` (`0x458770`) is `0x460450` with a null
//! name, so a [`MusicRequest`] is the argument, not the verb. Neither answers anything.

use mlua::{Lua, Value};

use super::Model;

/// The volume slider a script-started sound rides: the `channel` argument of `PlaySoundFile` and
/// `C_Sound.PlaySound`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundChannel {
    #[default]
    Sfx,
    Music,
    Ambience,
    /// The master volume alone.
    Master,
}

impl SoundChannel {
    /// The channel a Lua argument names, ignoring case; anything else is the effects slider.
    pub(crate) fn from_arg(v: Option<&Value>) -> Self {
        let Some(Value::String(s)) = v else {
            return Self::Sfx;
        };
        match s.to_str().map(|s| s.to_ascii_lowercase()).as_deref() {
            Ok("music") => Self::Music,
            Ok("ambience") => Self::Ambience,
            Ok("master") => Self::Master,
            _ => Self::Sfx,
        }
    }
}

/// What the VM keeps per live sound handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SoundVoice {
    /// Fire `SOUNDKIT_FINISHED` when the handle ends.
    pub(crate) finish_event: bool,
    /// The volume the voice plays at, kit volume and override together; the override alone until
    /// the app has opened the voice.
    pub(crate) volume: f32,
}

/// One queued sound for the app's kit player.
#[derive(Clone, Debug, PartialEq)]
pub enum SoundRequest {
    /// `PlaySound(id)` and `C_Sound.PlaySound`: a `SoundEntries` kit id under a handle.
    Kit {
        id: u32,
        handle: u32,
        channel: SoundChannel,
        /// Play nothing while this kit is already sounding.
        no_duplicates: bool,
        /// `volumeOverride`, a multiplier on the kit's own volume.
        volume: Option<f32>,
    },
    /// `PlaySound("name")`: a kit name, the 1.12 form.
    KitName(String),
    /// `PlaySoundFile("path")`: a file path, no kit, and the addon whose file called it
    /// ([`super::calling_addon`]) so that [`Self::CutEffects`] can tell one addon's audio from
    /// another's.
    File {
        path: String,
        owner: Option<String>,
        handle: u32,
        channel: SoundChannel,
    },
    /// `StopSound(handle, fadeoutMs)`: stop the voice a handle is bound to.
    Stop { handle: u32, fade_ms: u32 },
    /// `C_Sound.PlayItemSound`: an item's handling noise, `gesture` 0 pickup, 1 put-down, 2 use,
    /// 3 close.
    ItemSound { item_id: u32, gesture: u8 },
    /// `C_Sound.PlayVocalErrorSound`: the player's spoken line for an error, by its index.
    VocalError(u8),
    /// The enabling edge of `MasterSoundEffects` (and its two later-era spellings): stop every
    /// playing effect, the reference's `0x457500` -> `0x7a6570` -> `0x7a67a0`.
    ///
    /// **Why it is a queued request and not just the `CvarChanged` observer's job.** The pair
    /// `SetCVar("MasterSoundEffects", 0)` then `..., 1)` is the only way a 1.12 addon can stop a
    /// sound that is already playing, and every voice-over addon spends it and then calls
    /// `PlaySoundFile` for the line it is about to read. The reference stops *inside* the second
    /// write, so the cut lands between the two calls. The observer cannot: it fires at a command
    /// flush after the Lua pass, by which time the drain has already started the new clip, and a
    /// cut there kills the very thing the toggle was spent to make room for. Riding this queue
    /// puts the cut and the play in one stream, in the order the addon wrote them.
    ///
    /// `owner` is the addon whose file wrote the toggle. **Deviation, and a deliberate one.** The
    /// reference's stop is indiscriminate: `0x7a67a0` walks the live instance list and stops
    /// every node in it, whoever started them. That is fine while one addon at a time uses the
    /// toggle, and this install has two who use it for opposite ends:
    ///
    /// - SoftSpoken spends it to stop **its own** clip before replaying it, and to duck the
    ///   game's own NPC bark while it reads.
    /// - unitscan spends it to free a channel so its horn is certain to play
    ///   (`unitscan.lua:55-59`: the pair, then `PlaySoundFile`).
    ///
    /// With the reference's rule, unitscan's horn cuts whatever SoftSpoken is in the middle of
    /// reading. grom, 2026-11-08: *"unitscan sound will interupt softspoken reading something,
    /// this is really annoying, I still want the unitscan sound but for softspoken to not be
    /// silenced."* Nothing in the toggle itself separates the two uses, so the caller does: a cut
    /// still stops every kit-played bark, and among `PlaySoundFile` audio it stops only the
    /// calling addon's own. An addon stopping its own clip is unaffected; an addon stopping
    /// somebody else's never has a reason to.
    CutEffects { owner: Option<String> },
}

/// One queued `PlayMusic` or `StopMusic`, for the app's Lua music slot.
#[derive(Clone, Debug, PartialEq)]
pub enum MusicRequest {
    /// `PlayMusic("path")`: start the caller's looping stream.
    Play(String),
    /// `StopMusic()`: `0x460450` with no name.
    Stop,
}

impl super::UiScript {
    /// Queue a kit play from the app side, for the UI sounds the client fires from C++
    /// (`QUESTCOMPLETED` on the turn-in) that no Lua handler or message row owns.
    pub fn queue_sound_kit(&mut self, name: &str) {
        self.model_mut()
            .sound_queue
            .push(SoundRequest::KitName(name.to_string()));
    }

    /// Drain the queued sounds; the app plays each in 2D, as UI sounds have no world position.
    pub fn take_sounds(&mut self) -> Vec<SoundRequest> {
        std::mem::take(&mut self.model_mut().sound_queue)
    }

    /// Push `SoundEntries.dbc` as kit id to its variation paths, so a numeric play can say
    /// whether its kit exists and has a file that is not muted. Until pushed, every id is taken
    /// to be playable.
    pub fn set_sound_kits(&mut self, kits: impl IntoIterator<Item = (u32, Vec<String>)>) {
        let kits = kits
            .into_iter()
            .map(|(id, files)| (id, files.iter().map(|f| mute_key(f)).collect()))
            .collect();
        self.model_mut().sound_kits = Some(kits);
    }

    /// Whether any handle is live; the app skips its liveness walk when none is.
    pub fn has_sound_handles(&self) -> bool {
        !self.model_ref().sound_handles.is_empty()
    }

    /// The app's verdict on every live handle: `alive` answers the volume the handle's voice is
    /// playing at, or `None` when no voice carries it. A handle with no voice ends here, and
    /// queues `SOUNDKIT_FINISHED` when its play asked for one.
    pub fn retain_sound_handles(&mut self, mut alive: impl FnMut(u32) -> Option<f32>) {
        let mut model = self.model_mut();
        let mut ended = Vec::new();
        model
            .sound_handles
            .retain(|&handle, voice| match alive(handle) {
                Some(volume) => {
                    voice.volume = volume;
                    true
                }
                None => {
                    if voice.finish_event {
                        ended.push(handle);
                    }
                    false
                }
            });
        ended.sort_unstable();
        for handle in ended {
            model.pending_events.push((
                "SOUNDKIT_FINISHED".to_string(),
                vec![super::ScriptValue::Number(f64::from(handle))],
            ));
        }
    }

    /// The muted file set when it has changed since the last call, each path lower-cased with
    /// backslashes ([`mute_key`]); the app's file gate keeps the copy.
    pub fn take_muted_sound_files(&mut self) -> Option<Vec<String>> {
        let mut model = self.model_mut();
        if !std::mem::take(&mut model.sound_muted_dirty) {
            return None;
        }
        Some(model.sound_muted.iter().cloned().collect())
    }

    /// Record files the mixer has just opened, oldest first, for `C_Sound.GetRecentSoundFiles`:
    /// the last [`RECENT_SOUND_FILES`] distinct paths, a repeat moving to the front.
    pub fn note_sound_files(&mut self, paths: impl IntoIterator<Item = String>) {
        let now_ms = self.now() * 1000.0;
        let mut model = self.model_mut();
        for path in paths {
            let key = mute_key(&path);
            model.sound_recent.retain(|(p, _)| mute_key(p) != key);
            model.sound_recent.push_front((path, now_ms));
            model.sound_recent.truncate(RECENT_SOUND_FILES);
        }
    }

    /// Drain the music intents in call order: a play and a stop in one frame are a track or
    /// silence by their order.
    pub fn take_music(&mut self) -> Vec<MusicRequest> {
        std::mem::take(&mut self.model_mut().music_queue)
    }
}

/// How many distinct files `C_Sound.GetRecentSoundFiles` remembers.
pub(crate) const RECENT_SOUND_FILES: usize = 64;

/// A sound file path as the mute set keys it: lower-cased, forward slashes read as backslashes.
pub fn mute_key(path: &str) -> String {
    path.to_ascii_lowercase().replace('/', "\\")
}

/// Mint a handle and hold it live. Handles count up from 1 and are not reused within a session.
pub(crate) fn mint_handle(model: &mut Model, finish_event: bool, volume: f32) -> u32 {
    model.sound_handle_next = model.sound_handle_next.wrapping_add(1).max(1);
    let handle = model.sound_handle_next;
    model.sound_handles.insert(
        handle,
        SoundVoice {
            finish_event,
            volume,
        },
    );
    handle
}

/// Queue a kit play by id under a fresh handle, or refuse it: the answer is `willPlay` and the
/// handle. Refused: an id the pushed catalog does not hold, and a kit whose every file is muted
/// (a kit with no file among them).
pub(crate) fn queue_kit(
    model: &mut Model,
    id: u32,
    channel: SoundChannel,
    no_duplicates: bool,
    volume: Option<f32>,
    finish_event: bool,
) -> Option<u32> {
    if let Some(kits) = &model.sound_kits {
        let files = kits.get(&id)?;
        if files.iter().all(|f| model.sound_muted.contains(f)) {
            return None;
        }
    }
    let handle = mint_handle(model, finish_event, volume.unwrap_or(1.0));
    model.sound_queue.push(SoundRequest::Kit {
        id,
        handle,
        channel,
        no_duplicates,
        volume,
    });
    Some(handle)
}

/// `willPlay, soundHandle` for a play that was queued under `handle`, or `false, nil`.
pub(crate) fn play_answer(handle: Option<u32>) -> (bool, Value) {
    match handle {
        Some(h) => (true, Value::Integer(i64::from(h))),
        None => (false, Value::Nil),
    }
}

/// Register the sound and music globals.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.globals().set(
        "PlaySoundFile",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let Some(Value::String(s)) = args.front() else {
                return Err(mlua::Error::runtime("Usage: PlaySoundFile(\"filePath\")"));
            };
            let path = s.to_str()?.to_owned();
            let channel = SoundChannel::from_arg(args.get(1));
            // Before the app-data borrow: the stack walk re-enters Lua.
            let owner = super::calling_addon(lua);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // A muted file cannot start. A path that names no file is not known here: it
            // answers a handle that ends when the app finds nothing to open.
            if model.sound_muted.contains(&mute_key(&path)) {
                return Ok(play_answer(None));
            }
            let handle = mint_handle(&mut model, false, 1.0);
            model.sound_queue.push(SoundRequest::File {
                path,
                owner,
                handle,
                channel,
            });
            drop(model);
            Ok(play_answer(Some(handle)))
        })?,
    )?;
    lua.globals().set(
        "PlaySound",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let id = match args.front() {
                Some(Value::Integer(i)) if *i >= 0 => u32::try_from(*i).ok(),
                Some(Value::Number(n)) if *n >= 0.0 && *n <= f64::from(u32::MAX) => Some(*n as u32),
                Some(Value::String(s)) => {
                    let name = s.to_str()?.to_owned();
                    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                    // During the UI load a by-name play is dropped before any other gate
                    // (`0x458046`, `0x45804d`); the id entry (`0x457fb0`) has no such gate.
                    if model.sound_suppression == 0 {
                        model.sound_queue.push(SoundRequest::KitName(name));
                    }
                    return Ok(mlua::MultiValue::new());
                }
                _ => None,
            };
            let Some(id) = id else {
                // A bad argument raises a usage error, as the reference's does.
                return Err(mlua::Error::runtime(
                    "Usage: PlaySound(soundKitID or \"KitName\")",
                ));
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let handle = queue_kit(&mut model, id, SoundChannel::Sfx, false, None, false);
            drop(model);
            let (will_play, handle) = play_answer(handle);
            Ok(mlua::MultiValue::from_vec(vec![
                Value::Boolean(will_play),
                handle,
            ]))
        })?,
    )?;
    lua.globals().set(
        "PlayMusic",
        lua.create_function(|lua, args: mlua::MultiValue| {
            // `0x458720`: `lua_isstring` (`0x6f3510`), then `lua_tostring` (`0x6f3690`), so a
            // number becomes a file name and anything else raises this literal (`0x835f7c`,
            // `0x458758`); the path goes to the file layer verbatim.
            let path = super::binding_abi::string_arg(
                lua,
                args.front().cloned().unwrap_or(Value::Nil),
                "Usage: PlayMusic(\"music\")",
            )?;
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .music_queue
                .push(MusicRequest::Play(path));
            Ok(())
        })?,
    )?;
    lua.globals().set(
        "StopMusic",
        // Reads no argument (`0x458770`), so an extra one is ignored.
        lua.create_function(|lua, ()| {
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .music_queue
                .push(MusicRequest::Stop);
            Ok(())
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::{MusicRequest, SoundChannel, SoundRequest};
    use crate::script::UiScript;

    #[test]
    fn playsound_queues_by_id_and_name_and_drains() {
        let mut s = UiScript::new().unwrap();
        let (will_play, handle): (bool, i64) = s.eval("return PlaySound(1234)").unwrap();
        assert!(will_play && handle == 1);
        // A name answers nothing, as the reference's binding does.
        assert_eq!(
            s.eval::<i64>(r#"return select('#', PlaySound("igMainMenuOpen"))"#)
                .unwrap(),
            0
        );
        s.take_sounds();
        // Era's extra arguments are ignored.
        s.run(r#"PlaySound(841, "SFX", true)"#).unwrap();
        s.run(r#"PlaySound("GAMEOBJECT_DOOROPEN")"#).unwrap();
        s.run(r#"PlaySoundFile("Sound\\Doodad\\BellTollHorde.wav")"#)
            .unwrap();

        assert_eq!(
            s.take_sounds(),
            vec![
                SoundRequest::Kit {
                    id: 841,
                    handle: 2,
                    channel: SoundChannel::Sfx,
                    no_duplicates: false,
                    volume: None,
                },
                SoundRequest::KitName("GAMEOBJECT_DOOROPEN".into()),
                SoundRequest::File {
                    path: "Sound\\Doodad\\BellTollHorde.wav".into(),
                    owner: None,
                    handle: 3,
                    channel: SoundChannel::Sfx,
                },
            ]
        );
        assert!(s.take_sounds().is_empty());
    }

    /// The toggle and the play both carry the addon whose file made the call, which is the only
    /// thing that separates unitscan freeing itself a channel from SoftSpoken stopping its own
    /// clip — the two write the identical pair of lines.
    ///
    /// The chunks run under the names the loader gives an addon file
    /// ([`crate::script::addon_chunk_name`]), because that name is the whole attribution.
    #[test]
    fn the_cut_and_the_file_carry_the_addon_that_called_them() {
        let mut s = UiScript::new().unwrap();
        s.register_cvars([("MasterSoundEffects", "1")]);

        // unitscan.lua:55-59, verbatim in shape.
        s.run_chunk_named(
            b"SetCVar('MasterSoundEffects', 0)\n\
              SetCVar('MasterSoundEffects', 1)\n\
              PlaySoundFile[[Interface\\AddOns\\unitscan-turtle-hc\\horn.ogg]]",
            &crate::script::addon_chunk_name("unitscan-turtle-hc", "unitscan.lua"),
        )
        .unwrap();

        assert_eq!(
            s.take_sounds(),
            vec![
                SoundRequest::CutEffects {
                    owner: Some("unitscan-turtle-hc".into())
                },
                SoundRequest::File {
                    path: "Interface\\AddOns\\unitscan-turtle-hc\\horn.ogg".into(),
                    owner: Some("unitscan-turtle-hc".into()),
                    handle: 1,
                    channel: SoundChannel::Sfx,
                },
            ]
        );

        // A call made through a function the addon installed is still the addon's: the function's
        // chunk is the addon file it was defined in, however it is reached.
        s.run_chunk_named(
            b"SoftSpokenPlay = function() \
               PlaySoundFile[[Interface\\AddOns\\SoftSpoken\\line.mp3]] end",
            &crate::script::addon_chunk_name("SoftSpoken", "Sound/Utils.lua"),
        )
        .unwrap();
        s.run("SoftSpokenPlay()").unwrap();
        assert_eq!(
            s.take_sounds(),
            vec![SoundRequest::File {
                path: "Interface\\AddOns\\SoftSpoken\\line.mp3".into(),
                owner: Some("SoftSpoken".into()),
                handle: 2,
                channel: SoundChannel::Sfx,
            }]
        );

        // The options window, a `/script` line and the host itself own nothing.
        s.run(r#"PlaySoundFile("Sound\\Doodad\\BellTollHorde.wav")"#)
            .unwrap();
        assert_eq!(
            s.take_sounds(),
            vec![SoundRequest::File {
                path: "Sound\\Doodad\\BellTollHorde.wav".into(),
                owner: None,
                handle: 3,
                channel: SoundChannel::Sfx,
            }]
        );
    }

    /// `SetCVar("MasterSoundEffects", 0)` then `..., 1)` is the only way a 1.12 addon can stop a
    /// sound already playing, and it rides this queue so that it keeps its place **in front of
    /// the `PlaySoundFile` the addon calls next**. This is SoftSpoken's `SoundUtils:StopSound`
    /// followed by its `PlaySound`, written out: the stop must be request 1 and the play request
    /// 2, because the app spends them in that order and a stop spent afterwards kills the new
    /// clip instead of the old one.
    #[test]
    fn the_master_sound_toggle_queues_its_cut_ahead_of_the_file_that_follows_it() {
        let mut s = UiScript::new().unwrap();
        // The row as the host registers it (`0x45737a`): on by default, so an addon's first
        // write is the disabling one.
        s.register_cvars([("MasterSoundEffects", "1")]);
        s.run(
            "SetCVar(\"MasterSoundEffects\", 0)\n\
             SetCVar(\"MasterSoundEffects\", 1)\n\
             PlaySoundFile(\"Interface\\\\AddOns\\\\SpokenZonesAudio\\\\Sounds\\\\dm.mp3\")",
        )
        .unwrap();
        assert_eq!(
            s.take_sounds(),
            vec![
                SoundRequest::CutEffects { owner: None },
                SoundRequest::File {
                    path: "Interface\\AddOns\\SpokenZonesAudio\\Sounds\\dm.mp3".into(),
                    owner: None,
                    handle: 1,
                    channel: SoundChannel::Sfx,
                },
            ],
            "the stop keeps its place ahead of the play"
        );

        // Only the enabling edge, and only on a move: the disabling write stops nothing in the
        // reference (`0x7a67eb`), and a re-assert of the value it already holds is not an edge.
        s.run("SetCVar(\"MasterSoundEffects\", 0)").unwrap();
        s.run("SetCVar(\"MasterSoundEffects\", 0)").unwrap();
        assert!(
            s.take_sounds().is_empty(),
            "switching sound off cuts nothing"
        );
        s.run("SetCVar(\"MasterSoundEffects\", 1)").unwrap();
        s.run("SetCVar(\"MasterSoundEffects\", 1)").unwrap();
        assert_eq!(
            s.take_sounds(),
            vec![SoundRequest::CutEffects { owner: None }],
            "one cut for the edge, none for the re-assert"
        );
    }

    #[test]
    fn the_music_pair_queues_in_call_order_and_answers_nothing() {
        let mut s = UiScript::new().unwrap();
        // Counted with `table.getn`: Lua 5.0 has no `select`.
        let (played, stopped): (usize, usize) = s
            .eval(
                r#"return table.getn({PlayMusic("Sound\\Music\\x.mp3")}),
                          table.getn({StopMusic()})"#,
            )
            .unwrap();
        assert_eq!((played, stopped), (0, 0));
        s.run(r#"PlayMusic("Sound\\Music\\ZoneMusic\\Elwynn\\DayElwynn01.mp3")"#)
            .unwrap();
        s.run("StopMusic()").unwrap();
        assert_eq!(
            s.take_music(),
            vec![
                MusicRequest::Play("Sound\\Music\\x.mp3".into()),
                MusicRequest::Stop,
                MusicRequest::Play("Sound\\Music\\ZoneMusic\\Elwynn\\DayElwynn01.mp3".into()),
                MusicRequest::Stop,
            ]
        );
        assert!(s.take_music().is_empty());
        assert!(s.take_sounds().is_empty());
    }

    #[test]
    fn playmusic_takes_a_string_or_a_number_and_stopmusic_takes_anything() {
        let mut s = UiScript::new().unwrap();
        assert!(s.run("PlayMusic()").is_err());
        assert!(s.run("PlayMusic(nil)").is_err());
        assert!(s.run("PlayMusic(true)").is_err());
        assert!(s.run("PlayMusic({})").is_err());
        assert!(s.take_music().is_empty(), "a raise queues nothing");

        // The reference asks the file layer for `"42"` and plays nothing.
        s.run("PlayMusic(42)").unwrap();
        s.run("StopMusic(1, 2)").unwrap();
        assert_eq!(
            s.take_music(),
            vec![MusicRequest::Play("42".into()), MusicRequest::Stop]
        );
    }

    #[test]
    fn playsound_with_a_bad_argument_is_a_usage_error() {
        let mut s = UiScript::new().unwrap();
        assert!(s.run("PlaySound(nil)").is_err());
        assert!(s.run("PlaySound()").is_err());
        assert!(s.run("PlaySoundFile()").is_err());
        assert!(s.run("PlaySoundFile(42)").is_err());
        assert!(s.take_sounds().is_empty());
    }
}

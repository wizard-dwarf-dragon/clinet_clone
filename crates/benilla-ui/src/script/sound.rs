//! The sound bindings: `PlaySound`, `PlaySoundFile`, `PlayMusic` and `StopMusic` each queue a
//! plain request for the app to drain, since the engine does not touch the app's mixer.
//!
//! `PlaySound` takes a kit name, as the reference's binding does (`0x4586d0` reaches only
//! `PlaySoundByName`, `0x458030`), and also Era's numeric kit id, which 1.12's binding does not
//! take (the client plays a kit id internally through `0x458850`). Both verbs answer Era's
//! `willPlay, soundHandle`, true and nil, not 1.12's shapes: the reference's `PlaySound` answers
//! nothing and its `PlaySoundFile` one value (`reference/1.12-shapes.tsv`).
//!
//! The music pair drives its own slot: the reference gives Lua a stream of its own (`[0xb06ccc]`,
//! opened in `0x460450` at `0x4604a7`) beside the zone track's (`[0xb06cc4]`), one of the client's
//! two endlessly looping streams (`0x7a5592`). `StopMusic` (`0x458770`) is `0x460450` with a null
//! name, so a [`MusicRequest`] is the argument, not the verb. Neither answers anything.

use mlua::{Lua, Value};

use super::Model;

/// One queued sound for the app's kit player.
#[derive(Clone, Debug, PartialEq)]
pub enum SoundRequest {
    /// `PlaySound(id)`: a `SoundEntries` kit id, Era's form.
    KitId(u32),
    /// `PlaySound("name")`: a kit name, the 1.12 form.
    KitName(String),
    /// `PlaySoundFile("path")`: a file path, no kit, and the addon whose file called it
    /// ([`super::calling_addon`]) so that [`Self::CutEffects`] can tell one addon's audio from
    /// another's.
    File { path: String, owner: Option<String> },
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

    /// Drain the music intents in call order: a play and a stop in one frame are a track or
    /// silence by their order.
    pub fn take_music(&mut self) -> Vec<MusicRequest> {
        std::mem::take(&mut self.model_mut().music_queue)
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
            // Before the app-data borrow: the stack walk re-enters Lua.
            let owner = super::calling_addon(lua);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.sound_queue.push(SoundRequest::File { path, owner });
            drop(model);
            Ok((true, Value::Nil))
        })?,
    )?;
    lua.globals().set(
        "PlaySound",
        lua.create_function(|lua, args: mlua::MultiValue| {
            let req = match args.front() {
                Some(Value::Integer(i)) if *i >= 0 => Some(SoundRequest::KitId(*i as u32)),
                Some(Value::Number(n)) if *n >= 0.0 => Some(SoundRequest::KitId(*n as u32)),
                Some(Value::String(s)) => Some(SoundRequest::KitName(s.to_str()?.to_owned())),
                _ => None,
            };
            let Some(req) = req else {
                // A bad argument raises a usage error, as the reference's does.
                return Err(mlua::Error::runtime(
                    "Usage: PlaySound(soundKitID or \"KitName\")",
                ));
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            // During the UI load a by-name play is dropped before any other gate (`0x458046`,
            // `0x45804d`), while the binding still answers; the id entry (`0x457fb0`) has no
            // such gate.
            let suppressed = matches!(req, SoundRequest::KitName(_)) && model.sound_suppression > 0;
            if !suppressed {
                model.sound_queue.push(req);
            }
            drop(model);
            Ok((true, Value::Nil))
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
    use super::{MusicRequest, SoundRequest};
    use crate::script::UiScript;

    #[test]
    fn playsound_queues_by_id_and_name_and_drains() {
        let mut s = UiScript::new().unwrap();
        let (will_play, handle_is_nil): (bool, bool) = s
            .eval("local w, h = PlaySound(1234) return w, h == nil")
            .unwrap();
        assert!(will_play && handle_is_nil);
        // Era's extra arguments are ignored.
        s.run(r#"PlaySound(841, "SFX", true)"#).unwrap();
        s.run(r#"PlaySound("GAMEOBJECT_DOOROPEN")"#).unwrap();
        s.run(r#"PlaySoundFile("Sound\\Doodad\\BellTollHorde.wav")"#)
            .unwrap();

        assert_eq!(
            s.take_sounds(),
            vec![
                SoundRequest::KitId(1234),
                SoundRequest::KitId(841),
                SoundRequest::KitName("GAMEOBJECT_DOOROPEN".into()),
                SoundRequest::File {
                    path: "Sound\\Doodad\\BellTollHorde.wav".into(),
                    owner: None,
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

//! `C_Sound`, `StopSound` and the file mutes: the handle-carrying half of the sound surface.
//!
//! The plays ride the stock queue (`script/sound.rs`), which is where the handle is minted and
//! where `willPlay` is decided; the app's drain opens the voice, binds the handle to it and
//! reports back which handles still sound. So every answer here is the VM's own bookkeeping:
//! `IsPlaying` is "the app has not reported this handle gone", and a play the mixer refuses reads
//! as a handle that ends one frame later.
//!
//! `forceNoDuplicates` is honoured per kit, not per file: a kit already sounding plays nothing,
//! whichever of its variations would have been picked.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::sound::{mute_key, play_answer, queue_kit, SoundChannel, SoundRequest};
use crate::script::Model;

/// A whole, non-negative Lua number.
fn whole(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Integer(i) => u32::try_from(*i).ok(),
        Value::Number(n) if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX) => {
            Some(*n as u32)
        }
        _ => None,
    }
}

/// Lua truthiness of an optional argument.
fn truthy(v: Option<&Value>) -> bool {
    !matches!(v, None | Some(Value::Nil | Value::Boolean(false)))
}

/// A kit play through `C_Sound`: silent, and refused, while the interface loads.
fn play(
    lua: &Lua,
    id: u32,
    channel: SoundChannel,
    no_duplicates: bool,
    volume: Option<f32>,
    finish_event: bool,
) -> (bool, Value) {
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    if model.sound_suppression > 0 {
        return play_answer(None);
    }
    play_answer(queue_kit(
        &mut model,
        id,
        channel,
        no_duplicates,
        volume,
        finish_event,
    ))
}

fn file_arg(args: &MultiValue, usage: &'static str) -> mlua::Result<String> {
    match args.front() {
        Some(Value::String(s)) => Ok(mute_key(&s.to_str()?)),
        _ => Err(mlua::Error::runtime(usage)),
    }
}

/// Build the `C_Sound` table.
pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // C_Sound.PlaySound(soundKitID [, channel, forceNoDuplicates, runFinishCallback])
    //   → willPlay, soundHandle
    t.set(
        "PlaySound",
        lua.create_function(|lua, args: MultiValue| {
            let Some(id) = whole(args.front()) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Sound.PlaySound(soundKitID [, channel, forceNoDuplicates, runFinishCallback])",
                ));
            };
            Ok(play(
                lua,
                id,
                SoundChannel::from_arg(args.get(1)),
                truthy(args.get(2)),
                None,
                truthy(args.get(3)),
            ))
        })?,
    )?;

    // C_Sound.PlaySoundWithOptions({ soundKitID, volumeOverride, runFinishCallback,
    //   forceNoDuplicates }) → success, soundHandle. `uiSoundSubType` and `overridePriority` are
    // accepted and unread.
    t.set(
        "PlaySoundWithOptions",
        lua.create_function(|lua, params: Value| {
            let usage = || mlua::Error::runtime("Usage: C_Sound.PlaySoundWithOptions(params)");
            let Value::Table(params) = params else {
                return Err(usage());
            };
            let id = whole(Some(&params.get::<Value>("soundKitID")?)).ok_or_else(usage)?;
            let volume = match params.get::<Value>("volumeOverride")? {
                Value::Integer(i) => Some(i as f32),
                Value::Number(n) => Some(n as f32),
                _ => None,
            }
            .map(|v| v.clamp(0.0, 1.0));
            let no_duplicates = truthy(Some(&params.get::<Value>("forceNoDuplicates")?));
            let finish_event = truthy(Some(&params.get::<Value>("runFinishCallback")?));
            Ok(play(
                lua,
                id,
                SoundChannel::Sfx,
                no_duplicates,
                volume,
                finish_event,
            ))
        })?,
    )?;

    // C_Sound.IsPlaying(soundHandle) → boolean
    t.set(
        "IsPlaying",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(whole(args.front()).is_some_and(|h| model.sound_handles.contains_key(&h)))
        })?,
    )?;

    // C_Sound.GetSoundScaledVolume(soundHandle) → volume, or nil once the sound has ended
    t.set(
        "GetSoundScaledVolume",
        lua.create_function(|lua, args: MultiValue| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(whole(args.front())
                .and_then(|h| model.sound_handles.get(&h))
                .map(|voice| f64::from(voice.volume)))
        })?,
    )?;

    // C_Sound.PlayItemSound(soundType, item): the item's handling noise, by its display. Nothing
    // plays and nothing is raised for an item that cannot be found.
    t.set(
        "PlayItemSound",
        lua.create_function(|lua, args: MultiValue| {
            let Some(gesture) = whole(args.front()).filter(|g| *g <= 3) else {
                return Ok(());
            };
            let Some(item) = args.get(1) else {
                return Ok(());
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let id = super::item::id_at(&model, item)
                .or_else(|| super::item::item_info_ref(&model, item));
            if let Some(item_id) = id {
                model.sound_queue.push(SoundRequest::ItemSound {
                    item_id,
                    gesture: gesture as u8,
                });
            }
            Ok(())
        })?,
    )?;

    // C_Sound.PlayVocalErrorSound(vocalErrorSoundID): the player's spoken line, 0 to 67.
    t.set(
        "PlayVocalErrorSound",
        lua.create_function(|lua, args: MultiValue| {
            if let Some(line) = whole(args.front()).filter(|l| *l <= 67) {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                model.sound_queue.push(SoundRequest::VocalError(line as u8));
            }
            Ok(())
        })?,
    )?;

    // C_Sound.GetRecentSoundFiles() → { { file, time, muted }, ... }, newest first
    t.set(
        "GetRecentSoundFiles",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let out = lua.create_table()?;
            for (i, (file, time)) in model.sound_recent.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("file", file.as_str())?;
                row.set("time", *time)?;
                row.set("muted", model.sound_muted.contains(&mute_key(file)))?;
                out.raw_set(i + 1, row)?;
            }
            Ok(out)
        })?,
    )?;

    Ok(t)
}

/// Register `StopSound`, `MuteSoundFile` and `UnmuteSoundFile`.
pub(super) fn install_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // StopSound(soundHandle [, fadeoutTime]): milliseconds; nothing for a handle that has ended.
    g.set(
        "StopSound",
        lua.create_function(|lua, args: MultiValue| {
            let Some(handle) = whole(args.front()) else {
                return Ok(());
            };
            let fade_ms = match args.get(1) {
                Some(Value::Integer(i)) => u32::try_from(*i).unwrap_or(0),
                Some(Value::Number(n)) if *n > 0.0 => n.min(f64::from(u32::MAX)) as u32,
                _ => 0,
            };
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if model.sound_handles.contains_key(&handle) {
                model
                    .sound_queue
                    .push(SoundRequest::Stop { handle, fade_ms });
            }
            Ok(())
        })?,
    )?;

    // MuteSoundFile(file) → true: the path is muted for the session.
    g.set(
        "MuteSoundFile",
        lua.create_function(|lua, args: MultiValue| {
            let key = file_arg(&args, "Usage: MuteSoundFile(\"file\")")?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            if model.sound_muted.insert(key) {
                model.sound_muted_dirty = true;
            }
            Ok(true)
        })?,
    )?;

    // UnmuteSoundFile(file) → whether the path had been muted
    g.set(
        "UnmuteSoundFile",
        lua.create_function(|lua, args: MultiValue| {
            let key = file_arg(&args, "Usage: UnmuteSoundFile(\"file\")")?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let was = model.sound_muted.remove(&key);
            if was {
                model.sound_muted_dirty = true;
            }
            Ok(was)
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{SoundChannel, SoundRequest, UiScript};

    #[test]
    fn a_kit_play_answers_a_handle_that_lives_until_the_app_says_it_ended() {
        let mut s = UiScript::new().unwrap();
        s.set_sound_kits([(8959, vec!["Sound\\Interface\\RaidWarning.wav".to_string()])]);
        s.run("W, H = C_Sound.PlaySound(8959, 'master', true, true)")
            .unwrap();
        assert!(s
            .eval::<bool>("return W == true and H == 1 and C_Sound.IsPlaying(H)")
            .unwrap());
        assert_eq!(
            s.take_sounds(),
            vec![SoundRequest::Kit {
                id: 8959,
                handle: 1,
                channel: SoundChannel::Master,
                no_duplicates: true,
                volume: None,
            }]
        );
        // An id with no entry cannot start, and mints nothing.
        assert!(s
            .eval::<bool>("local w, h = C_Sound.PlaySound(7) return w == false and h == nil")
            .unwrap());
        assert!(s
            .eval::<bool>("return not pcall(C_Sound.PlaySound, 'x')")
            .unwrap());

        // The voice plays at 0.4: the handle keeps the volume the app reports.
        s.retain_sound_handles(|h| (h == 1).then_some(0.4));
        assert!(s
            .eval::<bool>("return math.abs(C_Sound.GetSoundScaledVolume(H) - 0.4) < 1e-6")
            .unwrap());

        // The voice is gone: the handle ends and the finish event is queued.
        s.run(
            "Got = nil
             local f = CreateFrame('Frame')
             f:RegisterEvent('SOUNDKIT_FINISHED')
             f:SetScript('OnEvent', function() Got = arg1 end)",
        )
        .unwrap();
        s.retain_sound_handles(|_| None);
        s.tick(0.01);
        assert!(s
            .eval::<bool>(
                "return Got == 1 and not C_Sound.IsPlaying(H)
                    and C_Sound.GetSoundScaledVolume(H) == nil"
            )
            .unwrap());
        assert!(!s.has_sound_handles());
    }

    #[test]
    fn the_options_table_carries_the_override_and_the_load_gate_refuses() {
        let mut s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "local ok, h = C_Sound.PlaySoundWithOptions({ soundKitID = 8959,
                    volumeOverride = 0.4, forceNoDuplicates = true, uiSoundSubType = 3 })
                 return ok == true and h == 1 and C_Sound.GetSoundScaledVolume(h) > 0.39"
            )
            .unwrap());
        assert_eq!(
            s.take_sounds(),
            vec![SoundRequest::Kit {
                id: 8959,
                handle: 1,
                channel: SoundChannel::Sfx,
                no_duplicates: true,
                volume: Some(0.4),
            }]
        );
        assert!(s
            .eval::<bool>("return not pcall(C_Sound.PlaySoundWithOptions, {})")
            .unwrap());

        s.push_sound_suppression();
        assert!(s
            .eval::<bool>("local w, h = C_Sound.PlaySound(8959) return w == false and h == nil")
            .unwrap());
        s.pop_sound_suppression();
        assert!(s.take_sounds().is_empty());
    }

    #[test]
    fn a_muted_file_refuses_the_file_and_the_kit_made_of_it() {
        let mut s = UiScript::new().unwrap();
        s.set_sound_kits([(8959, vec!["Sound\\Interface\\RaidWarning.wav".to_string()])]);
        assert!(s
            .eval::<bool>(
                r#"return MuteSoundFile("sound/interface/raidwarning.WAV") == true
                    and PlaySound(8959) == false
                    and PlaySoundFile("Sound\\Interface\\RaidWarning.wav") == false
                    and select('#', PlaySound(8959)) == 2"#
            )
            .unwrap());
        assert!(s.take_sounds().is_empty());
        assert_eq!(
            s.take_muted_sound_files(),
            Some(vec!["sound\\interface\\raidwarning.wav".to_string()])
        );
        assert_eq!(s.take_muted_sound_files(), None);

        s.tick(2.0);
        s.note_sound_files(["Sound\\Interface\\RaidWarning.wav".to_string()]);
        s.note_sound_files(["Sound\\a.wav".to_string()]);
        s.note_sound_files(["sound\\interface\\raidwarning.wav".to_string()]);
        assert!(s
            .eval::<bool>(
                r#"local r = C_Sound.GetRecentSoundFiles()
                   return table.getn(r) == 2 and r[1].muted == true and r[2].muted == false
                      and r[2].file == "Sound\\a.wav" and r[1].time == GetTime() * 1000"#
            )
            .unwrap());

        assert!(s
            .eval::<bool>(
                r#"return UnmuteSoundFile("Sound\\Interface\\RaidWarning.wav") == true
                    and UnmuteSoundFile("Sound\\Interface\\RaidWarning.wav") == false
                    and PlaySound(8959) == true"#
            )
            .unwrap());
        assert_eq!(s.take_muted_sound_files(), Some(vec![]));
    }

    #[test]
    fn a_stop_is_queued_only_for_a_live_handle() {
        let mut s = UiScript::new().unwrap();
        s.run("local _, h = PlaySoundFile('Sound\\\\a.wav', 'Ambience') StopSound(h, 1500) StopSound(99)")
            .unwrap();
        assert_eq!(
            s.take_sounds(),
            vec![
                SoundRequest::File {
                    path: "Sound\\a.wav".into(),
                    owner: None,
                    handle: 1,
                    channel: SoundChannel::Ambience,
                },
                SoundRequest::Stop {
                    handle: 1,
                    fade_ms: 1500
                },
            ]
        );
        assert_eq!(
            s.eval::<i64>("return select('#', StopSound(1))").unwrap(),
            0
        );
    }

    #[test]
    fn the_item_and_vocal_plays_queue_and_never_raise() {
        let mut s = UiScript::new().unwrap();
        s.run(
            "C_Sound.PlayItemSound(0, 2589)
             C_Sound.PlayItemSound(9, 2589)
             C_Sound.PlayItemSound(1, { bagID = 0, slotIndex = 1 })
             C_Sound.PlayItemSound(1)
             C_Sound.PlayVocalErrorSound(0)
             C_Sound.PlayVocalErrorSound(68)
             C_Sound.PlayVocalErrorSound()",
        )
        .unwrap();
        assert_eq!(
            s.take_sounds(),
            vec![
                SoundRequest::ItemSound {
                    item_id: 2589,
                    gesture: 0
                },
                SoundRequest::VocalError(0),
            ]
        );
    }
}

//! `C_VoiceChat` and `C_TTSSettings`: the text-to-speech surface, with no speech engine behind it.
//!
//! The reference drives the operating system's speech engine and documents what each call does
//! on a machine that has none; those are the answers here, since this client has no synthesiser
//! and starts no outside process to borrow one. The voice list is empty, `SpeakText` speaks
//! nothing and reports the utterance as failed, and the name of the configured voice is `""`.
//!
//! The three settings are real: they live in the `ttsVoice`, `ttsSpeed` and `ttsVolume` CVars, so
//! an options panel reads back what it wrote and the host saves it. A write is clamped to the
//! row's range; with no voice installed the voice index has one legal value, 0.

use mlua::{Lua, Table, Value};

use crate::script::cvars::{write_cvar, CvarSlot};
use crate::script::model::Model;
use crate::script::ScriptValue;

const VOICE: (&str, &str) = ("ttsVoice", "0");
const SPEED: (&str, &str) = ("ttsSpeed", "0");
const VOLUME: (&str, &str) = ("ttsVolume", "100");

/// The status `VOICE_CHAT_TTS_PLAYBACK_FAILED` carries when there is no engine to speak with.
const NO_ENGINE: &str = "EngineAllocationFailed";

/// `LOCAL_PLAYBACK`, the destination an utterance has when the caller names none.
const LOCAL_PLAYBACK: i64 = 1;

/// Declare a settings row the first time it is touched, as `RegisterCVar` would, so the surface
/// works in a VM whose host registered nothing.
fn ensure(model: &mut Model, (name, default): (&str, &str)) {
    let key = name.to_ascii_lowercase();
    if model.cvars.contains_key(&key) {
        return;
    }
    let saved = model.cvars_saved_base.get(&key).cloned();
    model
        .cvar_registrations
        .push((name.to_string(), default.to_string()));
    model.cvars.insert(
        key,
        CvarSlot {
            name: name.to_string(),
            value: saved.unwrap_or_else(|| default.to_string()),
            default: default.to_string(),
            latched: false,
            pending: None,
            temp_original: None,
        },
    );
}

/// A setting as a whole number inside its range; a hand-edited row that does not parse reads as
/// its default.
fn read(model: &mut Model, row: (&str, &str), low: i64, high: i64) -> i64 {
    ensure(model, row);
    model
        .cvars
        .get(&row.0.to_ascii_lowercase())
        .and_then(|slot| slot.value.trim().parse::<f64>().ok())
        .or_else(|| row.1.parse::<f64>().ok())
        .map_or(low, |v| (v as i64).clamp(low, high))
}

fn write(model: &mut Model, row: (&str, &str), value: i64) {
    ensure(model, row);
    write_cvar(model, row.0, value.to_string(), None);
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) if n.is_finite() => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// A setter's argument, or the usage error.
fn setting(value: &Value, usage: &'static str) -> mlua::Result<i64> {
    number(value)
        .map(|n| n as i64)
        .ok_or_else(|| mlua::Error::runtime(usage))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<(Table, Table)> {
    let voice = lua.create_table()?;
    // No engine, so no voice: an empty array from either spelling, and no update event since
    // the list never changes.
    for name in ["GetTtsVoices", "GetRemoteTtsVoices"] {
        voice.set(name, lua.create_function(|lua, ()| lua.create_table())?)?;
    }
    voice.set(
        "SpeakText",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            const USAGE: &str =
                "Usage: C_VoiceChat.SpeakText(voiceID, text [, destination, rate, volume])";
            let arg = |i: usize| args.get(i).unwrap_or(&Value::Nil);
            if !matches!(arg(0), Value::Integer(_) | Value::Number(_))
                || !matches!(arg(1), Value::String(_))
            {
                return Err(mlua::Error::runtime(USAGE));
            }
            let destination = number(arg(2)).map_or(LOCAL_PLAYBACK, |d| d as i64);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            model.tts_utterances += 1;
            let utterance = model.tts_utterances;
            model.pending_events.push((
                "VOICE_CHAT_TTS_PLAYBACK_FAILED".to_string(),
                vec![
                    ScriptValue::Str(NO_ENGINE.to_string()),
                    ScriptValue::Number(f64::from(utterance)),
                    ScriptValue::Number(destination as f64),
                ],
            ));
            Ok(())
        })?,
    )?;
    voice.set("StopSpeakingText", lua.create_function(|_, ()| Ok(()))?)?;

    let settings = lua.create_table()?;
    settings.set(
        "GetSpeechRate",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            Ok(read(&mut model, SPEED, -10, 10))
        })?,
    )?;
    settings.set(
        "GetSpeechVolume",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            Ok(read(&mut model, VOLUME, 0, 100))
        })?,
    )?;
    settings.set(
        "GetSpeechVoiceID",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            Ok(read(&mut model, VOICE, 0, 0))
        })?,
    )?;
    settings.set("GetVoiceOptionName", lua.create_function(|_, ()| Ok(""))?)?;
    settings.set(
        "SetSpeechRate",
        lua.create_function(|lua, rate: Value| {
            let rate = setting(&rate, "Usage: C_TTSSettings.SetSpeechRate(rate)")?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            write(&mut model, SPEED, rate.clamp(-10, 10));
            Ok(())
        })?,
    )?;
    settings.set(
        "SetSpeechVolume",
        lua.create_function(|lua, volume: Value| {
            let volume = setting(&volume, "Usage: C_TTSSettings.SetSpeechVolume(volume)")?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            write(&mut model, VOLUME, volume.clamp(0, 100));
            Ok(())
        })?,
    )?;
    settings.set(
        "SetVoiceOption",
        lua.create_function(|lua, voice_id: Value| {
            setting(&voice_id, "Usage: C_TTSSettings.SetVoiceOption(voiceID)")?;
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            write(&mut model, VOICE, 0);
            Ok(())
        })?,
    )?;
    // No voice has a name, so no name matches and the setting stands.
    settings.set(
        "SetVoiceOptionByName",
        lua.create_function(|_, _name: Value| Ok(()))?,
    )?;
    settings.set(
        "SetDefaultSettings",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            write(&mut model, VOICE, 0);
            write(&mut model, SPEED, 0);
            write(&mut model, VOLUME, 100);
            Ok(())
        })?,
    )?;
    settings.set("RefreshVoices", lua.create_function(|_, ()| Ok(()))?)?;

    Ok((voice, settings))
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn with_no_engine_there_are_no_voices_and_an_utterance_fails() {
        let mut s = UiScript::new().unwrap();
        s.run(
            "LOG = {} \
             local f = CreateFrame('Frame') \
             f:RegisterEvent('VOICE_CHAT_TTS_PLAYBACK_FAILED') \
             f:SetScript('OnEvent', function() \
               table.insert(LOG, arg1 .. ':' .. arg2 .. ':' .. arg3) end)",
        )
        .unwrap();
        assert!(s
            .eval::<bool>(
                "return table.getn(C_VoiceChat.GetTtsVoices()) == 0 \
                    and table.getn(C_VoiceChat.GetRemoteTtsVoices()) == 0 \
                    and C_TTSSettings.GetVoiceOptionName() == '' \
                    and select('#', C_VoiceChat.SpeakText(0, 'hello')) == 0 \
                    and select('#', C_VoiceChat.StopSpeakingText()) == 0"
            )
            .unwrap());
        s.run("C_VoiceChat.SpeakText(0, 'again', 4, 2, 50)")
            .unwrap();
        s.tick(0.01);
        assert_eq!(
            s.eval::<String>("return table.concat(LOG, ' ')").unwrap(),
            "EngineAllocationFailed:1:1 EngineAllocationFailed:2:4"
        );
        for call in [
            "C_VoiceChat.SpeakText()",
            "C_VoiceChat.SpeakText('0', 'x')",
            "C_VoiceChat.SpeakText(0, 5)",
        ] {
            let err = s.run(call).unwrap_err().to_string();
            assert!(err.contains("Usage: C_VoiceChat.SpeakText"), "{err}");
        }
        assert!(s.take_errors().is_empty());
    }

    #[test]
    fn the_settings_live_in_their_cvars_and_clamp() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64, i64)>(
                "return C_TTSSettings.GetSpeechRate(), C_TTSSettings.GetSpeechVolume(), \
                        C_TTSSettings.GetSpeechVoiceID()"
            )
            .unwrap(),
            (0, 100, 0)
        );
        s.run(
            "C_TTSSettings.SetSpeechRate(25) C_TTSSettings.SetSpeechVolume(150) \
             C_TTSSettings.SetVoiceOption(3) C_TTSSettings.SetVoiceOptionByName('Zira') \
             C_TTSSettings.RefreshVoices()",
        )
        .unwrap();
        assert_eq!(
            s.eval::<(i64, i64, i64, String, String)>(
                "return C_TTSSettings.GetSpeechRate(), C_TTSSettings.GetSpeechVolume(), \
                        C_TTSSettings.GetSpeechVoiceID(), GetCVar('ttsSpeed'), GetCVar('ttsVolume')"
            )
            .unwrap(),
            (10, 100, 0, "10".into(), "100".into())
        );
        s.run("C_TTSSettings.SetSpeechRate(-3) SetCVar('ttsVolume', '40')")
            .unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>(
                "return C_TTSSettings.GetSpeechRate(), C_TTSSettings.GetSpeechVolume()"
            )
            .unwrap(),
            (-3, 40)
        );
        s.run("C_TTSSettings.SetDefaultSettings()").unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>(
                "return C_TTSSettings.GetSpeechRate(), C_TTSSettings.GetSpeechVolume()"
            )
            .unwrap(),
            (0, 100)
        );
        assert!(s.run("C_TTSSettings.SetSpeechRate()").is_err());
    }
}

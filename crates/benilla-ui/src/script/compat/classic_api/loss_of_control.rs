//! ClassicAPI's `LossOfControl` namespace (`C_LossOfControl`): the modern list of what is
//! currently stopping the player acting — a stun, a silence, a fear, or a **school interrupt**.
//!
//! **Answers an empty list, and the empty list is why this namespace exists at all.**
//! `SuperCleveRoidMacros/ClassicAPI.lua:237` reads it with no guard:
//!
//! ```lua
//! local n = C_LossOfControl.GetActiveLossOfControlDataCount() or 0
//! ```
//!
//! The `or 0` guards the *result*, not the *namespace*, and the comment four lines above it says
//! "Returns 0 for a client without C_LossOfControl" — which is what its author intended and not
//! what the code does: without the namespace that line raises `attempt to index global
//! 'C_LossOfControl' (a nil value)`, and `API.GetSchoolLockout()` is reached from the macro
//! conditionals. So the honest zero here is exactly the answer the caller was written to handle,
//! and it is the difference between a conditional that reads "not kicked" and one that raises.
//!
//! **What a real implementation would need, and why it is not guessed at.** The only member with
//! any content on a 1.12 wire is the school interrupt, and the caller's own comment names the
//! source: ClassicAPI "synthesizes the lockout from the server's own `SMSG_SPELL_COOLDOWN`
//! packet — a state no debuff scan can see". benilla parses that packet
//! (`spell/cooldowns.rs`'s `apply_wire_cooldown`), but a lockout arrives as *ordinary cooldowns
//! on every spell of the locked school*, so recognising one means grouping an incoming batch by
//! `Spell.dbc` school and deciding that the group is a lockout rather than a coincidence. A wrong
//! guess is not a silent nothing: it would report a school as locked while it is not, and the
//! conditionals above refuse to cast on that. The stun, fear and silence rows are a second
//! question again — 1.12's aura list carries the auras but not the `locType` vocabulary modern
//! WoW keys on, so each would be a mapping invented here.

use mlua::{Lua, Table, Value};

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // The count, which every real reader branches on first. `0`, not nil: the one caller does
    // `... or 0` and then `for i = 1, n`, so a nil would work by luck here and raise in the next
    // reader that does arithmetic on it.
    t.set(
        "GetActiveLossOfControlDataCount",
        lua.create_function(|_, ()| Ok(0i64))?,
    )?;

    // One entry's data table. Nil rather than an empty table: upstream answers nil past the end
    // of the list, every field a caller reads (`locType`, `lockoutSchool`, `timeRemaining`) would
    // be nil out of an empty table anyway, and a table would make `if d then` pass on nothing.
    //
    // An index that is not a number is the caller's mistake and raises, as upstream's does.
    t.set(
        "GetActiveLossOfControlData",
        lua.create_function(|_, index: Value| match index {
            Value::Integer(_) | Value::Number(_) => Ok(Value::Nil),
            _ => Err(mlua::Error::runtime(
                "Usage: C_LossOfControl.GetActiveLossOfControlData(index)",
            )),
        })?,
    )?;

    // `GetSchoolLockout([filterMask])` -> `lockedMask, secondsRemaining`. With no lockout the
    // mask is 0 and there is no second value, which is the only answer this module gives.
    t.set(
        "GetSchoolLockout",
        lua.create_function(|_, _filter: Value| Ok(0i64))?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// `API.GetSchoolLockout()` from `SuperCleveRoidMacros/ClassicAPI.lua:236-245`, transcribed:
    /// the unguarded namespace read, the `or 0`, the loop, and the `0, nil` it falls out with.
    #[test]
    fn the_unguarded_school_lockout_reader_answers_zero_instead_of_raising() {
        let s = UiScript::new().unwrap();
        let (school, remaining) = s
            .eval::<(i64, Option<f64>)>(
                r#"local n = C_LossOfControl.GetActiveLossOfControlDataCount() or 0
                   for i = 1, n do
                       local d = C_LossOfControl.GetActiveLossOfControlData(i)
                       if d and d.locType == "SCHOOL_INTERRUPT" then
                           return d.lockoutSchool or 0, d.timeRemaining
                       end
                   end
                   return 0, nil"#,
            )
            .unwrap();
        assert_eq!(
            (school, remaining),
            (0, None),
            "no school locked, which is what that function's own comment promises for a client \
             without this namespace — the code just never checked for one"
        );
        assert!(s.errors().is_empty(), "handler errors: {:?}", s.errors());
    }

    /// Past the end of the list is nil, not an empty table: `if d then` has to be false.
    #[test]
    fn an_entry_past_the_end_is_nil_not_an_empty_table() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(r#"return C_LossOfControl.GetActiveLossOfControlData(1) == nil"#)
            .unwrap());
        assert_eq!(
            s.eval::<i64>(r#"return C_LossOfControl.GetActiveLossOfControlDataCount()"#)
                .unwrap(),
            0
        );
    }

    #[test]
    fn the_direct_lockout_read_is_a_zero_mask_and_a_bad_index_raises() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(i64, i64, bool)>(
                "local mask, left = C_LossOfControl.GetSchoolLockout(4) \
                 return select('#', C_LossOfControl.GetSchoolLockout()), mask, left == nil"
            )
            .unwrap(),
            (1, 0, true)
        );
        for call in [
            "C_LossOfControl.GetActiveLossOfControlData('x')",
            "C_LossOfControl.GetActiveLossOfControlData()",
        ] {
            let error = s.run(call).unwrap_err().to_string();
            assert!(
                error.contains("Usage: C_LossOfControl.GetActiveLossOfControlData(index)"),
                "{call}: {error}"
            );
        }
    }
}

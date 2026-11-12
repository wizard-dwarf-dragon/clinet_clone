//! The bare number helpers of the later clients (`Round`, `Clamp`, `Lerp`, `Wrap`, …), the
//! `MathUtil` constants and the accumulator object, as one Lua file: `lua/math.lua`.
//!
//! They are arithmetic over their arguments, so there is no client state to feed and nothing for
//! Rust to answer. pfUI is the heaviest caller in the installed set: its colour-cache key is
//! `Round(_r*255)` (`api/api.lua:1135`) and every slider and scroll offset goes through `Clamp`
//! (`api/ui-widgets.lua`).
//!
//! 1.12's Lua has `math.floor`/`math.ceil`/`math.min`/`math.max` and no bare helper of this
//! kind, so every name here is beyond the 1.12 surface and is listed in `reference_surface.rs`.

use mlua::Lua;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(include_str!("lua/math.lua"))
        .set_name("benilla:classic_api/math.lua")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfUI's own call, the one that stopped it: a colour key packed out of four rounded bytes.
    #[test]
    fn round_is_the_colour_key_pfui_builds() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>(
                "local _r, _g, _b, _a = 0.5, 0.25, 1.0, 1.0 \
                 return ((Round(_r*255)*256 + Round(_g*255))*256 + Round(_b*255))*256 + Round(_a*255)"
            )
            .unwrap(),
            ((128 * 256 + 64) * 256 + 255) * 256 + 255
        );
    }

    /// Away from zero, both ways — `floor(x + 0.5)` would answer -2 for -2.5 and is the easy bug.
    #[test]
    fn round_goes_away_from_zero_not_down() {
        let s = UiScript::new().unwrap();
        for (input, want) in [
            ("2.5", 3),
            ("2.4", 2),
            ("-2.5", -3),
            ("-2.4", -2),
            ("0", 0),
            ("-0.5", -1),
        ] {
            assert_eq!(
                s.eval::<i64>(&format!("return Round({input})")).unwrap(),
                want,
                "Round({input})"
            );
        }
    }

    #[test]
    fn clamp_and_saturate_hold_both_ends() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return Clamp(5, 0, 10)").unwrap(), 5);
        assert_eq!(s.eval::<i64>("return Clamp(-1, 0, 10)").unwrap(), 0);
        assert_eq!(s.eval::<i64>("return Clamp(99, 0, 10)").unwrap(), 10);
        // The max test comes first upstream, so an inverted range answers max. Pinned because it
        // is the kind of thing a "tidier" rewrite silently flips.
        assert_eq!(s.eval::<i64>("return Clamp(5, 10, 0)").unwrap(), 0);
        assert_eq!(s.eval::<f64>("return Saturate(1.7)").unwrap(), 1.0);
        assert_eq!(s.eval::<f64>("return Saturate(-0.2)").unwrap(), 0.0);
    }

    #[test]
    fn the_interpolation_trio_agrees_at_the_endpoints() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<f64>("return Lerp(10, 20, 0)").unwrap(), 10.0);
        assert_eq!(s.eval::<f64>("return Lerp(10, 20, 1)").unwrap(), 20.0);
        assert_eq!(s.eval::<f64>("return Lerp(10, 20, 0.5)").unwrap(), 15.0);
        assert_eq!(
            s.eval::<f64>("return PercentageBetween(15, 10, 20)")
                .unwrap(),
            0.5
        );
        // A zero-width range is a real case (an empty bar); it must answer 0, not divide by zero.
        assert_eq!(
            s.eval::<f64>("return PercentageBetween(7, 7, 7)").unwrap(),
            0.0
        );
        assert_eq!(
            s.eval::<f64>("return ClampedPercentageBetween(99, 10, 20)")
                .unwrap(),
            1.0,
            "clamped, unlike the unclamped sibling"
        );
        assert_eq!(
            s.eval::<f64>("return PercentageBetween(99, 10, 20)")
                .unwrap(),
            8.9,
            "and the unclamped one really does overshoot"
        );
    }

    #[test]
    fn square_and_negate_are_what_they_say() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<i64>("return Square(-4)").unwrap(), 16);
        assert_eq!(s.eval::<i64>("return Negate(4)").unwrap(), -4);
    }
}

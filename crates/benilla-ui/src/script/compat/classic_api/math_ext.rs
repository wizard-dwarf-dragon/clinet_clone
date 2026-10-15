//! ClassicAPI's backport of the modern client's bare math helpers (`SharedXML/Math.lua`).
//!
//! Pure functions over their arguments — no client state, no DBC, nothing to feed — so they are
//! written as a Lua chunk with the upstream's own bodies rather than reimplemented in Rust. Two of
//! them are load-blocking in the installed set: pfUI builds its colour-cache key with
//! `Round(_r*255)` (`api/api.lua:1135`, the first error after the `Enum` fix) and clamps every
//! slider and scroll offset with `Clamp` (`api/ui-widgets.lua`, 4 sites).
//!
//! The rest of the group travels with them because each is a one-line definition with exactly one
//! possible reading, so there is nothing to get subtly wrong. Members whose upstream body is *not*
//! unambiguous are deliberately left out rather than guessed — `RoundToSignificantDigits`
//! (significant digits or decimal places? the name argues both ways), `Wrap`/`WrapRange` (off-by-one
//! on the inclusive end), and the `DeltaLerp`/`FrameDeltaLerp` pair (needs a frame delta this
//! client does not hand Lua). `docs/ADDON_COMPAT.md` lists them as unbuilt with those reasons: a
//! helper that is wrong in the last digit is worse than an absent one, because a caller cannot tell.
//!
//! None of these collides with a 1.12 name. 1.12's Lua has `math.floor`/`math.ceil`/`math.min`/
//! `math.max` and nothing else of the kind — no bare `Round`, no `Clamp` — so every name here is
//! new, which is why they are each listed in `reference_surface.rs`.

use mlua::Lua;

/// The upstream bodies, verbatim in spirit: `Round` rounds away from zero (not `floor(x+0.5)`,
/// which would pull negatives the wrong way), and `Clamp` tests the max first, so a `min > max`
/// call answers `min` exactly as upstream's does.
const CHUNK: &str = r#"
function Round(value)
    if value < 0.0 then
        return math.ceil(value - 0.5)
    end
    return math.floor(value + 0.5)
end

function Clamp(value, min, max)
    if value > max then
        return max
    elseif value < min then
        return min
    end
    return value
end

function Saturate(value)
    return Clamp(value, 0.0, 1.0)
end

function Lerp(startValue, endValue, amount)
    return (1.0 - amount) * startValue + amount * endValue
end

-- Guarded against a zero-width range: upstream answers 0 rather than dividing by zero, and a
-- caller's `PercentageBetween(v, x, x)` is a real case (an empty bar).
function PercentageBetween(value, startValue, endValue)
    if startValue == endValue then
        return 0.0
    end
    return (value - startValue) / (endValue - startValue)
end

function ClampedPercentageBetween(value, startValue, endValue)
    return Saturate(PercentageBetween(value, startValue, endValue))
end

function Square(value)
    return value * value
end

function Negate(value)
    return -value
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(CHUNK).set_name("classic_api/math_ext").exec()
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

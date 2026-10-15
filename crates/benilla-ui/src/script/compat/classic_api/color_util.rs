//! ClassicAPI's `ColorUtil` namespace (`C_ColorUtil`): pure colour maths and the `|c` escape
//! builders. No game state at all, so this is the one namespace here with nothing to wrap — the
//! conversions are written out, and the escape format is 1.12's own (`|cAARRGGBB…|r`, the form
//! every chat link and class-coloured name in the reference already uses).

use mlua::{Lua, Table, Value};

/// `(h, s, v)` from `(r, g, b)`, every channel `0..1`. Achromatic input answers `h == -1`, the
/// upstream's own documented sentinel (not 0, which is red).
fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    if delta <= f64::EPSILON || max <= 0.0 {
        return (-1.0, 0.0, max);
    }
    let h = if max == r {
        (g - b) / delta
    } else if max == g {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    };
    // Sixths to degrees, wrapped positive.
    let h = (h * 60.0).rem_euclid(360.0);
    (h, delta / max, max)
}

/// `(r, g, b)` from `(h, s, v)`. A negative hue or zero saturation is achromatic: `r == g == b == v`.
fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    if h < 0.0 || s <= 0.0 {
        return (v, v, v);
    }
    let sector = (h.rem_euclid(360.0)) / 60.0;
    let i = sector.floor();
    let f = sector - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i64 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// `(h, s, l)` from `(h, s, v)`; hue passes through unchanged.
fn hsv_to_hsl(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    let l = v * (1.0 - s / 2.0);
    let s_l = if l <= 0.0 || l >= 1.0 {
        0.0
    } else {
        (v - l) / l.min(1.0 - l)
    };
    (h, s_l, l)
}

/// `(h, s, v)` from `(h, s, l)`; hue passes through unchanged.
fn hsl_to_hsv(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let v = l + s * l.min(1.0 - l);
    let s_v = if v <= 0.0 { 0.0 } else { 2.0 * (1.0 - l / v) };
    (h, s_v, v)
}

/// A colour table's `r`/`g`/`b`/optional `a` as bytes, in the escape's `AARRGGBB` order. A missing
/// alpha is opaque, as every 1.12 colour escape in the reference is.
fn color_bytes(color: &Table) -> (u8, u8, u8, u8) {
    let ch = |k: &str, default: f64| -> u8 {
        let v: f64 = color.get(k).unwrap_or(default);
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    (ch("a", 1.0), ch("r", 0.0), ch("g", 0.0), ch("b", 0.0))
}

/// The bare 8-hex code, no `|c`: what `GenerateTextColorCode` answers and `WrapTextInColorCode`
/// takes.
fn hex_code(color: &Table) -> String {
    let (a, r, g, b) = color_bytes(color);
    format!("{a:02x}{r:02x}{g:02x}{b:02x}")
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    t.set(
        "ConvertRGBToHSV",
        lua.create_function(|_, (r, g, b): (f64, f64, f64)| Ok(rgb_to_hsv(r, g, b)))?,
    )?;
    t.set(
        "ConvertHSVToRGB",
        lua.create_function(|_, (h, s, v): (f64, f64, f64)| Ok(hsv_to_rgb(h, s, v)))?,
    )?;
    t.set(
        "ConvertHSVToHSL",
        lua.create_function(|_, (h, s, v): (f64, f64, f64)| Ok(hsv_to_hsl(h, s, v)))?,
    )?;
    t.set(
        "ConvertHSLToHSV",
        lua.create_function(|_, (h, s, l): (f64, f64, f64)| Ok(hsl_to_hsv(h, s, l)))?,
    )?;
    // Via HSV, the one conversion the upstream documents as achromatic-on-negative-hue too.
    t.set(
        "ConvertHSLToRGB",
        lua.create_function(|_, (h, s, l): (f64, f64, f64)| {
            if h < 0.0 || s <= 0.0 {
                return Ok((l, l, l));
            }
            let (h, s_v, v) = hsl_to_hsv(h, s, l);
            Ok(hsv_to_rgb(h, s_v, v))
        })?,
    )?;

    t.set(
        "GenerateTextColorCode",
        lua.create_function(|_, color: Table| Ok(hex_code(&color)))?,
    )?;
    t.set(
        "WrapTextInColor",
        lua.create_function(|_, (text, color): (String, Table)| {
            Ok(format!("|c{}{text}|r", hex_code(&color)))
        })?,
    )?;
    // The bare-code form: the caller already has the 8 hex digits, so nothing is re-derived.
    t.set(
        "WrapTextInColorCode",
        lua.create_function(|_, (text, code): (String, Value)| {
            let code = match &code {
                Value::String(s) => s.to_str()?.to_string(),
                _ => String::new(),
            };
            Ok(format!("|c{code}{text}|r"))
        })?,
    )?;

    Ok(t)
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    #[test]
    fn rgb_hsv_round_trips_and_marks_grey_achromatic() {
        let s = UiScript::new().unwrap();

        // Pure red: hue 0, full saturation and value.
        let (h, sat, v) = s
            .eval::<(f64, f64, f64)>("return C_ColorUtil.ConvertRGBToHSV(1, 0, 0)")
            .unwrap();
        assert_eq!((h, sat, v), (0.0, 1.0, 1.0));

        // Grey is achromatic: the upstream's -1 hue sentinel, not 0 (which would read as red).
        let (h, sat, v) = s
            .eval::<(f64, f64, f64)>("return C_ColorUtil.ConvertRGBToHSV(0.5, 0.5, 0.5)")
            .unwrap();
        assert_eq!(h, -1.0, "achromatic hue is the -1 sentinel");
        assert_eq!(sat, 0.0);
        assert_eq!(v, 0.5);

        // And back: a negative hue is achromatic, so every channel is the value.
        assert_eq!(
            s.eval::<(f64, f64, f64)>("return C_ColorUtil.ConvertHSVToRGB(-1, 0, 0.5)")
                .unwrap(),
            (0.5, 0.5, 0.5)
        );

        // A real round trip through green.
        let (r, g, b) = s
            .eval::<(f64, f64, f64)>(
                "local h, s, v = C_ColorUtil.ConvertRGBToHSV(0.2, 0.8, 0.4) \
                 return C_ColorUtil.ConvertHSVToRGB(h, s, v)",
            )
            .unwrap();
        for (got, want) in [(r, 0.2), (g, 0.8), (b, 0.4)] {
            assert!((got - want).abs() < 1e-9, "{got} != {want}");
        }
    }

    #[test]
    fn hsv_hsl_round_trips_and_passes_hue_through() {
        let s = UiScript::new().unwrap();
        let (h, sat, l) = s
            .eval::<(f64, f64, f64)>("return C_ColorUtil.ConvertHSVToHSL(210, 0.6, 0.8)")
            .unwrap();
        assert_eq!(h, 210.0, "hue passes through unchanged");

        let (h2, s2, v2) = s
            .eval::<(f64, f64, f64)>(&format!(
                "return C_ColorUtil.ConvertHSLToHSV({h}, {sat}, {l})"
            ))
            .unwrap();
        assert_eq!(h2, 210.0);
        assert!(
            (s2 - 0.6).abs() < 1e-9,
            "saturation survives the round trip"
        );
        assert!((v2 - 0.8).abs() < 1e-9, "value survives the round trip");
    }

    #[test]
    fn hsl_to_rgb_handles_the_achromatic_leg() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<(f64, f64, f64)>("return C_ColorUtil.ConvertHSLToRGB(-1, 0, 0.25)")
                .unwrap(),
            (0.25, 0.25, 0.25),
            "a negative hue is grey at the lightness"
        );
        let (r, g, b) = s
            .eval::<(f64, f64, f64)>("return C_ColorUtil.ConvertHSLToRGB(0, 1, 0.5)")
            .unwrap();
        assert!(
            (r - 1.0).abs() < 1e-9 && g.abs() < 1e-9 && b.abs() < 1e-9,
            "pure red"
        );
    }

    #[test]
    fn the_escape_builders_make_1_12_colour_codes() {
        let s = UiScript::new().unwrap();

        // A warrior-ish tan, alpha defaulting to opaque.
        assert_eq!(
            s.eval::<String>("return C_ColorUtil.GenerateTextColorCode({ r = 1, g = 0, b = 0 })")
                .unwrap(),
            "ffff0000",
            "AARRGGBB, alpha first, opaque by default"
        );
        assert_eq!(
            s.eval::<String>(
                r#"return C_ColorUtil.WrapTextInColor("hi", { r = 1, g = 0, b = 0 })"#
            )
            .unwrap(),
            "|cffff0000hi|r"
        );
        assert_eq!(
            s.eval::<String>(r#"return C_ColorUtil.WrapTextInColorCode("hi", "ff00ff00")"#)
                .unwrap(),
            "|cff00ff00hi|r",
            "the bare-code form re-derives nothing"
        );
        // An explicit alpha is honoured.
        assert_eq!(
            s.eval::<String>(
                "return C_ColorUtil.GenerateTextColorCode({ r = 0, g = 0, b = 1, a = 0.5 })"
            )
            .unwrap(),
            "800000ff",
            "alpha 0.5 rounds to 0x80"
        );
    }
}

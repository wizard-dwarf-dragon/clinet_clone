//! ClassicAPI's string globals that 1.12 has no counterpart for, in the shapes the DLL gives them:
//! `strsplit`/`string.split`, `strsplittable`, `strjoin`/`string.join`, `strconcat`/
//! `string.concat`, `strreplace`, `strlenutf8`, `strcmputf8i` and `tostringall`.
//!
//! `script/stdlib.rs` defines a `strsplit` and a `strjoin` of its own, in the shapes the modified
//! 1.12 FrameXML calls them with. The ones here replace those two names, because with the DLL
//! loaded it is the DLL's function an addon finds, and the two differ where it shows:
//!
//! | | `stdlib.rs` | here |
//! |---|---|---|
//! | `strsplit(" -", "a b-c")` | `"a b-c"` (the separator is one literal string) | `"a", "b", "c"` (a set of characters) |
//! | `strsplit(",", "a,b,c", 2)` | three pieces (no cap) | `"a", "b,c"` |
//! | `strjoin(",", "a", nil, "c")` | `"a"` (stops at the hole) | `"a,,c"` |
//!
//! A single-character separator — every caller in the stock chain — reads the same under both.
//!
//! Everything works on **bytes**: a Lua string is not UTF-8 by contract, and an addon message or
//! a saved blob split on `\001` must come back byte for byte. Only the two `utf8` functions look
//! inside the encoding, and both read a malformed sequence leniently rather than raising.
//!
//! `tostringall` is not a DLL export. It is one of the helpers the DLL's companion addon defines
//! in Lua, which every Ace3 library upvalues at file scope (`local tostringall = tostringall`), so
//! it belongs with the layer that says ClassicAPI is loaded.

use mlua::{Lua, MultiValue, Table, Value};

/// The bytes of a string-or-number argument, which is what `lua_isstring` accepts; `None` for
/// every other type. A number is spelled the way the VM's own `tostring` spells it.
fn text(lua: &Lua, v: &Value) -> mlua::Result<Option<Vec<u8>>> {
    match v {
        Value::String(s) => Ok(Some(s.as_bytes().to_vec())),
        Value::Integer(_) | Value::Number(_) => {
            Ok(lua.coerce_string(v.clone())?.map(|s| s.as_bytes().to_vec()))
        }
        _ => Ok(None),
    }
}

fn usage(line: &str) -> mlua::Error {
    mlua::Error::runtime(line)
}

/// The piece cap as the DLL reads it: absent or non-numeric is 0 (no cap), a negative count is 1
/// (the whole string), and a fraction truncates.
fn piece_cap(v: Option<&Value>) -> usize {
    let n = match v {
        Some(Value::Integer(i)) => *i as f64,
        Some(Value::Number(n)) => *n,
        Some(Value::String(s)) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0),
        _ => 0.0,
    };
    if n.is_nan() {
        0
    } else if n < 0.0 {
        1
    } else {
        n as usize
    }
}

/// Split `subject` at every byte that occurs in `separators`, into at most `cap` pieces (0 is no
/// cap). The last piece is the unsplit remainder, so a cap of 1 hands the subject back whole, and
/// so does an empty separator set.
fn split<'a>(separators: &[u8], subject: &'a [u8], cap: usize) -> Vec<&'a [u8]> {
    let mut pieces = Vec::new();
    let mut start = 0;
    if !separators.is_empty() {
        for (i, b) in subject.iter().enumerate() {
            if cap != 0 && pieces.len() + 1 >= cap {
                break;
            }
            if separators.contains(b) {
                pieces.push(&subject[start..i]);
                start = i + 1;
            }
        }
    }
    pieces.push(&subject[start..]);
    pieces
}

/// The shared argument read of `strsplit` and `strsplittable`.
fn split_args(lua: &Lua, args: &MultiValue, line: &str) -> mlua::Result<(Vec<u8>, Vec<u8>, usize)> {
    let sep = args.front().map(|v| text(lua, v)).transpose()?.flatten();
    let subject = args.get(1).map(|v| text(lua, v)).transpose()?.flatten();
    match (sep, subject) {
        (Some(sep), Some(subject)) => Ok((sep, subject, piece_cap(args.get(2)))),
        _ => Err(usage(line)),
    }
}

/// How many pieces `strsplit` hands back as separate values before it refuses. The DLL's bound is
/// the C stack `lua_checkstack` will grow to; this is the same order of magnitude and well inside
/// what this VM can return.
const SPLIT_RETURN_LIMIT: usize = 7_000;

/// One code point of a leniently decoded UTF-8 string and the index after it. A byte that starts
/// no valid sequence, or a sequence cut short, is read as that one byte.
fn decode(bytes: &[u8], at: usize) -> (u32, usize) {
    let b = bytes[at];
    let (len, first) = match b {
        0x00..=0x7f => return (u32::from(b), at + 1),
        0xc0..=0xdf => (2, u32::from(b & 0x1f)),
        0xe0..=0xef => (3, u32::from(b & 0x0f)),
        0xf0..=0xf7 => (4, u32::from(b & 0x07)),
        _ => return (u32::from(b), at + 1),
    };
    let Some(tail) = bytes.get(at + 1..at + len) else {
        return (u32::from(b), at + 1);
    };
    if tail.iter().any(|c| c & 0xc0 != 0x80) {
        return (u32::from(b), at + 1);
    }
    let code = tail
        .iter()
        .fold(first, |acc, c| (acc << 6) | u32::from(c & 0x3f));
    (code, at + len)
}

/// The case fold `strcmputf8i` compares under: ASCII letters, the Latin-1 letters `à`..`þ`, `œ`
/// and the Cyrillic alphabet, each to its capital. Every other code point is itself.
fn fold(code: u32) -> u32 {
    match code {
        0x61..=0x7a => code - 0x20,
        // `÷` sits inside the Latin-1 run and is not a letter.
        0xe0..=0xfe if code != 0xf7 => code - 0x20,
        0x153 => 0x152,
        0x430..=0x44f => code - 0x20,
        0x450..=0x45f => code - 0x50,
        _ => code,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let string_lib: Table = g.get("string")?;

    // `strsplit(separators, str [, pieces])` → the pieces as separate values.
    let strsplit = lua.create_function(|lua, args: MultiValue| {
        let (sep, subject, cap) = split_args(
            lua,
            &args,
            "Usage: strsplit(\"separators\", str [, pieces])",
        )?;
        let pieces = split(&sep, &subject, cap);
        if pieces.len() > SPLIT_RETURN_LIMIT {
            return Err(mlua::Error::runtime("strsplit(): Stack overflow"));
        }
        pieces
            .into_iter()
            .map(|p| lua.create_string(p).map(Value::String))
            .collect::<mlua::Result<MultiValue>>()
    })?;
    // One function under both names: `(","):split("a,b")` is called on the separator, which is
    // the first argument either way.
    g.set("strsplit", strsplit.clone())?;
    string_lib.set("split", strsplit)?;

    // `strsplittable(separators, str [, pieces])` → the same pieces in one array, which has no
    // return-count bound.
    g.set(
        "strsplittable",
        lua.create_function(|lua, args: MultiValue| {
            let (sep, subject, cap) = split_args(
                lua,
                &args,
                "Usage: strsplittable(\"separators\", str [, pieces])",
            )?;
            let out = lua.create_table()?;
            for piece in split(&sep, &subject, cap) {
                // `push` goes through the table library's own length, so `getn` agrees.
                out.raw_push(lua.create_string(piece)?)?;
            }
            Ok(out)
        })?,
    )?;

    // `strjoin(delimiter, ...)`: a piece that is neither a string nor a number joins as "", so
    // the delimiters still line up around a nil.
    let strjoin = lua.create_function(|lua, args: MultiValue| {
        let mut it = args.iter();
        let Some(delimiter) = it.next().map(|v| text(lua, v)).transpose()?.flatten() else {
            return Err(usage("Usage: strjoin(delimiter, ...)"));
        };
        let mut out = Vec::new();
        for (i, piece) in it.enumerate() {
            if i > 0 {
                out.extend_from_slice(&delimiter);
            }
            if let Some(bytes) = text(lua, piece)? {
                out.extend_from_slice(&bytes);
            }
        }
        lua.create_string(out)
    })?;
    g.set("strjoin", strjoin.clone())?;
    string_lib.set("join", strjoin)?;

    // `strconcat(...)`: the `..` operator over every argument, so anything `..` refuses is the
    // same error here.
    let strconcat = lua.create_function(|lua, args: MultiValue| {
        let mut out = Vec::new();
        for v in args.iter() {
            match text(lua, v)? {
                Some(bytes) => out.extend_from_slice(&bytes),
                None => {
                    return Err(mlua::Error::runtime(format!(
                        "attempt to concatenate a {} value",
                        v.type_name()
                    )));
                }
            }
        }
        lua.create_string(out)
    })?;
    g.set("strconcat", strconcat.clone())?;
    string_lib.set("concat", strconcat)?;

    // `strreplace(str, find, replace)` → `result, count`. `find` is literal text, never a
    // pattern; an empty one matches nothing.
    g.set(
        "strreplace",
        lua.create_function(|lua, args: MultiValue| {
            let read = |i: usize| args.get(i).map(|v| text(lua, v)).transpose();
            let (Some(s), Some(find), Some(replace)) =
                (read(0)?.flatten(), read(1)?.flatten(), read(2)?.flatten())
            else {
                return Err(usage("Usage: strreplace(str, find, replace)"));
            };
            if find.is_empty() || find.len() > s.len() {
                return Ok((lua.create_string(s)?, 0i64));
            }
            let mut out = Vec::with_capacity(s.len());
            let (mut at, mut count) = (0, 0i64);
            while at < s.len() {
                if s[at..].starts_with(&find) {
                    out.extend_from_slice(&replace);
                    at += find.len();
                    count += 1;
                } else {
                    out.push(s[at]);
                    at += 1;
                }
            }
            Ok((lua.create_string(out)?, count))
        })?,
    )?;

    // `strlenutf8(s)`: characters rather than bytes, counted as every byte that is not a UTF-8
    // continuation byte, so malformed text still gets an answer.
    g.set(
        "strlenutf8",
        lua.create_function(|lua, v: Value| {
            let Some(bytes) = text(lua, &v)? else {
                return Err(usage("Usage: strlenutf8(string)"));
            };
            Ok(bytes.iter().filter(|b| *b & 0xc0 != 0x80).count() as i64)
        })?,
    )?;

    // `strcmputf8i(a, b)` → negative, zero or positive; only the sign means anything.
    g.set(
        "strcmputf8i",
        lua.create_function(|lua, (a, b): (Value, Value)| {
            let (Some(a), Some(b)) = (text(lua, &a)?, text(lua, &b)?) else {
                return Err(usage("Usage: strcmputf8i(string1, string2)"));
            };
            let (mut i, mut j) = (0, 0);
            loop {
                match (i < a.len(), j < b.len()) {
                    (false, false) => return Ok(0i64),
                    (false, true) => return Ok(-1),
                    (true, false) => return Ok(1),
                    (true, true) => {}
                }
                let (ca, ni) = decode(&a, i);
                let (cb, nj) = decode(&b, j);
                let (ca, cb) = (fold(ca), fold(cb));
                if ca != cb {
                    return Ok(i64::from(ca) - i64::from(cb));
                }
                (i, j) = (ni, nj);
            }
        })?,
    )?;

    // `tostringall(...)`: `tostring` applied to every argument, the count preserved — a nil in
    // the middle comes back as the text "nil", not as a hole. Calls the VM's own `tostring`, so a
    // `__tostring` metamethod is honoured.
    g.set(
        "tostringall",
        lua.create_function(|lua, args: MultiValue| {
            let tostring: mlua::Function = lua.globals().get("tostring")?;
            args.into_iter()
                .map(|v| tostring.call::<Value>(v))
                .collect::<mlua::Result<MultiValue>>()
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::raised;
    use crate::script::UiScript;

    /// Every return of a call, `tostring`ed and counted, so a test can pin the count as well as
    /// the values.
    const JOINED: &str = r#"
        function J(...)
            local n = select('#', ...)
            local t = {}
            for i = 1, n do t[i] = tostring((select(i, ...))) end
            return n .. ":" .. table.concat(t, "|", 1, n)
        end
    "#;

    fn joined(s: &UiScript, expr: &str) -> String {
        s.eval::<String>(&format!("return J({expr})")).unwrap()
    }

    #[test]
    fn strsplit_splits_on_any_character_of_the_set_and_honours_the_cap() {
        let s = UiScript::new().unwrap();
        s.run(JOINED).unwrap();
        for (expr, want) in [
            (r#"strsplit(" -", "a b-c")"#, "3:a|b|c"),
            (r#"strsplit(",", "a,b,c,d", 2)"#, "2:a|b,c,d"),
            (r#"strsplit(",", "a,b,c,d", 3)"#, "3:a|b|c,d"),
            (r#"strsplit(",", "a,b,c,d", 1)"#, "1:a,b,c,d"),
            (r#"strsplit(",", "a,b,c,d", -3)"#, "1:a,b,c,d"),
            (r#"strsplit(",", ",a,,")"#, "4:|a||"),
            (r#"strsplit("", "abc")"#, "1:abc"),
            (r#"strsplit(",", "")"#, "1:"),
            // The set is literal characters: none of these is pattern syntax.
            (r#"strsplit("%.]^", "a%b.c]d^e")"#, "5:a|b|c|d|e"),
            (r#"strsplit(":", 12)"#, "1:12"),
            (r#"(","):split("a,b")"#, "2:a|b"),
        ] {
            assert_eq!(joined(&s, expr), want, "{expr}");
        }
        assert!(s.eval::<bool>("return string.split == strsplit").unwrap());
        assert_eq!(
            raised(&s, r#"strsplit(nil, "x")"#),
            r#"Usage: strsplit("separators", str [, pieces])"#
        );
    }

    #[test]
    fn strsplit_keeps_bytes_that_are_not_utf8() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(r#"local a, b = strsplit("\001", "x\255\001\254y") return a == "x\255" and b == "\254y""#)
            .unwrap());
    }

    #[test]
    fn strsplittable_answers_one_array_the_table_library_can_measure() {
        let s = UiScript::new().unwrap();
        s.run(r#"T = strsplittable(",", "a,b,c", 2)"#).unwrap();
        assert_eq!(s.eval::<i64>("return table.getn(T)").unwrap(), 2);
        assert_eq!(
            s.eval::<String>("return T[1] .. '/' .. T[2]").unwrap(),
            "a/b,c"
        );
        assert_eq!(
            raised(&s, r#"strsplittable(",", {})"#),
            r#"Usage: strsplittable("separators", str [, pieces])"#
        );
    }

    #[test]
    fn strjoin_keeps_its_delimiters_lined_up_around_a_hole() {
        let s = UiScript::new().unwrap();
        for (expr, want) in [
            (r#"strjoin(",", "a", "b", "c")"#, "a,b,c"),
            (r#"strjoin(",", "a", nil, "c")"#, "a,,c"),
            (r#"strjoin(",", "a", {}, true, 3)"#, "a,,,3"),
            (r#"strjoin(",")"#, ""),
            (r#"strjoin(1, "a", "b")"#, "a1b"),
            (r#"strjoin(",", nil, nil)"#, ","),
            (r#"(", "):join("x", "y")"#, "x, y"),
        ] {
            assert_eq!(
                s.eval::<String>(&format!("return {expr}")).unwrap(),
                want,
                "{expr}"
            );
        }
        assert!(s.eval::<bool>("return string.join == strjoin").unwrap());
        assert_eq!(
            raised(&s, r#"strjoin(nil, "a")"#),
            "Usage: strjoin(delimiter, ...)"
        );
    }

    #[test]
    fn strconcat_takes_strings_and_numbers_and_refuses_the_rest() {
        let s = UiScript::new().unwrap();
        assert_eq!(s.eval::<String>("return strconcat()").unwrap(), "");
        assert_eq!(
            s.eval::<String>(r#"return strconcat("a", "b", 1)"#)
                .unwrap(),
            "ab1"
        );
        assert!(!s
            .eval::<bool>(r#"return (pcall(strconcat, "a", nil))"#)
            .unwrap());
        assert!(s.eval::<bool>("return string.concat == strconcat").unwrap());
    }

    #[test]
    fn strreplace_is_literal_and_answers_the_count() {
        let s = UiScript::new().unwrap();
        s.run(JOINED).unwrap();
        for (expr, want) in [
            (r#"strreplace("a.b.c", ".", "-")"#, "2:a-b-c|2"),
            (r#"strreplace("hello world", "o", "0")"#, "2:hell0 w0rld|2"),
            (r#"strreplace("abc", "", "x")"#, "2:abc|0"),
            (r#"strreplace("abc", "z", "x")"#, "2:abc|0"),
            // The replacement is literal too: `%1` is two characters, not a capture.
            (r#"strreplace("aaa", "aa", "%1")"#, "2:%1a|1"),
        ] {
            assert_eq!(joined(&s, expr), want, "{expr}");
        }
        assert_eq!(
            raised(&s, r#"strreplace("a", "b")"#),
            "Usage: strreplace(str, find, replace)"
        );
    }

    #[test]
    fn strlenutf8_counts_characters() {
        let s = UiScript::new().unwrap();
        for (expr, want) in [
            (r#"strlenutf8("abc")"#, 3),
            (r#"strlenutf8("\195\132rger")"#, 5),
            (r#"strlenutf8("\228\184\173\230\150\135")"#, 2),
            (r#"strlenutf8("")"#, 0),
        ] {
            assert_eq!(
                s.eval::<i64>(&format!("return {expr}")).unwrap(),
                want,
                "{expr}"
            );
        }
        assert_eq!(raised(&s, "strlenutf8(nil)"), "Usage: strlenutf8(string)");
    }

    #[test]
    fn strcmputf8i_folds_ascii_latin1_and_cyrillic() {
        let s = UiScript::new().unwrap();
        for (expr, want) in [
            (r#"strcmputf8i("Thrall", "thrall")"#, 0),
            (r#"strcmputf8i("\195\132rger", "\195\164rger")"#, 0),
            // Cyrillic "аб" against "АБ", and "ё" against "Ё".
            (r#"strcmputf8i("\208\176\208\177", "\208\144\208\145")"#, 0),
            (r#"strcmputf8i("\209\145", "\208\129")"#, 0),
            (r#"strcmputf8i("\197\147", "\197\146")"#, 0),
            (r#"strcmputf8i("", "")"#, 0),
        ] {
            assert_eq!(
                s.eval::<i64>(&format!("return {expr}")).unwrap(),
                want,
                "{expr}"
            );
        }
        assert!(s
            .eval::<bool>(r#"return strcmputf8i("abc", "abd") < 0"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return strcmputf8i("b", "A") > 0"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return strcmputf8i("abc", "ab") > 0"#)
            .unwrap());
        assert!(s
            .eval::<bool>(r#"return strcmputf8i("ab", "abc") < 0"#)
            .unwrap());
    }

    #[test]
    fn tostringall_keeps_the_count_and_spells_a_hole() {
        let s = UiScript::new().unwrap();
        s.run(JOINED).unwrap();
        assert_eq!(
            joined(&s, "tostringall(1, nil, true, 'x')"),
            "4:1|nil|true|x"
        );
        assert_eq!(joined(&s, "tostringall()"), "0:");
        assert!(s
            .eval::<bool>(
                "local a, b = tostringall(1, nil) return type(a) == 'string' and b == 'nil'"
            )
            .unwrap());
    }
}

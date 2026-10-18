//! The frame object model (`0x701bd0`).

use super::common::script;

#[test]
fn create_frame_publishes_global_and_names_resolve() {
    let s = script();
    s.run(
        r#"
        local p = CreateFrame("Frame", "ParentF")
        local c = CreateFrame("Frame", "ChildF", p)
        assert(ParentF == p, "named frame auto-publishes to _G")
        assert(getglobal("ParentF") == p, "getglobal resolves the published name")
        assert(p:GetName() == "ParentF")
        assert(c:GetParent() == p, "GetParent returns the parent wrapper")
        assert(c:GetParent():GetName() == "ParentF")
    "#,
    )
    .unwrap();
}

#[test]
fn wrapper_identity_is_stable_across_lookups() {
    let s = script();
    let same: bool = s
        .eval(
            r#"
        local p = CreateFrame("Frame", "IdF")
        local c = CreateFrame("Frame", nil, p)
        -- GetParent twice, and the _G publish, must all be the SAME table (cached wrapper).
        return (c:GetParent() == c:GetParent()) and (c:GetParent() == p) and (IdF == p)
    "#,
        )
        .unwrap();
    assert!(same, "wrapper identity must be cached/stable");
}

#[test]
fn non_overwriting_named_publish() {
    let s = script();
    let ok: bool = s
        .eval(
            r#"
        local a = CreateFrame("Frame", "Dup")
        local b = CreateFrame("Frame", "Dup")   -- same name; must NOT overwrite _G
        return (Dup == a) and (a ~= b)
    "#,
        )
        .unwrap();
    assert!(ok);
}

/// `EnumerateFrames` walks the global frame list newest to oldest, and nothing else: the
/// reference's `[0xcf0bd8]+0xcc4` holds the frame linked last and each frame's `+0x308` the one it
/// displaced (`0x7646a0`), so the walk starts at the newest and ends on the sentinel.
#[test]
fn enumerate_frames_walks_every_frame_newest_first() {
    let s = script();
    s.run(
        r#"
        local a = CreateFrame("Frame", "EnumA")
        local b = CreateFrame("Frame", "EnumB", a)
        local c = CreateFrame("Frame")              -- anonymous, and hidden
        c:Hide()
        -- The three newest, in reverse creation order.
        local first = EnumerateFrames()
        assert(first == c, "the newest frame heads the list, named or not, shown or not")
        assert(EnumerateFrames(first) == b, "then the one created before it")
        assert(EnumerateFrames(b) == a, "and the one before that")
        -- The whole walk terminates, visits each frame once, and reaches the three above.
        local seen, n, f = {}, 0, EnumerateFrames()
        while f do
            assert(not seen[f], "a frame is visited once")
            seen[f] = 1
            n = n + 1
            assert(n < 10000, "the walk terminates")
            f = EnumerateFrames(f)
        end
        assert(seen[a] and seen[b] and seen[c], "every frame is in the list")
        assert(n >= 3, "and the count is the whole arena, not just these")
    "#,
    )
    .unwrap();
}

/// A region is not a frame, and the two rejections carry the reference's own wording
/// (`0x872f08`/`0x872ecc`, raised through `luaL_error 0x6f4940`); any non-table argument is not a
/// rejection at all — the only type test is `lua_type(L, 1) == LUA_TTABLE`, so it starts over.
#[test]
fn enumerate_frames_rejects_a_non_frame_and_restarts_on_a_non_table() {
    let s = script();
    let restart: bool = s
        .eval(
            r#"
        local f = CreateFrame("Frame", "EnumRestart")
        -- A number, a string and a boolean all fall through to the head of the list.
        return EnumerateFrames(7) == f and EnumerateFrames("f") == f
               and EnumerateFrames(true) == f
    "#,
        )
        .unwrap();
    assert!(restart, "a non-table argument restarts the walk");

    let plain = s
        .eval::<bool>(r#"return EnumerateFrames({}) ~= nil"#)
        .unwrap_err()
        .to_string();
    assert!(
        plain.contains("Couldn't find 'this' in current object"),
        "a table with no object behind it raises the reference's first message: {plain}"
    );
    let region = s
        .eval::<bool>(
            r#"
        local f = CreateFrame("Frame", "EnumRegionOwner")
        local t = f:CreateTexture()
        return EnumerateFrames(t) ~= nil
    "#,
        )
        .unwrap_err()
        .to_string();
    assert!(
        region.contains("Wrong current object type, expected frame"),
        "a region raises the reference's second message: {region}"
    );
}

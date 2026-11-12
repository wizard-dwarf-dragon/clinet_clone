//! Object pools: `ObjectPoolMixin` and the frame, texture, mask-texture and font-string pools
//! over it, and the frame and font-string pool collections. The Lua is `lua/pools.lua`.
//!
//! pfUI needs it at **module-load** time: `modules/tooltip.lua:217` creates its buff-icon pool at
//! file scope, so a missing `CreateTexturePool` aborted the rest of the tooltip module and left
//! `pfUI.tooltip:Update` undefined. A canvas map pools a frame per pin and a FontString per label
//! the same way.
//!
//! One shape looks wrong and is not: the active objects are the **keys** of `activeObjects`, so
//! `for icon in pool:EnumerateActive() do` binds `icon` to the object, which is how pfUI walks it
//! (`modules/tooltip.lua:228`). The later clients' secured and unsecured constructor pairs are one
//! function each here, since this client has no taint.

use mlua::Lua;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(include_str!("lua/pools.lua"))
        .set_name("benilla:classic_api/pools.lua")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// Acquire/release/reuse, including the second return that says whether the object was newly
    /// created — the signal a caller uses to decide whether it still needs to build the object's
    /// children.
    #[test]
    fn a_released_object_is_the_one_handed_back_next() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"made = 0
               pool = CreateObjectPool(function() made = made + 1 return { id = made } end)
               a, newA = pool:Acquire()
               b, newB = pool:Acquire()"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<(i64, bool, bool)>("return made, newA, newB")
                .unwrap(),
            (2, true, true)
        );
        assert_eq!(s.eval::<i64>("return pool:GetNumActive()").unwrap(), 2);

        // Release `a`, then acquire: the same object comes back, nothing new is made, and the
        // second return now says "recycled".
        assert_eq!(
            s.eval::<(bool, bool, i64, bool)>(
                "local ok = pool:Release(a) \
                 local c, newC = pool:Acquire() \
                 return ok, c == a, made, newC"
            )
            .unwrap(),
            (true, true, 2, false)
        );
    }

    /// Releasing something that is not active answers false rather than corrupting the active
    /// count.
    #[test]
    fn a_double_release_is_false_and_leaves_the_count_alone() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"pool = CreateObjectPool(function() return {} end)
               obj = pool:Acquire()
               first = pool:Release(obj)
               second = pool:Release(obj)"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<(bool, bool, i64)>("return first, second, pool:GetNumActive()")
                .unwrap(),
            (true, false, 0)
        );
        assert!(!s.eval::<bool>("return pool:IsActive(obj)").unwrap());
    }

    /// pfUI's own loop (`modules/tooltip.lua:228`): `for icon in pool:EnumerateActive()`. The
    /// objects are the table's *keys*, so the single loop variable is the object — a version that
    /// stored them as array values would bind nil here and break the loop silently.
    #[test]
    fn enumerate_active_binds_the_object_to_the_single_loop_variable() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"pool = CreateObjectPool(function() return { tag = "obj" } end)
               for i = 1, 3 do pool:Acquire() end
               seen, tags = 0, 0
               for icon in pool:EnumerateActive() do
                 seen = seen + 1
                 if type(icon) == "table" and icon.tag == "obj" then tags = tags + 1 end
               end"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<(i64, i64)>("return seen, tags").unwrap(),
            (3, 3),
            "all three visited, and each loop variable really is the object"
        );
    }

    #[test]
    fn release_all_empties_the_active_set_and_runs_the_resetter_on_each() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"resets = 0
               pool = CreateObjectPool(function() return {} end,
                                       function(_, obj) resets = resets + 1 end)
               for i = 1, 3 do pool:Acquire() end
               pool:ReleaseAll()"#,
        )
        .unwrap();
        // 3 on creation + 3 on release: the resetter runs on both edges.
        assert_eq!(
            s.eval::<(i64, i64)>("return pool:GetNumActive(), resets")
                .unwrap(),
            (0, 6)
        );
    }

    /// pfUI's actual `CreateTexturePool` call shape (`modules/mapreveal.lua:37`), nil sub-layer and
    /// nil template included. The factory must produce a real Texture off the given parent.
    #[test]
    fn a_texture_pool_makes_real_textures_off_its_parent() {
        let s = UiScript::new().unwrap();
        s.run(
            r#"host = CreateFrame("Frame", "PoolHost", UIParent)
               pool = CreateTexturePool(host, "BORDER", nil, nil, function(_, tex) tex:Hide() end)
               tex = pool:Acquire()"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<String>("return tex:GetObjectType()").unwrap(),
            "Texture"
        );
        // The default resetter hides and unanchors, used when none is given.
        s.run(
            r#"bare = CreateTexturePool(host, "ARTWORK")
               t2 = bare:Acquire()"#,
        )
        .unwrap();
        assert_eq!(
            s.eval::<Option<i64>>("return t2:IsShown()").unwrap(),
            None,
            "TexturePool_HideAndClearAnchors is the default resetter"
        );
    }

    /// A capacity caps the active count; the reset function hears `new` on the made object.
    #[test]
    fn capacity_and_the_new_flag_reach_the_reset_function() {
        let s = UiScript::new().unwrap();
        s.run(
            "flags = '' p = CreateObjectPool(function() return {} end, \
                 function(_, o, new) flags = flags .. tostring(new) .. ';' end, 1) \
             a = p:Acquire() b, made = p:Acquire() p:Release(a)",
        )
        .unwrap();
        assert_eq!(
            s.eval::<(Option<bool>, bool, String)>("return b, made, flags")
                .unwrap(),
            (None, false, "true;nil;".to_string())
        );
    }

    /// A frame pool collection keeps a pool per template and specialization, acquires from the
    /// named one, and finds the pool an object came from on release.
    #[test]
    fn frame_pool_collection() {
        let s = UiScript::new().unwrap();
        s.run(
            "host = CreateFrame('Frame', 'CollHost', UIParent) \
             c = CreateFramePoolCollection() \
             p1, new1 = c:GetOrCreatePool('Frame', host, nil) \
             p2, new2 = c:GetOrCreatePool('Frame', host, nil) \
             spec = function(f) f.special = true end \
             c:CreatePool('Button', host, nil, nil, nil, spec) \
             f = c:Acquire(nil) b = c:Acquire(nil, spec)",
        )
        .unwrap();
        assert_eq!(
            s.eval::<(bool, bool, bool, i64, bool)>(
                "return new1, new2, p1 == p2, c:GetNumActive(), b.special == true"
            )
            .unwrap(),
            (true, false, true, 2, true)
        );
        assert_eq!(
            s.eval::<String>("return b:GetObjectType()").unwrap(),
            "Button"
        );
        assert!(s.run("c:CreatePool('Frame', host, nil)").is_err());
        let n: i64 = s
            .eval("local n = 0 for o in c:EnumerateActive() do n = n + 1 end return n")
            .unwrap();
        assert_eq!(n, 2);
        assert!(s.eval::<bool>("return c:Release(b)").unwrap());
        assert_eq!(s.eval::<i64>("return c:GetNumActive()").unwrap(), 1);
        assert_eq!(
            s.eval::<i64>("local n = 0 for o in IteratePools(p1) do n = n + 1 end return n")
                .unwrap(),
            1
        );
        s.run("c:ReleaseAll()").unwrap();
        assert_eq!(s.eval::<i64>("return c:GetNumActive()").unwrap(), 0);
    }
}

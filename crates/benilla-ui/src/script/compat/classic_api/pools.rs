//! ClassicAPI's backport of modern WoW's object pools (`SharedXML/Pools.lua`): `ObjectPoolMixin`,
//! `CreateObjectPool`, `TexturePoolMixin`, `CreateTexturePool`.
//!
//! Pure Lua bookkeeping over two tables — no client state, nothing to feed — so this is the
//! upstream's own structure written as a chunk, on top of the `CreateFromMixins` that
//! `lua_ext.rs` already provides.
//!
//! pfUI needs it at **module-load** time: `modules/tooltip.lua:217` creates its buff-icon pool at
//! file scope, so the missing global aborted the rest of the tooltip module — which is also what
//! left `pfUI.tooltip:Update` undefined and made the tooltip raise on hover. One missing global,
//! two reported errors.
//!
//! **Lua 5.0** (`script/lua50.rs`): `table.getn` rather than `#`, since that is the length operator
//! 1.12's Lua actually has. `pairs`/`next`/`ipairs` are all present and used as upstream does.
//!
//! The one shape worth stating, because it looks wrong and is not: `EnumerateActive` returns
//! `pairs(self.activeObjects)`, and `activeObjects` is keyed **by the object** with `true` as the
//! value. So `for icon in pool:EnumerateActive() do` binds `icon` to the *key* — the object — which
//! is exactly how pfUI iterates it (`modules/tooltip.lua:228`). A "tidier" version storing objects
//! as array values would break that loop silently.
//!
//! `CreateFramePool` and `CreateFontStringPool` are now built too, over the same mixin and their
//! own factories — a canvas map pools a frame per pin and a FontString per label, and both call
//! them at file scope the way pfUI calls `CreateTexturePool`.

use mlua::Lua;

const POOLS: &str = r#"
ObjectPoolMixin = {}

function ObjectPoolMixin:OnLoad(creationFunc, resetterFunc)
    self.creationFunc = creationFunc
    self.resetterFunc = resetterFunc
    self.activeObjects = {}
    self.inactiveObjects = {}
    self.numActiveObjects = 0
end

-- Returns the object and whether it was *newly created*, as upstream's second return does. A
-- recycled object is reset by `Release`, not here; a fresh one is reset on creation so a caller
-- sees the same starting state either way.
function ObjectPoolMixin:Acquire()
    local n = table.getn(self.inactiveObjects)
    if n > 0 then
        local obj = self.inactiveObjects[n]
        self.inactiveObjects[n] = nil
        self.activeObjects[obj] = true
        self.numActiveObjects = self.numActiveObjects + 1
        return obj, false
    end
    local obj = self.creationFunc(self)
    if self.resetterFunc then
        self.resetterFunc(self, obj)
    end
    self.activeObjects[obj] = true
    self.numActiveObjects = self.numActiveObjects + 1
    return obj, true
end

-- Answers whether it actually released, so a double-release is a false rather than a corrupted
-- count — upstream's own guard.
function ObjectPoolMixin:Release(obj)
    if not self:IsActive(obj) then return false end
    self.inactiveObjects[table.getn(self.inactiveObjects) + 1] = obj
    self.activeObjects[obj] = nil
    self.numActiveObjects = self.numActiveObjects - 1
    if self.resetterFunc then
        self.resetterFunc(self, obj)
    end
    return true
end

function ObjectPoolMixin:ReleaseAll()
    for obj in pairs(self.activeObjects) do
        self:Release(obj)
    end
end

function ObjectPoolMixin:IsActive(obj)
    return self.activeObjects[obj] ~= nil
end

function ObjectPoolMixin:GetNumActive()
    return self.numActiveObjects
end

-- Keyed by the object, so the loop variable is the object. See this module's header.
function ObjectPoolMixin:EnumerateActive()
    return pairs(self.activeObjects)
end

function ObjectPoolMixin:EnumerateInactive()
    return ipairs(self.inactiveObjects)
end

function ObjectPoolMixin:GetNextActive(current)
    return next(self.activeObjects, current)
end

function ObjectPoolMixin:GetNextInactive(current)
    return next(self.inactiveObjects, current)
end

function CreateObjectPool(creationFunc, resetterFunc)
    local pool = CreateFromMixins(ObjectPoolMixin)
    pool:OnLoad(creationFunc, resetterFunc)
    return pool
end

TexturePoolMixin = CreateFromMixins(ObjectPoolMixin)

-- 1.12's `CreateTexture(name, layer, inherits)` takes no sub-layer
-- (`object/events_regions.rs:121`), so `subLayer` is accepted and ignored rather than passed to a
-- parameter that does not exist. pfUI's only call passes nil for it anyway
-- (`modules/mapreveal.lua:37`).
local function TexturePoolFactory(pool)
    return pool.parent:CreateTexture(nil, pool.layer, pool.textureTemplate)
end

function TexturePoolMixin:OnLoad(parent, layer, subLayer, textureTemplate, resetterFunc)
    ObjectPoolMixin.OnLoad(self, TexturePoolFactory, resetterFunc)
    self.parent = parent
    self.layer = layer
    self.subLayer = subLayer
    self.textureTemplate = textureTemplate
end

function TexturePool_HideAndClearAnchors(pool, texture)
    texture:Hide()
    texture:ClearAllPoints()
end

function CreateTexturePool(parent, layer, subLayer, textureTemplate, resetterFunc)
    local pool = CreateFromMixins(TexturePoolMixin)
    pool:OnLoad(parent, layer, subLayer, textureTemplate or "",
                resetterFunc or TexturePool_HideAndClearAnchors)
    return pool
end

FramePoolMixin = CreateFromMixins(ObjectPoolMixin)

-- Upstream names its frames `<parentName>-<frameType>-<n>`, which matters: a pooled frame has to
-- be reachable by name for a template's own `$parent` children to resolve. An anonymous parent
-- leaves the pooled frames anonymous too, which is also upstream's behaviour.
local function FramePoolFactory(pool)
    pool.numFrames = (pool.numFrames or 0) + 1
    local name = nil
    if pool.parent and pool.parent.GetName and pool.parent:GetName() then
        name = pool.parent:GetName() .. "-" .. (pool.frameType or "Frame") .. "-" .. pool.numFrames
    end
    return CreateFrame(pool.frameType or "Frame", name, pool.parent, pool.frameTemplate)
end

function FramePoolMixin:OnLoad(frameType, parent, frameTemplate, resetterFunc, forbidden)
    ObjectPoolMixin.OnLoad(self, FramePoolFactory, resetterFunc)
    self.frameType = frameType
    self.parent = parent
    self.frameTemplate = frameTemplate
    self.forbidden = forbidden
end

function FramePool_Hide(pool, frame)
    frame:Hide()
end

function FramePool_HideAndClearAnchors(pool, frame)
    frame:Hide()
    frame:ClearAllPoints()
end

function CreateFramePool(frameType, parent, frameTemplate, resetterFunc, forbidden)
    local pool = CreateFromMixins(FramePoolMixin)
    pool:OnLoad(frameType or "Frame", parent, frameTemplate,
                resetterFunc or FramePool_HideAndClearAnchors, forbidden)
    return pool
end

FontStringPoolMixin = CreateFromMixins(ObjectPoolMixin)

-- 1.12's `CreateFontString(name, layer, inherits)` takes no sub-layer either, so `subLayer` is
-- kept on the pool and not passed, exactly as `TexturePoolFactory` above does.
local function FontStringPoolFactory(pool)
    return pool.parent:CreateFontString(nil, pool.layer, pool.fontStringTemplate)
end

function FontStringPoolMixin:OnLoad(parent, layer, subLayer, fontStringTemplate, resetterFunc)
    ObjectPoolMixin.OnLoad(self, FontStringPoolFactory, resetterFunc)
    self.parent = parent
    self.layer = layer
    self.subLayer = subLayer
    self.fontStringTemplate = fontStringTemplate
end

function FontStringPool_HideAndClearAnchors(pool, fontString)
    fontString:Hide()
    fontString:ClearAllPoints()
end

function CreateFontStringPool(parent, layer, subLayer, fontStringTemplate, resetterFunc)
    local pool = CreateFromMixins(FontStringPoolMixin)
    pool:OnLoad(parent, layer, subLayer, fontStringTemplate or "",
                resetterFunc or FontStringPool_HideAndClearAnchors)
    return pool
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.load(POOLS).set_name("classic_api/pools").exec()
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

    /// Upstream's own guard: releasing something that is not active answers false rather than
    /// corrupting the active count.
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
        // 3 on creation + 3 on release: the resetter runs on both edges, as upstream's does.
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
        // The default resetter is the upstream's hide-and-unanchor, used when none is given.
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
}

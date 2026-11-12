-- Object pools of the later clients: a pool hands out objects and takes them back for reuse, so
-- a list that grows and shrinks does not make a frame per row every time it is filled.
--
-- A pool is made with a create function and a reset function. `Acquire()` answers an object and
-- whether it was made by this call; a made object is reset once with `new` set before it is
-- handed out, and every released one is reset again. A pool made with a capacity answers nil
-- when that many are out. The active objects are the keys of `activeObjects`, so a `pairs` walk
-- (or `EnumerateActive`) binds the object to the loop's first variable.
--
-- A pool collection keeps one pool per template (and specialization) and finds the pool an
-- object came from when it is released.

local remove = table.remove

ObjectPoolMixin = {}

function ObjectPoolMixin:Init(createFunc, resetFunc, capacity)
    self.createFunc = createFunc
    self.resetFunc = resetFunc
    self.activeObjects = {}
    self.inactiveObjects = {}
    self.numActiveObjects = 0
    self.capacity = capacity or math.huge
end

-- The older spelling of `Init`, without a capacity.
function ObjectPoolMixin:OnLoad(createFunc, resetFunc)
    self:Init(createFunc, resetFunc)
end

function ObjectPoolMixin:Acquire()
    if self.numActiveObjects >= self.capacity then
        return nil, false
    end
    local object = remove(self.inactiveObjects)
    local new = object == nil
    if new then
        object = self.createFunc(self)
        if type(object) ~= "table" then
            error("ObjectPoolMixin:Acquire: the create function must answer a table", 2)
        end
        if self.resetFunc then
            self.resetFunc(self, object, true)
        end
    end
    self.activeObjects[object] = true
    self.numActiveObjects = self.numActiveObjects + 1
    return object, new
end

-- Answers whether the object was active. Releasing one that is not is reported through the
-- error handler, unless the caller said it may not be there.
function ObjectPoolMixin:Release(object, canFailToFindObject)
    local active = self.activeObjects[object] ~= nil
    if not active then
        if not canFailToFindObject then
            assertsafe(false, "Attempted to release an object that is not active in this pool: %s", tostring(object))
        end
        return false
    end
    if self.resetFunc then
        self.resetFunc(self, object)
    end
    self.activeObjects[object] = nil
    self.numActiveObjects = self.numActiveObjects - 1
    self.inactiveObjects[#self.inactiveObjects + 1] = object
    return true
end

function ObjectPoolMixin:ReleaseAll()
    local out = {}
    for object in pairs(self.activeObjects) do
        out[#out + 1] = object
    end
    for _, object in ipairs(out) do
        self:Release(object)
    end
end

function ObjectPoolMixin:EnumerateActive()
    return pairs(self.activeObjects)
end

function ObjectPoolMixin:GetNextActive(current)
    return next(self.activeObjects, current)
end

function ObjectPoolMixin:EnumerateInactive()
    return ipairs(self.inactiveObjects)
end

function ObjectPoolMixin:GetNextInactive(current)
    return next(self.inactiveObjects, current)
end

function ObjectPoolMixin:IsActive(object)
    return self.activeObjects[object] ~= nil
end

function ObjectPoolMixin:DoesObjectBelongToPool(object)
    if self.activeObjects[object] then
        return true
    end
    for _, candidate in ipairs(self.inactiveObjects) do
        if candidate == object then
            return true
        end
    end
    return false
end

function ObjectPoolMixin:GetNumActive()
    return self.numActiveObjects
end

function ObjectPoolMixin:Dump()
    for object in self:EnumerateActive() do
        DEFAULT_CHAT_FRAME:AddMessage(tostring(object))
    end
end

-- Reset functions for regions.
function Pool_HideAndClearAnchors(_, region)
    region:Hide()
    region:ClearAllPoints()
end

function Pool_HideAndSetToDefaults(_, region)
    if region.SetToDefaults then
        region:SetToDefaults()
    else
        region:ClearAllPoints()
    end
    region:Hide()
end

FramePool_Hide = function(_, frame)
    frame:Hide()
end
FramePool_HideAndClearAnchors = Pool_HideAndClearAnchors
TexturePool_HideAndClearAnchors = Pool_HideAndClearAnchors
FontStringPool_HideAndClearAnchors = Pool_HideAndClearAnchors

function ActorPool_HideAndClearModel(_, actor)
    actor:ClearModel()
    actor:Hide()
end

local function newPool(mixin, createFunc, resetFunc, capacity)
    local pool = CreateFromMixins(mixin)
    pool:Init(createFunc, resetFunc, capacity)
    return pool
end

function CreateObjectPool(createFunc, resetFunc, capacity)
    return newPool(ObjectPoolMixin, createFunc, resetFunc or nop, capacity)
end

-- Region pools also answer the template their objects are made from.
local function regionPool(mixin, template, createFunc, resetFunc, capacity)
    local pool = newPool(mixin, createFunc, resetFunc or Pool_HideAndClearAnchors, capacity)
    pool.template = template
    return pool
end

local function templateOf(pool)
    return pool.template
end

-- A frame specialization: a function run on each new frame, or a table of mixins whose
-- script-named members become the frame's scripts.
local function postCreateFor(specialization)
    if type(specialization) == "function" then
        return specialization
    elseif type(specialization) == "table" then
        return function(frame)
            FrameUtil.SpecializeFrameWithMixins(frame, specialization)
        end
    end
end

FramePoolMixin = CreateFromMixins(ObjectPoolMixin)
FramePoolMixin.GetTemplate = templateOf

-- A pooled frame of a named parent is named `<parent>-<frameType>-<n>`, so a template's `$parent`
-- children resolve to names of their own. A nameless parent gives nameless frames.
local function makeFrame(pool)
    pool.numFrames = (pool.numFrames or 0) + 1
    local parent = pool.parent
    local name
    local parentName = parent and parent.GetName and parent:GetName()
    if parentName then
        name = parentName .. "-" .. pool.frameType .. "-" .. pool.numFrames
    end
    local frame = CreateFrame(pool.frameType, name, parent, pool.frameTemplate)
    if pool.postCreate then
        pool.postCreate(frame)
    end
    return frame
end

-- The older spelling: (frameType, parent, template, resetFunc, forbidden).
function FramePoolMixin:OnLoad(frameType, parent, frameTemplate, resetFunc, forbidden)
    ObjectPoolMixin.Init(self, makeFrame, resetFunc)
    self.frameType = frameType or "Frame"
    self.parent = parent
    self.frameTemplate = frameTemplate
    self.template = frameTemplate
    self.forbidden = forbidden
end

-- `forbidden` makes ordinary frames: this client has no forbidden ones.
function CreateFramePool(frameType, parent, template, resetFunc, forbidden, postCreate, capacity)
    local pool = regionPool(FramePoolMixin, template, makeFrame, resetFunc, capacity)
    pool.frameType = frameType or "Frame"
    pool.parent = parent
    pool.frameTemplate = template
    pool.forbidden = forbidden
    pool.postCreate = postCreate
    return pool
end

TexturePoolMixin = CreateFromMixins(ObjectPoolMixin)
TexturePoolMixin.GetTemplate = templateOf

-- `CreateTexture` takes the sub-level as its fourth argument; it is passed on as given.
local function makeTexture(pool)
    return pool.parent:CreateTexture(nil, pool.layer, pool.textureTemplate, pool.subLayer)
end

function TexturePoolMixin:OnLoad(parent, layer, subLayer, textureTemplate, resetFunc)
    ObjectPoolMixin.Init(self, makeTexture, resetFunc)
    self.parent, self.layer, self.subLayer = parent, layer, subLayer
    self.textureTemplate = textureTemplate
    self.template = textureTemplate
end

function CreateTexturePool(parent, layer, subLayer, template, resetFunc, capacity)
    local pool = regionPool(TexturePoolMixin, template, makeTexture, resetFunc, capacity)
    pool.parent, pool.layer, pool.subLayer = parent, layer, subLayer
    pool.textureTemplate = template
    return pool
end

local function makeMaskTexture(pool)
    return pool.parent:CreateMaskTexture(nil, pool.layer, pool.textureTemplate, pool.subLayer)
end

function CreateMaskTexturePool(parent, layer, subLayer, template, resetFunc, capacity)
    local pool = regionPool(TexturePoolMixin, template, makeMaskTexture, resetFunc, capacity)
    pool.parent, pool.layer, pool.subLayer = parent, layer, subLayer
    pool.textureTemplate = template
    return pool
end

FontStringPoolMixin = CreateFromMixins(ObjectPoolMixin)
FontStringPoolMixin.GetTemplate = templateOf

local function makeFontString(pool)
    return pool.parent:CreateFontString(nil, pool.layer, pool.fontStringTemplate, pool.subLayer)
end

function FontStringPoolMixin:OnLoad(parent, layer, subLayer, fontStringTemplate, resetFunc)
    ObjectPoolMixin.Init(self, makeFontString, resetFunc)
    self.parent, self.layer, self.subLayer = parent, layer, subLayer
    self.fontStringTemplate = fontStringTemplate
    self.template = fontStringTemplate
end

function CreateFontStringPool(parent, layer, subLayer, template, resetFunc, capacity)
    local pool = regionPool(FontStringPoolMixin, template, makeFontString, resetFunc, capacity)
    pool.parent, pool.layer, pool.subLayer = parent, layer, subLayer
    pool.fontStringTemplate = template
    return pool
end

-- Model scene actors do not exist in this client; a pool of them refuses to make one.
function CreateActorPool(parent, template, resetFunc, capacity)
    return regionPool(ObjectPoolMixin, template, function()
        error("CreateActorPool: this client has no model scene actors", 2)
    end, resetFunc or ActorPool_HideAndClearModel, capacity)
end

-- The later clients split every constructor into a secured and an unsecured spelling. This
-- client has no taint, so each pair is one function.
CreateSecureObjectPool = CreateObjectPool
CreateUnsecuredObjectPool = CreateObjectPool
CreateSecureFramePool = CreateFramePool
CreateSecureTexturePool = CreateTexturePool
CreateUnsecuredTexturePool = CreateTexturePool
CreateSecureFontStringPool = CreateFontStringPool
CreateUnsecuredFontStringPool = CreateFontStringPool
CreateSecureMaskTexturePool = CreateMaskTexturePool
CreateUnsecuredMaskTexturePool = CreateMaskTexturePool
CreateSecureActorPool = CreateActorPool

-- (frameType, parent, template, resetFunc, capacity): the unsecured frame pool takes no
-- `forbidden` and no post-create function.
function CreateUnsecuredFramePool(frameType, parent, template, resetFunc, capacity)
    return CreateFramePool(frameType, parent, template, resetFunc, nil, nil, capacity)
end

function CreateUnsecuredRegionPoolInstance(template, createFunc, resetFunc, capacity)
    return regionPool(ObjectPoolMixin, template, createFunc, resetFunc, capacity)
end

-- ── pool collections ───────────────────────────────────────────────────────────────────────────

local function poolKey(template, specialization)
    return tostring(template) .. tostring(specialization)
end

PoolCollectionMixin = {}

function PoolCollectionMixin:Init()
    self.pools = {}
end

function PoolCollectionMixin:GetPoolByKey(key)
    return self.pools[key]
end

function PoolCollectionMixin:SetPool(key, pool)
    self.pools[key] = pool
end

function PoolCollectionMixin:HasPool(key)
    return self.pools[key] ~= nil
end

function PoolCollectionMixin:GetPool(template, specialization)
    return self.pools[poolKey(template, specialization)]
end

function PoolCollectionMixin:Acquire(template, specialization)
    local pool = self:GetPool(template, specialization)
    if not pool then
        error(string.format("PoolCollection:Acquire: no pool for template '%s'", tostring(template)), 2)
    end
    return pool:Acquire()
end

function PoolCollectionMixin:ReleaseAllByTemplate(template, specialization)
    local pool = self:GetPool(template, specialization)
    if pool then
        pool:ReleaseAll()
    end
end

function PoolCollectionMixin:EnumerateActiveByTemplate(template, specialization)
    local pool = self:GetPool(template, specialization)
    if pool then
        return pool:EnumerateActive()
    end
    return nop
end

function PoolCollectionMixin:GetNumActive()
    local total = 0
    for _, pool in pairs(self.pools) do
        total = total + pool:GetNumActive()
    end
    return total
end

function PoolCollectionMixin:Release(object)
    for _, pool in pairs(self.pools) do
        if pool:Release(object, true) then
            return true
        end
    end
    assertsafe(false, "Attempted to release an object that no pool of this collection holds: %s", tostring(object))
    return false
end

function PoolCollectionMixin:DoesObjectBelongToPool(object)
    for _, pool in pairs(self.pools) do
        if pool:DoesObjectBelongToPool(object) then
            return true
        end
    end
    return false
end

function PoolCollectionMixin:ReleaseAll()
    for _, pool in pairs(self.pools) do
        pool:ReleaseAll()
    end
end

-- Every active object of every pool. Each step answers the object alone.
function PoolCollectionMixin:EnumerateActive()
    local key, pool = next(self.pools)
    local current
    return function()
        while pool do
            current = pool:GetNextActive(current)
            if current ~= nil then
                return current
            end
            key, pool = next(self.pools, key)
        end
        return nil
    end
end

function PoolCollectionMixin:Dump()
    for object in self:EnumerateActive() do
        DEFAULT_CHAT_FRAME:AddMessage(tostring(object))
    end
end

-- Pools are made from an argument record; `keyOf(args)` and `makePool(args)` are the collection
-- kind's own.
function PoolCollectionMixin:CreatePoolWithArgs(args)
    local key = self:CreatePoolKeyFromPoolArgs(args)
    if self.pools[key] then
        error(string.format("PoolCollection:CreatePool: a pool for '%s' already exists", tostring(args.template)), 2)
    end
    local pool = self:CreatePoolInternal(args)
    self.pools[key] = pool
    return pool
end

function PoolCollectionMixin:GetOrCreatePoolWithArgs(args)
    local key = self:CreatePoolKeyFromPoolArgs(args)
    local pool = self.pools[key]
    if pool then
        return pool, false
    end
    pool = self:CreatePoolInternal(args)
    self.pools[key] = pool
    return pool, true
end

FramePoolCollectionMixin = CreateFromMixins(PoolCollectionMixin)

local function frameArgs(frameType, parent, template, resetFunc, forbidden, specialization, capacity)
    return {
        frameType = frameType,
        parent = parent,
        template = template,
        resetFunc = resetFunc,
        forbidden = forbidden,
        specialization = specialization,
        capacity = capacity,
    }
end

function FramePoolCollectionMixin:CreatePoolKeyFromPoolArgs(args)
    return poolKey(args.template, args.specialization)
end

function FramePoolCollectionMixin:CreatePoolInternal(args)
    return CreateFramePool(args.frameType, args.parent, args.template, args.resetFunc, args.forbidden,
        postCreateFor(args.specialization), args.capacity)
end

-- (frameType, parent, template, resetFunc, forbidden, specialization, capacity)
function FramePoolCollectionMixin:CreatePool(...)
    return self:CreatePoolWithArgs(frameArgs(...))
end

function FramePoolCollectionMixin:GetOrCreatePool(...)
    return self:GetOrCreatePoolWithArgs(frameArgs(...))
end

FontStringPoolCollectionMixin = CreateFromMixins(PoolCollectionMixin)

local function fontStringArgs(parent, layer, subLayer, template, resetFunc, capacity)
    return {
        parent = parent,
        layer = layer,
        subLayer = subLayer,
        template = template,
        resetFunc = resetFunc,
        capacity = capacity,
    }
end

function FontStringPoolCollectionMixin:CreatePoolKeyFromPoolArgs(args)
    return poolKey(args.template, nil)
end

function FontStringPoolCollectionMixin:CreatePoolInternal(args)
    return CreateFontStringPool(args.parent, args.layer, args.subLayer, args.template, args.resetFunc, args.capacity)
end

-- (parent, layer, subLayer, template, resetFunc, capacity)
function FontStringPoolCollectionMixin:CreatePool(...)
    return self:CreatePoolWithArgs(fontStringArgs(...))
end

function FontStringPoolCollectionMixin:GetOrCreatePool(...)
    return self:GetOrCreatePoolWithArgs(fontStringArgs(...))
end

function CreateFramePoolCollection()
    local collection = CreateFromMixins(FramePoolCollectionMixin)
    collection:Init()
    return collection
end

function CreateFontStringPoolCollection()
    local collection = CreateFromMixins(FontStringPoolCollectionMixin)
    collection:Init()
    return collection
end

CreateSecureFramePoolCollection = CreateFramePoolCollection
CreateUnsecuredFramePoolCollection = CreateFramePoolCollection
CreateSecureFontStringPoolCollection = CreateFontStringPoolCollection

-- ── template info cache and frame factory ──────────────────────────────────────────────────────

-- `C_XMLUtil.GetTemplateInfo` answers, kept per template name.
TemplateInfoCacheMixin = {}

function TemplateInfoCacheMixin:Init()
    self.templateInfos = {}
end

-- `callback(info)` hears each template read for the first time.
function TemplateInfoCacheMixin:SetInfoAddedCallback(callback)
    self.infoAddedCallback = callback
end

function TemplateInfoCacheMixin:FlushTemplateInfos()
    self.templateInfos = {}
end

function TemplateInfoCacheMixin:GetTemplateInfo(template)
    local info = self.templateInfos[template]
    if info then
        return info
    end
    info = C_XMLUtil.GetTemplateInfo(template)
    self.templateInfos[template] = info
    if self.infoAddedCallback then
        self.infoAddedCallback(info)
    end
    return info
end

function TemplateInfoCacheMixin:GetTemplateInfos()
    return self.templateInfos
end

function CreateTemplateInfoCache()
    local cache = CreateFromMixins(TemplateInfoCacheMixin)
    cache:Init()
    return cache
end

-- Frames handed out by template name or by frame type, each kind from a pool of its own.
local FrameFactoryMixin = {}

function FrameFactoryMixin:Init()
    self.templateInfoCache = CreateTemplateInfoCache()
    self.poolCollection = CreateFramePoolCollection()
end

-- Answers the frame, whether it is new, and the template's info (nil for a bare frame type).
function FrameFactoryMixin:Create(parent, templateOrType, resetFunc)
    local info = self.templateInfoCache:GetTemplateInfo(templateOrType)
    local pool
    if info then
        pool = self.poolCollection:GetOrCreatePool(info.type, parent, templateOrType, resetFunc)
    else
        pool = self.poolCollection:GetOrCreatePool(templateOrType, parent, "", resetFunc, nil, templateOrType)
    end
    local frame, new = pool:Acquire()
    if not frame then
        error(string.format("FrameFactory: no frame could be made for '%s'", tostring(templateOrType)), 2)
    end
    return frame, new, info
end

function FrameFactoryMixin:GetTemplateInfoCache()
    return self.templateInfoCache
end

function FrameFactoryMixin:GetNumActive()
    return self.poolCollection:GetNumActive()
end

function FrameFactoryMixin:ReleaseAll()
    self.poolCollection:ReleaseAll()
end

function FrameFactoryMixin:Release(frame)
    self.poolCollection:Release(frame)
end

function CreateFrameFactory()
    local factory = CreateFromMixins(FrameFactoryMixin)
    factory:Init()
    return factory
end

-- Objects that stand for records the client may still have to load (`Spell`, beside `Item`),
-- the container that waits for several of them at once, and `PlayerLocation`, which names a
-- player by one of several handles.

-- ── Spell ──────────────────────────────────────────────────────────────────────────────────────
-- Spell records are read from the client's own spell table, so a spell that exists is always
-- loaded: a wait for one runs its callback at once.

SpellMixin = {}

function SpellMixin:SetSpellID(spellID)
    self:Clear()
    self.spellID = spellID
end

function SpellMixin:GetSpellID()
    return self.spellID
end

function SpellMixin:Clear()
    self.spellID = nil
end

function SpellMixin:IsSpellEmpty()
    local id = self.spellID
    return not id or not C_Spell.DoesSpellExist(id)
end

function SpellMixin:IsSpellDataCached()
    if self:IsSpellEmpty() then
        return true
    end
    return C_Spell.IsSpellDataCached(self.spellID) and true or false
end

function SpellMixin:IsDataEvictable()
    return true
end

function SpellMixin:GetSpellName()
    return (C_Spell.GetSpellName(self.spellID))
end

function SpellMixin:GetSpellTexture()
    return (C_Spell.GetSpellTexture(self.spellID))
end

function SpellMixin:GetSpellSubtext()
    return C_Spell.GetSpellSubtext(self.spellID)
end

function SpellMixin:GetSpellDescription()
    return C_Spell.GetSpellDescription(self.spellID)
end

-- Item locations change nothing about a spell's text in this client.
function SpellMixin:GetSpellDescriptionForItemLocation()
    return self:GetSpellDescription()
end

local function checkSpellWait(spell, callback, method)
    if type(callback) ~= "function" or spell:IsSpellEmpty() then
        error(string.format("Usage: NonEmptySpell:%s(callbackFunction)", method), 3)
    end
end

-- `callback(spellID, true)` once the spell's record is loaded, which is now.
function SpellMixin:ContinueOnSpellLoad(callback)
    checkSpellWait(self, callback, "ContinueOnSpellLoad")
    callback(self.spellID, true)
end

-- As `ContinueOnSpellLoad`, answering a function that cancels the wait.
function SpellMixin:ContinueWithCancelOnSpellLoad(callback)
    checkSpellWait(self, callback, "ContinueWithCancelOnSpellLoad")
    callback(self.spellID, true)
    return nop
end

function SpellMixin:ContinueWithCancelOnRecordLoad(callback)
    return self:ContinueWithCancelOnSpellLoad(callback)
end

function SpellMixin:IsRecordDataCached()
    return self:IsSpellDataCached()
end

Spell = {}

function Spell:CreateFromSpellID(spellID)
    local spell = CreateFromMixins(SpellMixin)
    spell:SetSpellID(spellID)
    return spell
end

-- ── ContinuableContainer ───────────────────────────────────────────────────────────────────────
-- Collects `Item` and `Spell` objects and runs one callback when all of their records are
-- loaded. Records that the client may drop again are checked once more just before the
-- callback runs, and waited for again when one has gone.

ContinuableContainer = {}

function ContinuableContainer:Create()
    return CreateFromMixins(self)
end

local function startWaiting(container, object)
    container.numOutstanding = (container.numOutstanding or 0) + 1
    table.insert(container.cancels, object:ContinueWithCancelOnRecordLoad(container.onLoaded))
end

function ContinuableContainer:AddContinuable(object)
    if not self.cancels then
        self.cancels = {}
        self.evictable = {}
        local container = self
        self.onLoaded = function()
            container.numOutstanding = container.numOutstanding - 1
            container:CheckIfSatisfied()
        end
    end
    if object:IsDataEvictable() then
        table.insert(self.evictable, object)
    end
    startWaiting(self, object)
end

function ContinuableContainer:AddContinuables(objects)
    for _, object in pairs(objects) do
        self:AddContinuable(object)
    end
end

function ContinuableContainer:GetNumOutstandingLoads()
    return self.numOutstanding or 0
end

function ContinuableContainer:AreAnyLoadsOutstanding()
    return self:GetNumOutstandingLoads() > 0
end

-- Starts a new wait for each evictable object whose record has gone. Answers whether all are
-- still loaded.
function ContinuableContainer:RecheckEvictableContinuables()
    local allLoaded = true
    for _, object in ipairs(self.evictable or {}) do
        if not object:IsRecordDataCached() then
            allLoaded = false
            startWaiting(self, object)
        end
    end
    return allLoaded
end

-- Runs the callback when nothing is outstanding. Answers whether it ran.
function ContinuableContainer:CheckIfSatisfied()
    if self:AreAnyLoadsOutstanding() or not self.callbackFunction then
        return false
    end
    if not self:RecheckEvictableContinuables() then
        return false
    end
    local callback = self.callbackFunction
    self.callbackFunction = nil
    self.cancels = nil
    self.evictable = nil
    xpcall(callback, CallErrorHandler)
    return true
end

-- Answers true when the callback ran at once.
function ContinuableContainer:ContinueOnLoad(callback)
    if type(callback) ~= "function" then
        error("Usage: ContinuableContainer:ContinueOnLoad(callbackFunction)", 2)
    end
    self.callbackFunction = callback
    return self:CheckIfSatisfied()
end

-- Stops every wait; the callback will not run.
function ContinuableContainer:Cancel()
    local cancels = self.cancels
    self.cancels = nil
    self.evictable = nil
    self.numOutstanding = nil
    self.callbackFunction = nil
    for _, cancel in ipairs(cancels or {}) do
        cancel()
    end
end

-- ── PlayerLocation ─────────────────────────────────────────────────────────────────────────────
-- A player named by exactly one handle: a GUID, a unit token, a chat line, a battleground score
-- row, a who-list row, a voice member, a Battle.net id or a community post. Setting one clears
-- the others.

PlayerLocationMixin = {}

local HANDLES = {
    "guid", "unit", "chatLineID", "battlefieldScoreIndex", "whoIndex", "voiceMemberID",
    "voiceChannelID", "battleNetID", "communityClubID", "communityStreamID", "communityEpoch",
    "communityPosition", "isBattleNetGUID",
}

function PlayerLocationMixin:Clear()
    for _, field in ipairs(HANDLES) do
        self[field] = nil
    end
end

function PlayerLocationMixin:ClearAndSetField(field, value)
    self:Clear()
    self[field] = value
end

function PlayerLocationMixin:SetGUID(guid)
    self:ClearAndSetField("guid", guid)
end

function PlayerLocationMixin:IsGUID()
    return self.guid ~= nil and not self.isBattleNetGUID
end

function PlayerLocationMixin:IsBattleNetGUID()
    return self.guid ~= nil and self.isBattleNetGUID == true
end

function PlayerLocationMixin:GetGUID()
    if self.guid then
        return self.guid
    end
    if self.unit then
        return UnitGUID(self.unit)
    end
end

function PlayerLocationMixin:SetUnit(unit)
    self:ClearAndSetField("unit", unit)
end

function PlayerLocationMixin:IsUnit()
    return self.unit ~= nil
end

function PlayerLocationMixin:GetUnit()
    return self.unit
end

function PlayerLocationMixin:SetChatLineID(lineID)
    self:ClearAndSetField("chatLineID", lineID)
end

function PlayerLocationMixin:IsChatLineID()
    return self.chatLineID ~= nil
end

function PlayerLocationMixin:GetChatLineID()
    return self.chatLineID
end

function PlayerLocationMixin:SetBattlefieldScoreIndex(index)
    self:ClearAndSetField("battlefieldScoreIndex", index)
end

function PlayerLocationMixin:IsBattlefieldScoreIndex()
    return self.battlefieldScoreIndex ~= nil
end

function PlayerLocationMixin:GetBattlefieldScoreIndex()
    return self.battlefieldScoreIndex
end

function PlayerLocationMixin:SetWhoIndex(index)
    self:ClearAndSetField("whoIndex", index)
end

function PlayerLocationMixin:IsWhoIndex()
    return self.whoIndex ~= nil
end

function PlayerLocationMixin:GetWhoIndex()
    return self.whoIndex
end

function PlayerLocationMixin:SetVoiceID(memberID, channelID)
    self:Clear()
    self.voiceMemberID, self.voiceChannelID = memberID, channelID
end

function PlayerLocationMixin:IsVoiceID()
    return self.voiceMemberID ~= nil and self.voiceChannelID ~= nil
end

function PlayerLocationMixin:GetVoiceID()
    return self.voiceMemberID, self.voiceChannelID
end

function PlayerLocationMixin:SetBattleNetID(id)
    self:ClearAndSetField("battleNetID", id)
end

function PlayerLocationMixin:IsBattleNetID()
    return self.battleNetID ~= nil
end

function PlayerLocationMixin:GetBattleNetID()
    return self.battleNetID
end

function PlayerLocationMixin:SetCommunityData(clubID, streamID, epoch, position)
    self:Clear()
    self.communityClubID, self.communityStreamID = clubID, streamID
    self.communityEpoch, self.communityPosition = epoch, position
end

function PlayerLocationMixin:IsCommunityData()
    return self.communityClubID ~= nil and self.communityStreamID ~= nil
end

function PlayerLocationMixin:SetCommunityInvitation(clubID, guid)
    self:Clear()
    self.communityClubID, self.guid = clubID, guid
end

function PlayerLocationMixin:IsCommunityInvitation()
    return self.communityClubID ~= nil and self.communityStreamID == nil and self.guid ~= nil
end

-- A location names a player when any handle is set.
function PlayerLocationMixin:IsValid()
    for _, field in ipairs(HANDLES) do
        if self[field] ~= nil then
            return true
        end
    end
    return false
end

PlayerLocation = {}

local function locate(field, value)
    local location = CreateFromMixins(PlayerLocationMixin)
    location:ClearAndSetField(field, value)
    return location
end

function PlayerLocation:CreateFromGUID(guid)
    return locate("guid", guid)
end

function PlayerLocation:CreateFromUnit(unit)
    return locate("unit", unit)
end

function PlayerLocation:CreateFromChatLineID(lineID)
    return locate("chatLineID", lineID)
end

function PlayerLocation:CreateFromBattlefieldScoreIndex(index)
    return locate("battlefieldScoreIndex", index)
end

function PlayerLocation:CreateFromWhoIndex(index)
    return locate("whoIndex", index)
end

function PlayerLocation:CreateFromBattleNetID(id)
    return locate("battleNetID", id)
end

function PlayerLocation:CreateFromVoiceID(memberID, channelID)
    local location = CreateFromMixins(PlayerLocationMixin)
    location:SetVoiceID(memberID, channelID)
    return location
end

function PlayerLocation:CreateFromCommunityChatData(clubID, streamID, epoch, position)
    local location = CreateFromMixins(PlayerLocationMixin)
    location:SetCommunityData(clubID, streamID, epoch, position)
    return location
end

function PlayerLocation:CreateFromCommunityInvitation(clubID, guid)
    local location = CreateFromMixins(PlayerLocationMixin)
    location:SetCommunityInvitation(clubID, guid)
    return location
end

-- ── AuraUtil ───────────────────────────────────────────────────────────────────────────────────
-- Walks a unit's auras through `C_UnitAuras`. The positional form of an aura is `UnitAura`'s
-- order: name, icon, count, dispel type, duration, expiration time, source unit, stealable,
-- personal-nameplate flag, spell id, can-apply, boss aura, cast by the player or pet,
-- all-nameplates flag, time modifier.

AuraUtil = {}

function AuraUtil.UnpackAuraData(aura)
    if not aura then
        return nil
    end
    return aura.name, aura.icon, aura.applications, aura.dispelName, aura.duration,
        aura.expirationTime, aura.sourceUnit, aura.isStealable, aura.nameplateShowPersonal,
        aura.spellId, aura.canApplyAura, aura.isBossAura, aura.isFromPlayerOrPlayerPet,
        aura.nameplateShowAll, aura.timeMod
end

-- The aura slots of the unit under the filter, as an array.
local function slotsOf(unit, filter)
    local slots = {}
    local token
    repeat
        local batch = {}
        local _, count
        token, count = C_UnitAuras.GetAuraSlots(unit, filter, nil, token, batch)
        for index = 1, count or 0 do
            slots[#slots + 1] = batch[index]
        end
    until token == nil
    return slots
end

-- Calls `func` with each aura (positional, or the aura table when `usePackedAura`) until it
-- answers something true. A batch size of 0 or less visits nothing.
function AuraUtil.ForEachAura(unit, filter, batchSize, func, usePackedAura)
    if batchSize and batchSize <= 0 then
        return
    end
    for _, slot in ipairs(slotsOf(unit, filter)) do
        local done
        if usePackedAura then
            done = func(C_UnitAuras.GetAuraDataBySlot(unit, slot))
        else
            done = func(C_UnitAuras.UnitAuraBySlot(unit, slot))
        end
        if done then
            return
        end
    end
end

-- The first aura `predicate(a1, a2, a3, <aura values>)` accepts, as its positional values.
function AuraUtil.FindAura(predicate, unit, filter, a1, a2, a3)
    for _, slot in ipairs(slotsOf(unit, filter)) do
        if predicate(a1, a2, a3, C_UnitAuras.UnitAuraBySlot(unit, slot)) then
            return C_UnitAuras.UnitAuraBySlot(unit, slot)
        end
    end
    return nil
end

-- The first aura of that name, as its positional values.
function AuraUtil.FindAuraByName(name, unit, filter)
    for _, slot in ipairs(slotsOf(unit, filter)) do
        local aura = C_UnitAuras.GetAuraDataBySlot(unit, slot)
        if aura and aura.name == name then
            return AuraUtil.UnpackAuraData(aura)
        end
    end
    return nil
end

-- ── SecureTypes ────────────────────────────────────────────────────────────────────────────────
-- Containers the later clients use to keep a value out of reach of tainted code. This client has
-- no taint, so each is a plain container with the same methods.

SecureTypes = {}

local SecureMap = {}

function SecureMap:GetValue(key)
    return self.tbl[key]
end

function SecureMap:SetValue(key, value)
    self.tbl[key] = value
end

function SecureMap:ClearValue(key)
    self.tbl[key] = nil
end

function SecureMap:HasKey(key)
    return self.tbl[key] ~= nil
end

function SecureMap:GetNext(key)
    return next(self.tbl, key)
end

function SecureMap:GetSize()
    return CountTable(self.tbl)
end

function SecureMap:IsEmpty()
    return next(self.tbl) == nil
end

function SecureMap:Wipe()
    self.tbl = {}
end

function SecureMap:Enumerate()
    return pairs(self.tbl)
end

-- `func(key, value, ...)` for every pair until it answers something true.
function SecureMap:ExecuteRange(func, ...)
    for key, value in pairs(self.tbl) do
        if func(key, value, ...) then
            return
        end
    end
end

function SecureMap:ExecuteTable(func)
    for key, value in pairs(self.tbl) do
        func(key, value)
    end
end

function SecureTypes.CreateSecureMap(mixin)
    local map = CreateFromMixins(SecureMap, mixin or {})
    map.tbl = {}
    return map
end

local SecureArray = {}

function SecureArray:GetValue(index)
    return self.tbl[index]
end

function SecureArray:Insert(value, index)
    if index then
        table.insert(self.tbl, index, value)
    else
        table.insert(self.tbl, value)
    end
end

-- Inserts unless already present; answers whether it inserted.
function SecureArray:UniqueInsert(value, index)
    if self:Contains(value) then
        return false
    end
    self:Insert(value, index)
    return true
end

function SecureArray:Remove(index)
    return table.remove(self.tbl, index)
end

function SecureArray:RemoveValue(value)
    return tDeleteItem(self.tbl, value)
end

function SecureArray:FindInTableIf(predicate)
    return FindInTableIf(self.tbl, predicate)
end

function SecureArray:ContainsIf(predicate)
    return ContainsIf(self.tbl, predicate)
end

function SecureArray:Contains(value)
    return tContains(self.tbl, value)
end

function SecureArray:GetSize()
    return #self.tbl
end

function SecureArray:IsEmpty()
    return #self.tbl == 0
end

function SecureArray:HasValues()
    return #self.tbl > 0
end

function SecureArray:Wipe()
    self.tbl = {}
end

function SecureArray:Enumerate()
    return ipairs(self.tbl)
end

function SecureArray:EnumerateReverse()
    return ipairs_reverse(self.tbl)
end

function SecureArray:ExecuteRange(func, ...)
    for index, value in ipairs(self.tbl) do
        if func(index, value, ...) then
            return
        end
    end
end

function SecureArray:ExecuteTable(func)
    for index, value in ipairs(self.tbl) do
        func(index, value)
    end
end

function SecureTypes.CreateSecureArray()
    local array = CreateFromMixins(SecureArray)
    array.tbl = {}
    return array
end

-- A stack is an array whose top is its last element.
local SecureStack = CreateFromMixins(SecureArray)

function SecureStack:Push(value)
    table.insert(self.tbl, value)
end

function SecureStack:Pop()
    return table.remove(self.tbl)
end

function SecureTypes.CreateSecureStack()
    local stack = CreateFromMixins(SecureStack)
    stack.tbl = {}
    return stack
end

local SecureValue = {}

function SecureValue:GetValue()
    return self.value
end

function SecureValue:SetValue(value)
    self.value = value
end

function SecureTypes.CreateSecureValue(value)
    local box = CreateFromMixins(SecureValue)
    box.value = value
    return box
end

local SecureNumber = CreateFromMixins(SecureValue)

function SecureNumber:Add(amount)
    self.value = self.value + amount
end

function SecureNumber:Subtract(amount)
    self.value = self.value - amount
end

function SecureNumber:Increment()
    self.value = self.value + 1
end

function SecureNumber:Decrement()
    self.value = self.value - 1
end

function SecureTypes.CreateSecureNumber(value)
    local box = CreateFromMixins(SecureNumber)
    box.value = value or 0
    return box
end

local SecureBoolean = CreateFromMixins(SecureValue)

function SecureBoolean:ToggleValue()
    self.value = not self.value
end

function SecureBoolean:IsTrue()
    return self.value == true
end

function SecureTypes.CreateSecureBoolean(value)
    local box = CreateFromMixins(SecureBoolean)
    box.value = value and true or false
    return box
end

local SecureFunction = {}

function SecureFunction:IsSet()
    return self.func ~= nil
end

function SecureFunction:SetFunction(func)
    self.func = func
end

function SecureFunction:CallFunction(...)
    return self.func(...)
end

function SecureFunction:CallFunctionIfSet(...)
    if self.func then
        return self.func(...)
    end
end

function SecureTypes.CreateSecureFunction()
    return CreateFromMixins(SecureFunction)
end

-- ── tags and spellbook locations ───────────────────────────────────────────────────────────────

-- Numbered tags on an object, tested singly or as a set.
TaggableObjectMixin = {}

function TaggableObjectMixin:AddTag(tag)
    self.tags = self.tags or {}
    self.tags[tag] = true
end

function TaggableObjectMixin:RemoveTag(tag)
    if self.tags then
        self.tags[tag] = nil
    end
end

function TaggableObjectMixin:RemoveAllTags()
    self.tags = nil
end

function TaggableObjectMixin:MatchesTag(tag)
    return self.tags ~= nil and self.tags[tag] == true
end

function TaggableObjectMixin:MatchesAnyTag(...)
    for index = 1, select("#", ...) do
        if self:MatchesTag((select(index, ...))) then
            return true
        end
    end
    return false
end

-- No tags matches nothing, even an empty list.
function TaggableObjectMixin:MatchesAllTags(...)
    if not self.tags then
        return false
    end
    for index = 1, select("#", ...) do
        if not self:MatchesTag((select(index, ...))) then
            return false
        end
    end
    return true
end

-- A spellbook slot and the book it is in ("spell" or "pet").
SpellBookItemLocationMixin = {}

function SpellBookItemLocationMixin:Clear()
    self.slotIndex, self.spellBank = nil, nil
end

function SpellBookItemLocationMixin:SetIndexAndBank(slotIndex, spellBank)
    self.slotIndex, self.spellBank = slotIndex, spellBank
end

function SpellBookItemLocationMixin:GetIndexAndBank()
    return self.slotIndex, self.spellBank
end

function SpellBookItemLocationMixin:IsEqualToIndexAndBank(slotIndex, spellBank)
    return self.slotIndex == slotIndex and self.spellBank == spellBank
end

function SpellBookItemLocationMixin:IsEqualTo(other)
    if not other then
        return false
    end
    return self:IsEqualToIndexAndBank(other:GetIndexAndBank())
end

function SpellBookItemLocationMixin:IsValid()
    return self.slotIndex ~= nil and self.spellBank ~= nil
end

SpellBookItemLocation = {}

function SpellBookItemLocation:CreateEmpty()
    return CreateFromMixins(SpellBookItemLocationMixin)
end

function SpellBookItemLocation:CreateFromIndexAndBank(slotIndex, spellBank)
    local location = SpellBookItemLocation:CreateEmpty()
    location:SetIndexAndBank(slotIndex, spellBank)
    return location
end

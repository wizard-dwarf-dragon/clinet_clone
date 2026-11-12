-- Data containers of the later clients: enum helpers, bit flags, a ring buffer, and the data
-- providers a list view reads from (a flat list, a tree, and a list of bare indices).

local insert, remove, sort = table.insert, table.remove, table.sort

-- ── EnumUtil ───────────────────────────────────────────────────────────────────────────────────

EnumUtil = {}

-- `MakeEnum("A", "B")` is `{ A = 1, B = 2 }`.
function EnumUtil.MakeEnum(...)
    local enum = {}
    for index = 1, select("#", ...) do
        enum[(select(index, ...))] = index
    end
    return enum
end

function EnumUtil.IsValid(enum, value)
    for _, member in pairs(enum) do
        if member == value then
            return true
        end
    end
    return false
end

-- A function from an enum value to its member name; an unknown value reads as UNKNOWN and the
-- value.
function EnumUtil.GenerateNameTranslation(enum)
    local names = {}
    for name, value in pairs(enum) do
        names[value] = name
    end
    return function(value)
        return names[value] or ((UNKNOWN or "Unknown") .. tostring(value))
    end
end

-- ── flags ──────────────────────────────────────────────────────────────────────────────────────

local band, bor, bnot = bit.band, bit.bor, bit.bnot

function Flags_CreateMask(...)
    local mask = 0
    for index = 1, select("#", ...) do
        mask = bor(mask, (select(index, ...)))
    end
    return mask
end

function Flags_CreateMaskFromTable(flags)
    local mask = 0
    for _, flag in pairs(flags) do
        mask = bor(mask, flag)
    end
    return mask
end

FlagsUtil = {}

-- `MakeFlags("A", "B", "C")` is `{ A = 1, B = 2, C = 4 }`.
function FlagsUtil.MakeFlags(...)
    local flags = {}
    for index = 1, select("#", ...) do
        flags[(select(index, ...))] = 2 ^ (index - 1)
    end
    return flags
end

-- Every bit of `flags` is set in `mask`.
function FlagsUtil.IsSet(mask, flags)
    return band(mask, flags) == flags
end

-- Any bit of `flags` is set in `mask`.
function FlagsUtil.IsAnySet(mask, flags)
    return band(mask, flags) ~= 0
end

function FlagsUtil.IsAnythingSet(mask)
    return mask ~= 0
end

-- `mask` with `flags` set, or cleared when `shouldSet` is false.
function FlagsUtil.Combine(mask, flags, shouldSet)
    if shouldSet then
        return bor(mask, flags)
    end
    return band(mask, bnot(flags))
end

-- A flag set as an object. Named masks can be added and then passed by name wherever a flag
-- is taken.
FlagsMixin = {}

function FlagsMixin:OnLoad(initial)
    self.flags = initial or 0
    self.namedMasks = {}
end

function FlagsMixin:AddNamedFlagsFromTable(flags)
    for name, flag in pairs(flags) do
        self:AddNamedMask(name, flag)
    end
end

function FlagsMixin:AddNamedMask(name, mask)
    self.namedMasks[name] = mask
end

local function maskOf(self, flag)
    if type(flag) == "string" then
        return self.namedMasks[flag] or 0
    end
    return flag
end

function FlagsMixin:Set(flag)
    self.flags = bor(self.flags, maskOf(self, flag))
end

function FlagsMixin:Clear(flag)
    self.flags = band(self.flags, bnot(maskOf(self, flag)))
end

function FlagsMixin:SetOrClear(flag, isSet)
    if isSet then
        self:Set(flag)
    else
        self:Clear(flag)
    end
end

function FlagsMixin:ClearAll()
    self.flags = 0
end

function FlagsMixin:IsAnySet()
    return self.flags ~= 0
end

function FlagsMixin:AreNoneSet()
    return self.flags == 0
end

function FlagsMixin:AreAnySet(flag)
    return band(self.flags, maskOf(self, flag)) ~= 0
end

function FlagsMixin:IsSet(flag)
    local mask = maskOf(self, flag)
    return band(self.flags, mask) == mask
end

function FlagsMixin:GetFlags()
    return self.flags
end

function CreateFlags(initial)
    local flags = CreateFromMixins(FlagsMixin)
    flags:OnLoad(initial)
    return flags
end

-- Flags read as "what changed": marking dirty sets a flag, marking clean clears them all, and
-- asking with no flag asks whether anything is dirty.
DirtyFlagsMixin = CreateFromMixins(FlagsMixin)

function DirtyFlagsMixin:OnLoad()
    FlagsMixin.OnLoad(self)
end

function DirtyFlagsMixin:MarkDirty(flag)
    self:Set(flag)
end

function DirtyFlagsMixin:MarkClean()
    self:ClearAll()
end

function DirtyFlagsMixin:IsDirty(flag)
    if flag == nil then
        return self:IsAnySet()
    end
    return self:IsSet(flag)
end

-- ── CircularBuffer ─────────────────────────────────────────────────────────────────────────────
-- A fixed-size buffer that drops its oldest entry when a new one arrives and it is full. Index 1
-- is the newest entry and index `GetNumElements()` the oldest.

CircularBufferMixin = {}

function CircularBufferMixin:OnLoad(maxElements)
    self.maxElements = maxElements
    self:Clear()
end

function CreateCircularBuffer(maxElements)
    local buffer = CreateFromMixins(CircularBufferMixin)
    buffer:OnLoad(maxElements)
    return buffer
end

function CircularBufferMixin:Clear()
    -- `items` holds the entries oldest first.
    self.items = {}
end

-- A smaller size drops the oldest entries that no longer fit.
function CircularBufferMixin:SetMaxNumElements(maxElements)
    self.maxElements = maxElements
    while #self.items > maxElements do
        remove(self.items, 1)
    end
end

function CircularBufferMixin:GetMaxNumElements()
    return self.maxElements
end

-- Adds the newest entry, dropping the oldest when full. Answers the dropped entry, if any.
function CircularBufferMixin:PushFront(element)
    local dropped
    if #self.items >= self.maxElements then
        dropped = remove(self.items, 1)
    end
    insert(self.items, element)
    return dropped
end

-- Adds an entry as the oldest. Refused (false) when the buffer is full.
function CircularBufferMixin:PushBack(element)
    if #self.items >= self.maxElements then
        return false
    end
    insert(self.items, 1, element)
    return true
end

function CircularBufferMixin:GetNumElements()
    return #self.items
end

function CircularBufferMixin:IsFull()
    return #self.items >= self.maxElements
end

function CircularBufferMixin:IsEmpty()
    return #self.items == 0
end

function CircularBufferMixin:IsValidIndex(index)
    return index >= 1 and index <= #self.items
end

-- The storage position of the entry `index` places from the newest.
function CircularBufferMixin:CalculateElementIndex(index)
    return #self.items - index + 1
end

function CircularBufferMixin:GetEntryAtIndex(index)
    if self:IsValidIndex(index) then
        return self.items[self:CalculateElementIndex(index)]
    end
end

-- Newest first: `index, entry`.
function CircularBufferMixin:EnumerateIndexedEntries()
    local index = 0
    return function()
        index = index + 1
        if index <= #self.items then
            return index, self:GetEntryAtIndex(index)
        end
    end
end

-- Oldest first: `index, entry`, the index still counted from the newest.
function CircularBufferMixin:ReverseEnumerateIndexedEntries()
    local index = #self.items + 1
    return function()
        index = index - 1
        if index >= 1 then
            return index, self:GetEntryAtIndex(index)
        end
    end
end

-- Removes the entries the predicate accepts; `transform`, when given, decides what the
-- predicate sees.
function CircularBufferMixin:RemoveIf(predicate, transform)
    local kept = {}
    for _, item in ipairs(self.items) do
        local probe = item
        if transform then
            probe = transform(item)
        end
        if not predicate(probe) then
            insert(kept, item)
        end
    end
    self.items = kept
end

-- Replaces each entry the predicate accepts with `entryTransform(entry)`.
function CircularBufferMixin:TransformIf(predicate, transform, entryTransform)
    for position, item in ipairs(self.items) do
        local probe = item
        if transform then
            probe = transform(item)
        end
        if predicate(probe) then
            self.items[position] = entryTransform(item)
        end
    end
end

-- Replaces the contents with an array given newest first.
function CircularBufferMixin:ReplaceElements(elements)
    self:Clear()
    for position = #elements, 1, -1 do
        self:PushFront(elements[position])
    end
end

-- ── DataProvider ───────────────────────────────────────────────────────────────────────────────
-- An ordered list a view draws from. Every change is announced as a callback event:
-- `OnInsert(index, data, sorting)`, `OnRemove(data, index)`, `OnMove(data, oldIndex, newIndex)`,
-- `OnSort()` and `OnSizeChanged(sorting)`, where `sorting` says whether a sort comparator is set.
-- With a comparator the list keeps itself sorted after each change.

DataProviderMixin = CreateFromMixins(CallbackRegistryMixin)
DataProviderMixin:GenerateCallbackEvents({ "OnSizeChanged", "OnInsert", "OnRemove", "OnSort", "OnMove" })

function DataProviderMixin:Init(entries)
    CallbackRegistryMixin.OnLoad(self)
    self.collection = {}
    if entries then
        self:InsertTable(entries)
    end
end

function DataProviderMixin:IsVirtual()
    return false
end

function DataProviderMixin:Enumerate(first, last)
    return CreateTableEnumerator(self.collection, first, last)
end

function DataProviderMixin:EnumerateEntireRange()
    return self:Enumerate()
end

function DataProviderMixin:ReverseEnumerate(first, last)
    return CreateTableReverseEnumerator(self.collection, first, last)
end

function DataProviderMixin:ReverseEnumerateEntireRange()
    return self:ReverseEnumerate()
end

function DataProviderMixin:GetCollection()
    return self.collection
end

function DataProviderMixin:GetSize()
    return #self.collection
end

function DataProviderMixin:IsEmpty()
    return #self.collection == 0
end

function DataProviderMixin:HasSortComparator()
    return self.sortComparator ~= nil
end

function DataProviderMixin:InsertInternal(data, index)
    local at = index or (#self.collection + 1)
    insert(self.collection, at, data)
    self:TriggerEvent(DataProviderMixin.Event.OnInsert, at, data, self:HasSortComparator())
end

function DataProviderMixin:InsertAtIndex(data, index)
    self:InsertInternal(data, index)
    self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    self:Sort()
end

-- Appends each argument.
function DataProviderMixin:Insert(...)
    local count = select("#", ...)
    for index = 1, count do
        self:InsertInternal((select(index, ...)))
    end
    if count > 0 then
        self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    end
    self:Sort()
end

function DataProviderMixin:InsertTable(entries)
    self:InsertTableRange(entries, 1, #entries)
end

function DataProviderMixin:InsertTableRange(entries, first, last)
    if last < first then
        return
    end
    for index = first, last do
        self:InsertInternal(entries[index])
    end
    self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    self:Sort()
end

function DataProviderMixin:MoveElementDataToIndex(data, newIndex)
    local oldIndex = self:FindIndex(data)
    if oldIndex and oldIndex ~= newIndex then
        remove(self.collection, oldIndex)
        insert(self.collection, newIndex, data)
        self:TriggerEvent(DataProviderMixin.Event.OnMove, data, oldIndex, newIndex)
    end
end

-- Removes each argument that is in the list. Answers the index of the last one removed.
function DataProviderMixin:Remove(...)
    local removedAt
    for index = 1, select("#", ...) do
        local data = (select(index, ...))
        local at = self:FindIndex(data)
        if at then
            remove(self.collection, at)
            self:TriggerEvent(DataProviderMixin.Event.OnRemove, data, at)
            removedAt = at
        end
    end
    if removedAt then
        self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    end
    return removedAt
end

function DataProviderMixin:RemoveByPredicate(predicate)
    local at = self:FindIndexByPredicate(predicate)
    if at then
        self:RemoveIndex(at)
    end
end

function DataProviderMixin:RemoveAllByPredicate(predicate)
    local removed = false
    for at = #self.collection, 1, -1 do
        local data = self.collection[at]
        if predicate(data) then
            remove(self.collection, at)
            self:TriggerEvent(DataProviderMixin.Event.OnRemove, data, at)
            removed = true
        end
    end
    if removed then
        self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    end
end

function DataProviderMixin:RemoveIndex(index)
    self:RemoveIndexRange(index, index)
end

function DataProviderMixin:RemoveIndexRange(first, last)
    local removed = false
    for at = math.min(last, #self.collection), first, -1 do
        local data = remove(self.collection, at)
        self:TriggerEvent(DataProviderMixin.Event.OnRemove, data, at)
        removed = true
    end
    if removed then
        self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    end
end

function DataProviderMixin:ReplaceAtIndex(index, data)
    local old = self.collection[index]
    if old == nil then
        return
    end
    self.collection[index] = data
    self:TriggerEvent(DataProviderMixin.Event.OnRemove, old, index)
    self:TriggerEvent(DataProviderMixin.Event.OnInsert, index, data, self:HasSortComparator())
    self:Sort()
end

function DataProviderMixin:SetSortComparator(comparator, skipSort)
    self.sortComparator = comparator
    if not skipSort then
        self:Sort()
    end
end

function DataProviderMixin:ClearSortComparator()
    self.sortComparator = nil
end

-- Sorts with `comparator`, or with the provider's own when none is given. Without either it
-- does nothing.
function DataProviderMixin:Sort(comparator)
    local order = comparator or self.sortComparator
    if order then
        sort(self.collection, order)
        self:TriggerEvent(DataProviderMixin.Event.OnSort)
    end
end

function DataProviderMixin:Find(index)
    return self.collection[index]
end

function DataProviderMixin:FindLast()
    return self.collection[#self.collection]
end

function DataProviderMixin:FindIndex(data)
    for index, entry in ipairs(self.collection) do
        if entry == data then
            return index
        end
    end
end

-- The first entry the predicate accepts, as `index, data`.
function DataProviderMixin:FindByPredicate(predicate)
    for index, entry in ipairs(self.collection) do
        if predicate(entry) then
            return index, entry
        end
    end
end

function DataProviderMixin:FindElementDataByPredicate(predicate)
    local _, data = self:FindByPredicate(predicate)
    return data
end

function DataProviderMixin:FindIndexByPredicate(predicate)
    local index = self:FindByPredicate(predicate)
    return index
end

function DataProviderMixin:ContainsByPredicate(predicate)
    return self:FindByPredicate(predicate) ~= nil
end

function DataProviderMixin:ForEach(func)
    for _, entry in ipairs(self.collection) do
        func(entry)
    end
end

function DataProviderMixin:ReverseForEach(func)
    for index = #self.collection, 1, -1 do
        func(self.collection[index])
    end
end

-- Empties the list.
function DataProviderMixin:Flush()
    local had = #self.collection > 0
    self.collection = {}
    if had then
        self:TriggerEvent(DataProviderMixin.Event.OnSizeChanged, self:HasSortComparator())
    end
end

function CreateDataProvider(entries)
    local provider = CreateFromMixins(DataProviderMixin)
    provider:Init(entries)
    return provider
end

-- A provider of the indices 1..count, each as the entry itself.
function CreateDataProviderByIndexCount(count)
    local entries = {}
    for index = 1, count or 0 do
        entries[index] = index
    end
    return CreateDataProvider(entries)
end

-- A provider whose entries are `{ [key] = value }` rows, one per value of `values`.
function CreateDataProviderWithAssignedKey(values, key)
    local provider = CreateDataProvider()
    for _, value in ipairs(values) do
        provider:Insert({ [key] = value })
    end
    return provider
end

-- ── IndexRangeDataProvider ─────────────────────────────────────────────────────────────────────
-- A list of the numbers 1..size that keeps no table: each entry is its own index.

IndexRangeDataProviderMixin = CreateFromMixins(CallbackRegistryMixin)
IndexRangeDataProviderMixin:GenerateCallbackEvents({ "OnSizeChanged" })

function IndexRangeDataProviderMixin:Init(size)
    CallbackRegistryMixin.OnLoad(self)
    self.size = size or 0
end

function IndexRangeDataProviderMixin:IsVirtual()
    return true
end

function IndexRangeDataProviderMixin:Enumerate(first, last)
    local index = (first or 1) - 1
    local stop = math.min(last or self.size, self.size)
    return function()
        index = index + 1
        if index <= stop then
            return index, index
        end
    end
end

function IndexRangeDataProviderMixin:EnumerateEntireRange()
    return self:Enumerate()
end

function IndexRangeDataProviderMixin:GetSize()
    return self.size
end

function IndexRangeDataProviderMixin:SetSize(size)
    if self.size ~= size then
        self.size = size
        self:TriggerEvent(IndexRangeDataProviderMixin.Event.OnSizeChanged, false)
    end
end

function IndexRangeDataProviderMixin:Flush()
    self:SetSize(0)
end

function IndexRangeDataProviderMixin:Find(index)
    if index >= 1 and index <= self.size then
        return index
    end
end

function IndexRangeDataProviderMixin:FindByPredicate(predicate)
    for index = 1, self.size do
        if predicate(index) then
            return index, index
        end
    end
end

function IndexRangeDataProviderMixin:ContainsByPredicate(predicate)
    return self:FindByPredicate(predicate) ~= nil
end

function CreateIndexRangeDataProvider(size)
    local provider = CreateFromMixins(IndexRangeDataProviderMixin)
    provider:Init(size)
    return provider
end

-- ── TreeDataProvider ───────────────────────────────────────────────────────────────────────────
-- A tree of nodes, each holding one data value, read as a list in depth-first order. A collapsed
-- node hides its descendants from walks asked to exclude collapsed nodes.

TreeDataProviderConstants = {
    Collapsed = true,
    Uncollapsed = false,
    SetChildCollapse = true,
    RetainChildCollapse = false,
    SkipInvalidation = true,
    DoInvalidation = false,
    ExcludeCollapsed = true,
    IncludeCollapsed = false,
}

local TreeNodeMixin = {}

local function newNode(provider, parent, data)
    local node = CreateFromMixins(TreeNodeMixin)
    node:Init(provider, parent, data)
    return node
end

function TreeNodeMixin:Init(provider, parent, data)
    self.dataProvider = provider
    self.parent = parent
    self.data = data
    self.nodes = {}
    self.collapsed = false
end

function TreeNodeMixin:GetNodes()
    return self.nodes
end

-- The root is depth 0, its children 1.
function TreeNodeMixin:GetDepth()
    local depth, at = 0, self.parent
    while at do
        depth = depth + 1
        at = at.parent
    end
    return depth
end

function TreeNodeMixin:GetData()
    return self.data
end

function TreeNodeMixin:GetSize()
    return #self.nodes
end

function TreeNodeMixin:GetFirstNode()
    return self.nodes[1]
end

function TreeNodeMixin:GetParent()
    return self.parent
end

function TreeNodeMixin:IsCollapsed()
    return self.collapsed
end

function TreeNodeMixin:Invalidate()
    self.dataProvider:Invalidate()
end

function TreeNodeMixin:Insert(data)
    return self:InsertNodeAtIndex(data)
end

function TreeNodeMixin:InsertNodeAtIndex(data, index)
    return self:InsertNode(newNode(self.dataProvider, self, data), index)
end

function TreeNodeMixin:InsertNode(node, index)
    node.parent = self
    insert(self.nodes, index or (#self.nodes + 1), node)
    if self.sortComparator then
        sort(self.nodes, self.sortComparator)
    end
    self:Invalidate()
    return node
end

-- Takes `node` out of the tree and answers it.
function TreeNodeMixin:Remove(node, skipInvalidation)
    for index, child in ipairs(self.nodes) do
        if child == node then
            remove(self.nodes, index)
            node.parent = nil
            self.dataProvider:TriggerEvent(TreeDataProviderMixin.Event.OnRemove, node, index)
            if not skipInvalidation then
                self:Invalidate()
            end
            return node
        end
    end
end

-- Moves `node` from wherever it is to the end of this node's children.
function TreeNodeMixin:MoveNode(node)
    local previousParent = node.parent
    if previousParent then
        previousParent:Remove(node, true)
    end
    self:InsertNode(node)
    self.dataProvider:TriggerEvent(TreeDataProviderMixin.Event.OnMove, node, previousParent, self)
end

-- Moves `node` beside `reference` (one of this node's children), `offset` places after it.
function TreeNodeMixin:MoveNodeRelativeTo(node, reference, offset)
    local previousParent = node.parent
    if previousParent then
        previousParent:Remove(node, true)
    end
    local at = #self.nodes + 1
    for index, child in ipairs(self.nodes) do
        if child == reference then
            at = index + (offset or 0)
            break
        end
    end
    self:InsertNode(node, math.max(1, math.min(at, #self.nodes + 1)))
    self.dataProvider:TriggerEvent(TreeDataProviderMixin.Event.OnMove, node, previousParent, self)
end

function TreeNodeMixin:Flush()
    self.nodes = {}
    self:Invalidate()
end

function TreeNodeMixin:SetSortComparator(comparator, affectChildren, skipSort)
    self.sortComparator = comparator
    if affectChildren then
        for _, child in ipairs(self.nodes) do
            child:SetSortComparator(comparator, true, true)
        end
    end
    if not skipSort then
        self:Sort()
    end
end

function TreeNodeMixin:HasSortComparator()
    return self.sortComparator ~= nil
end

function TreeNodeMixin:Sort()
    if self.sortComparator then
        sort(self.nodes, self.sortComparator)
        for _, child in ipairs(self.nodes) do
            child:Sort()
        end
        self.dataProvider:TriggerEvent(TreeDataProviderMixin.Event.OnSort)
    end
end

function TreeNodeMixin:SetChildrenCollapsed(collapsed, affectChildren, skipInvalidation)
    for _, child in ipairs(self.nodes) do
        child:SetCollapsed(collapsed, affectChildren, true)
    end
    if not skipInvalidation then
        self:Invalidate()
    end
end

function TreeNodeMixin:SetCollapsed(collapsed, affectChildren, skipInvalidation)
    self.collapsed = collapsed and true or false
    if affectChildren then
        self:SetChildrenCollapsed(collapsed, true, true)
    end
    if not skipInvalidation then
        self:Invalidate()
    end
end

function TreeNodeMixin:ToggleCollapsed(affectChildren, skipInvalidation)
    self:SetCollapsed(not self.collapsed, affectChildren, skipInvalidation)
    return self.collapsed
end

-- Every node below `root` in depth-first order, the children of a collapsed node left out when
-- asked.
local function flatten(root, excludeCollapsed, out)
    for _, child in ipairs(root.nodes) do
        out[#out + 1] = child
        if not (excludeCollapsed and child.collapsed) then
            flatten(child, excludeCollapsed, out)
        end
    end
    return out
end

TreeDataProviderMixin = CreateFromMixins(CallbackRegistryMixin)
TreeDataProviderMixin:GenerateCallbackEvents({ "OnSizeChanged", "OnRemove", "OnSort", "OnMove" })

function TreeDataProviderMixin:Init()
    CallbackRegistryMixin.OnLoad(self)
    self.node = newNode(self)
end

function TreeDataProviderMixin:IsVirtual()
    return false
end

function TreeDataProviderMixin:GetRootNode()
    return self.node
end

function TreeDataProviderMixin:GetChildrenNodes()
    return self.node.nodes
end

function TreeDataProviderMixin:GetFirstChildNode()
    return self.node.nodes[1]
end

function TreeDataProviderMixin:Invalidate()
    self.linearized = nil
    self:TriggerEvent(TreeDataProviderMixin.Event.OnSizeChanged, false)
end

function TreeDataProviderMixin:IsEmpty()
    return #self.node.nodes == 0
end

function TreeDataProviderMixin:Insert(data)
    return self.node:Insert(data)
end

function TreeDataProviderMixin:InsertAtIndex(data, index)
    return self.node:InsertNodeAtIndex(data, index)
end

function TreeDataProviderMixin:Remove(node)
    local parent = node.parent
    if parent then
        return parent:Remove(node)
    end
end

function TreeDataProviderMixin:SetSortComparator(comparator, affectChildren, skipSort)
    self.node:SetSortComparator(comparator, affectChildren, skipSort)
end

function TreeDataProviderMixin:HasSortComparator()
    return self.node:HasSortComparator()
end

function TreeDataProviderMixin:Sort()
    self.node:Sort()
end

function TreeDataProviderMixin:GetSize(excludeCollapsed)
    return #flatten(self.node, excludeCollapsed, {})
end

-- Collapses or expands every node whose data the predicate accepts.
function TreeDataProviderMixin:SetCollapsedByPredicate(collapsed, predicate)
    for _, node in ipairs(flatten(self.node, false, {})) do
        if predicate(node:GetData()) then
            node:SetCollapsed(collapsed, false, true)
        end
    end
    self:Invalidate()
end

-- Inserts `node` under the first node the predicate accepts.
function TreeDataProviderMixin:InsertInParentByPredicate(node, predicate)
    for _, candidate in ipairs(flatten(self.node, false, {})) do
        if predicate(candidate) then
            candidate:InsertNode(node)
            return node
        end
    end
end

-- `index, node` in list order.
function TreeDataProviderMixin:Enumerate(first, last, excludeCollapsed)
    return CreateTableEnumerator(flatten(self.node, excludeCollapsed, {}), first, last)
end

function TreeDataProviderMixin:EnumerateEntireRange()
    return self:Enumerate()
end

function TreeDataProviderMixin:ForEach(func, excludeCollapsed)
    for _, node in ipairs(flatten(self.node, excludeCollapsed, {})) do
        func(node)
    end
end

function TreeDataProviderMixin:Find(index, excludeCollapsed)
    return flatten(self.node, excludeCollapsed, {})[index]
end

function TreeDataProviderMixin:FindIndex(node, excludeCollapsed)
    for index, candidate in ipairs(flatten(self.node, excludeCollapsed, {})) do
        if candidate == node then
            return index
        end
    end
end

-- The first node whose data the predicate accepts, as `index, node`.
function TreeDataProviderMixin:FindByPredicate(predicate, excludeCollapsed)
    for index, node in ipairs(flatten(self.node, excludeCollapsed, {})) do
        if predicate(node) then
            return index, node
        end
    end
end

function TreeDataProviderMixin:FindElementDataByPredicate(predicate, excludeCollapsed)
    local _, node = self:FindByPredicate(predicate, excludeCollapsed)
    return node
end

function TreeDataProviderMixin:FindIndexByPredicate(predicate, excludeCollapsed)
    local index = self:FindByPredicate(predicate, excludeCollapsed)
    return index
end

function TreeDataProviderMixin:ContainsByPredicate(predicate, excludeCollapsed)
    return self:FindByPredicate(predicate, excludeCollapsed) ~= nil
end

function TreeDataProviderMixin:Flush()
    self.node = newNode(self)
    self:Invalidate()
end

function TreeDataProviderMixin:SetAllCollapsed(collapsed)
    self.node:SetChildrenCollapsed(collapsed, true, true)
    self:Invalidate()
end

function TreeDataProviderMixin:CollapseAll()
    self:SetAllCollapsed(true)
end

function TreeDataProviderMixin:UncollapseAll()
    self:SetAllCollapsed(false)
end

-- A tree provider that keeps its list of shown nodes between changes.
LinearizedTreeDataProviderMixin = CreateFromMixins(TreeDataProviderMixin)

function LinearizedTreeDataProviderMixin:GetLinearized()
    if not self.linearized then
        self.linearized = flatten(self.node, true, {})
    end
    return self.linearized
end

function LinearizedTreeDataProviderMixin:GetSize()
    return #self:GetLinearized()
end

function LinearizedTreeDataProviderMixin:Enumerate(first, last)
    return CreateTableEnumerator(self:GetLinearized(), first, last)
end

function LinearizedTreeDataProviderMixin:Flush()
    TreeDataProviderMixin.Flush(self)
end

function LinearizedTreeDataProviderMixin:Invalidate()
    TreeDataProviderMixin.Invalidate(self)
end

function CreateTreeDataProvider()
    local provider = CreateFromMixins(TreeDataProviderMixin)
    provider:Init()
    return provider
end

function CreateLinearizedTreeListDataProvider()
    local provider = CreateFromMixins(LinearizedTreeDataProviderMixin)
    provider:Init()
    return provider
end

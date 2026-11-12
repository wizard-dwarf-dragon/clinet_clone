-- Table helpers of the later clients: the bare functions and the `TableUtil` namespace.
--
-- "Array" below means the run of values under 1, 2, 3, ... up to the first nil; "every pair"
-- means a `pairs` walk, whose order Lua does not fix.

local insert, remove, sort = table.insert, table.remove, table.sort

-- Copies. A deep copy follows nested tables; a shallow one shares them. Metatables are not
-- carried over.
function CopyTable(source, shallow)
    local copy = {}
    for key, value in pairs(source) do
        if type(value) == "table" and not shallow then
            copy[key] = CopyTable(value)
        else
            copy[key] = value
        end
    end
    return copy
end

-- As `CopyTable`, but nil for a missing source. A deep copy here also survives a table that
-- holds itself: each source table is copied once and that copy reused.
function CopyTableSafe(source, shallow)
    if not source then
        return nil
    end
    if shallow then
        return CopyTable(source, true)
    end
    local copies = {}
    local function clone(from)
        local made = copies[from]
        if made then
            return made
        end
        made = {}
        copies[from] = made
        for key, value in pairs(from) do
            if type(value) == "table" then
                made[key] = clone(value)
            else
                made[key] = value
            end
        end
        return made
    end
    return clone(source)
end

function MergeTable(destination, source)
    for key, value in pairs(source) do
        destination[key] = value
    end
end

SetTablePairsToTable = MergeTable

-- Searches. `tIndexOf` reads the array; `tContains` every pair.
function tIndexOf(array, item)
    for index, value in ipairs(array) do
        if value == item then
            return index
        end
    end
end

function tContains(source, item)
    for _, value in pairs(source) do
        if value == item then
            return true
        end
    end
    return false
end

-- Removes every array element equal to `item` and answers how many went.
function tDeleteItem(array, item)
    local before = #array
    for index = before, 1, -1 do
        if array[index] == item then
            remove(array, index)
        end
    end
    return before - #array
end

-- Removes one element by moving the last into its place: constant time, order not kept.
function tUnorderedRemove(array, index)
    local last = #array
    if index ~= last then
        array[index] = array[last]
    end
    remove(array)
end

-- Appends `item` unless it is already there. Answers the new length, or nil when nothing
-- was added.
function tInsertUnique(array, item)
    if tContains(array, item) then
        return nil
    end
    insert(array, item)
    return #array
end

function tAppendAll(array, added)
    for _, value in ipairs(added) do
        insert(array, value)
    end
end

-- Values to keys. A value held under two keys keeps whichever the walk met last.
function tInvert(source)
    local out = {}
    for key, value in pairs(source) do
        out[value] = key
    end
    return out
end

-- Every key of the table as an array, in walk order.
function tInvertToArray(source)
    local out = {}
    for key in pairs(source) do
        out[#out + 1] = key
    end
    return out
end

-- The values a predicate accepts. An index table answers a new array in the old order; any
-- other table answers the accepted values under their own keys.
function tFilter(source, predicate, isIndexTable)
    local out = {}
    if isIndexTable then
        for _, value in ipairs(source) do
            if predicate(value) then
                out[#out + 1] = value
            end
        end
    else
        for key, value in pairs(source) do
            if predicate(value) then
                out[key] = value
            end
        end
    end
    return out
end

-- Whether two tables hold the same keys with equal values. A nested table on the left only
-- needs a table across from it at the last level read; with `depth` above 1 nested tables are
-- compared the same way, one level fewer each time. Keys are compared by identity.
function tCompare(left, right, depth)
    local levels = depth or 1
    for key, value in pairs(left) do
        local other = right[key]
        if type(value) == "table" then
            if type(other) ~= "table" then
                return false
            end
            if levels > 1 and not tCompare(value, other, levels - 1) then
                return false
            end
        elseif value ~= other then
            return false
        end
    end
    for key in pairs(right) do
        if left[key] == nil then
            return false
        end
    end
    return true
end

-- Predicates and lookups over every pair.
function FindInTableIf(source, predicate)
    for key, value in pairs(source) do
        if predicate(value) then
            return key, value
        end
    end
    return nil
end

function FindValueInTableIf(source, predicate)
    local _, value = FindInTableIf(source, predicate)
    return value
end

function FindInTable(source, wanted)
    for key, value in pairs(source) do
        if value == wanted then
            return key, value
        end
    end
    return nil
end

function ContainsIf(source, predicate)
    return FindInTableIf(source, predicate) ~= nil
end

function CountTable(source)
    local count = 0
    for _ in pairs(source) do
        count = count + 1
    end
    return count
end

function TableIsEmpty(source)
    return next(source) == nil
end

function TableHasAnyEntries(source)
    return next(source) ~= nil
end

function Accumulate(source)
    local total = 0
    for _, value in pairs(source) do
        total = total + value
    end
    return total
end

function AccumulateOp(source, operation)
    local total = 0
    for _, value in pairs(source) do
        total = total + operation(value)
    end
    return total
end

-- Where a value belongs in a sorted array, by binary search. `compare(element)` answers 0 for
-- a match, a positive number when the sought value sorts after that element and a negative one
-- when it sorts before. Answers the matching index, or the index to insert at.
function FindSortedIndex(array, compare)
    local low, high = 1, #array
    while low <= high do
        local middle = math.floor((low + high) / 2)
        local verdict = compare(array[middle])
        if verdict == 0 then
            return middle
        elseif verdict > 0 then
            low = middle + 1
        else
            high = middle - 1
        end
    end
    return low
end

-- Reshapes.
function CopyValuesAsKeys(array)
    local out = {}
    for _, value in ipairs(array) do
        out[value] = value
    end
    return out
end

function CopyTransformedValuesAsKeys(array, transform)
    local out = {}
    for _, value in ipairs(array) do
        out[transform(value)] = value
    end
    return out
end

function GetKeysArray(source)
    local keys = {}
    for key in pairs(source) do
        keys[#keys + 1] = key
    end
    return keys
end

function GetValuesArray(source)
    local values = {}
    for _, value in pairs(source) do
        values[#values + 1] = value
    end
    return values
end

function GetPairsArray(source)
    local out = {}
    for key, value in pairs(source) do
        out[#out + 1] = { key = key, value = value }
    end
    return out
end

-- The keys, ordered by the values they hold, smallest first.
function GetKeysArraySortedByValue(source)
    local keys = GetKeysArray(source)
    sort(keys, function(a, b)
        return source[a] < source[b]
    end)
    return keys
end

function SwapTableEntries(left, right, key)
    left[key], right[key] = right[key], left[key]
end

-- The entry under a key, made first when it is missing. Each answers the entry and whether it
-- was made by this call.
function GetOrCreateTableEntry(source, key, default)
    local entry = source[key]
    if entry ~= nil then
        return entry, false
    end
    if default == nil then
        entry = {}
    else
        entry = default
    end
    source[key] = entry
    return entry, true
end

-- `make(key)` builds a missing entry.
function GetOrCreateTableEntryByCallback(source, key, make)
    local entry = source[key]
    if entry ~= nil then
        return entry, false
    end
    entry = make(key)
    source[key] = entry
    return entry, true
end

-- `method(owner, key)` builds a missing entry.
function GetOrCreateTableEntryByMethod(source, key, method, owner)
    local entry = source[key]
    if entry ~= nil then
        return entry, false
    end
    entry = method(owner, key)
    source[key] = entry
    return entry, true
end

function GetRandomArrayEntry(array)
    local count = #array
    if count > 0 then
        return array[math.random(count)]
    end
end

function GetRandomTableValue(source)
    return GetRandomArrayEntry(GetValuesArray(source))
end

-- Varargs kept whole. `SafePack` records how many values it was given under `n`, so a nil in
-- the middle or at the end survives the round trip through `SafeUnpack`.
function SafePack(...)
    local packed = { ... }
    packed.n = select("#", ...)
    return packed
end

function SafeUnpack(packed, first)
    return unpack(packed, first or 1, packed.n)
end

-- The recorded count of a packed table, else the length of the value. Nothing has length 0.
function SafeLength(value)
    if not value then
        return 0
    end
    if type(value) == "table" and value.n ~= nil then
        return value.n
    end
    return #value
end

-- Array walks for a generic `for`. Each step answers `index, value` and the walk ends at the
-- first nil or at the bound. Without bounds the forward walk covers the whole array and the
-- reverse walk starts at its last element.
local function stepForward(state, index)
    index = index + 1
    if index <= state.last then
        local value = state.array[index]
        if value ~= nil then
            return index, value
        end
    end
end

local function stepBackward(state, index)
    index = index - 1
    if index >= state.first then
        local value = state.array[index]
        if value ~= nil then
            return index, value
        end
    end
end

function CreateTableEnumerator(array, first, last)
    return stepForward, { array = array, last = last or math.huge }, (first or 1) - 1
end

function CreateTableReverseEnumerator(array, first, last)
    return stepBackward, { array = array, first = first or 1 }, (last or #array) + 1
end

function ipairs_reverse(array)
    return CreateTableReverseEnumerator(array)
end

-- Where two values differ, for debugging: a list of `{ path, actual, expected, reason }`
-- rows, the reason one of "type mismatch", "value mismatch", "missing in actual" and
-- "extra in actual". Tables are read `depth` levels deep (10 by default).
function CollectTableDifferences(actual, expected, path, differences, depth)
    local here = path or ""
    local found = differences or {}
    local levels = depth or 10
    if levels <= 0 then
        return found
    end
    local function note(where, a, e, reason)
        found[#found + 1] = { path = where, actual = a, expected = e, reason = reason }
    end
    local label = here == "" and "root" or here
    if type(actual) ~= type(expected) then
        note(label, actual, expected, "type mismatch")
        return found
    end
    if type(actual) ~= "table" then
        if actual ~= expected then
            note(label, actual, expected, "value mismatch")
        end
        return found
    end
    local function child(key)
        if here == "" then
            return tostring(key)
        end
        return here .. "." .. tostring(key)
    end
    for key, wanted in pairs(expected) do
        local got = actual[key]
        if got == nil then
            note(child(key), nil, wanted, "missing in actual")
        else
            CollectTableDifferences(got, wanted, child(key), found, levels - 1)
        end
    end
    for key, got in pairs(actual) do
        if expected[key] == nil then
            note(child(key), got, nil, "extra in actual")
        end
    end
    return found
end

TableUtil = {
    Constants = {
        AssociativePriorityTable = true,
        ArraylikePriorityTable = false,
        IsIndexTable = true,
    },
}

-- Calls `operation(value)` for every pair. The key is not passed.
function TableUtil.Execute(source, operation)
    for _, value in pairs(source) do
        operation(value)
    end
end

function TableUtil.ExecuteOnKeys(source, operation)
    for key in pairs(source) do
        operation(key)
    end
end

-- As `Execute`, stopping at the first value for which the operation answers something true;
-- that answer is returned.
function TableUtil.ExecuteUntil(source, operation)
    for _, value in pairs(source) do
        local answer = operation(value)
        if answer then
            return answer
        end
    end
    return nil
end

-- An array of `operation(value)` for every pair.
function TableUtil.Transform(source, operation)
    local out = {}
    for _, value in pairs(source) do
        insert(out, operation(value))
    end
    return out
end

-- Whether both tables have exactly the same keys.
function TableUtil.ContainsAllKeys(left, right)
    for key in pairs(left) do
        if right[key] == nil then
            return false
        end
    end
    for key in pairs(right) do
        if left[key] == nil then
            return false
        end
    end
    return true
end

-- Whether two arrays hold the same set of values, read through `toKey`.
function TableUtil.CompareValuesAsKeys(left, right, toKey)
    return TableUtil.ContainsAllKeys(CopyTransformedValuesAsKeys(left, toKey), CopyTransformedValuesAsKeys(right, toKey))
end

-- Claims a key: true when it was free, false when something already held it.
function TableUtil.TrySet(source, key)
    if source[key] then
        return false
    end
    source[key] = true
    return true
end

-- The first value of each kind, kept as `tFilter` keeps values. A value's kind is
-- `kindOf(value)`, or the value itself.
function TableUtil.CopyUniqueByPredicate(source, isIndexTable, kindOf)
    local seen = {}
    return tFilter(source, function(value)
        local kind = value
        if kindOf then
            kind = kindOf(value)
        end
        return TableUtil.TrySet(seen, kind)
    end, isIndexTable)
end

function TableUtil.CopyUnique(source, isIndexTable)
    return TableUtil.CopyUniqueByPredicate(source, isIndexTable)
end

-- The value whose `measure(value)` is smallest or largest.
function TableUtil.FindMin(source, measure)
    local best, bestMeasure = nil, math.huge
    for _, value in pairs(source) do
        local m = measure(value)
        if m < bestMeasure then
            best, bestMeasure = value, m
        end
    end
    return best
end

function TableUtil.FindMax(source, measure)
    local best, bestMeasure = nil, -math.huge
    for _, value in pairs(source) do
        local m = measure(value)
        if m > bestMeasure then
            best, bestMeasure = value, m
        end
    end
    return best
end

function TableUtil.GetHighestNumericalValueInTable(source)
    local highest
    for _, value in pairs(source) do
        if type(value) == "number" and (highest == nil or value > highest) then
            highest = value
        end
    end
    return highest
end

-- `row[field]` for every row a generic-for triple yields.
function TableUtil.GetTableValueListFromEnumeration(field, step, state, control)
    local out = {}
    for _, row in step, state, control do
        insert(out, row[field])
    end
    return out
end

-- Counts that answer 0 for a missing table. An index table is counted by its length.
function TableUtil.SafeCountTable(source, isIndexTable)
    if source == nil then
        return 0
    end
    if isIndexTable then
        return #source
    end
    return CountTable(source)
end

function TableUtil.SafeCountIndexTable(source)
    return TableUtil.SafeCountTable(source, true)
end

-- A table kept sorted by `before(a, b)` ("a ranks above b"), highest rank first. An
-- associative one is written as `t[key] = value` (nil removes); an array-like one takes
-- `t:Insert(value)` and refuses assignment. Read with `t[k]`/`t:Get(k)`, walk with
-- `t:Iterate(callback)` (callback(key, value), stopping when it answers true), and count with
-- `t:Size()`: `pairs`, `ipairs` and `#` see nothing. `GetTop`/`GetBottom` answer the highest and
-- lowest ranked value, `Pop` removes and answers the highest, `Clear` empties it.
function TableUtil.CreatePriorityTable(before, isAssociative)
    -- `order` holds { key, value } rows in rank order; an equal rank goes after those already in.
    local order = {}
    local queue = {}

    local function positionOfKey(key)
        if not isAssociative then
            return key
        end
        for index, row in ipairs(order) do
            if row.key == key then
                return index
            end
        end
    end

    local function place(key, value)
        if isAssociative then
            local old = positionOfKey(key)
            if old then
                remove(order, old)
            end
        end
        local low, high = 1, #order + 1
        while low < high do
            local middle = math.floor((low + high) / 2)
            if before(value, order[middle].value) then
                high = middle
            else
                low = middle + 1
            end
        end
        insert(order, low, { key = key, value = value })
    end

    local methods = {}

    function methods:Get(key)
        local index = positionOfKey(key)
        local row = index and order[index]
        return row and row.value or nil
    end

    function methods:Remove(key)
        local index = positionOfKey(key)
        if index and order[index] then
            remove(order, index)
        end
    end

    function methods:GetTop()
        return #order > 0 and order[1].value
    end

    function methods:GetBottom()
        return #order > 0 and order[#order].value
    end

    function methods:Pop()
        local top = order[1]
        if not top then
            return nil
        end
        remove(order, 1)
        return top.value
    end

    function methods:Iterate(callback)
        for index, row in ipairs(order) do
            local key = index
            if isAssociative then
                key = row.key
            end
            if callback(key, row.value) then
                return
            end
        end
    end

    function methods:Size()
        return #order
    end

    function methods:Clear()
        order = {}
    end

    if not isAssociative then
        function methods:Insert(value)
            place(nil, value)
        end
    end

    setmetatable(queue, {
        __index = function(_, key)
            local method = methods[key]
            if method ~= nil then
                return method
            end
            return methods.Get(queue, key)
        end,
        __newindex = function(_, key, value)
            if not isAssociative then
                error("an array-like priority table takes Insert and Remove, not assignment", 2)
            end
            if value == nil then
                methods.Remove(queue, key)
            else
                place(key, value)
            end
        end,
    })
    return queue
end

-- ── SortUtil ───────────────────────────────────────────────────────────────────────────────────
-- Three-way comparisons (negative, zero, positive) and a manager that turns a list of them into
-- one `table.sort` comparator: the column the user picked first, then every other column in the
-- order added, then a default that must leave no ties.

SortUtil = {}

function SortUtil.CompareNumeric(left, right)
    return Sign(left - right)
end

-- Text compared case aside.
function SortUtil.CompareUtf8i(left, right)
    return Sign(strcmputf8i(left, right))
end

local SortManagerMixin = {}

function SortManagerMixin:Init()
    self.comparatorsTbls = {}
end

-- A column: `compare(a, b)` answers a three-way result. Columns start descending.
function SortManagerMixin:InsertComparator(sortOrder, compare)
    insert(self.comparatorsTbls, { sortOrder = sortOrder, comparator = compare, ascending = false })
end

function SortManagerMixin:SetDefaultComparator(compare)
    self.defaultComparatorFunc = compare
end

-- `pick()` answers the column the list is sorted by first.
function SortManagerMixin:SetSortOrderFunc(pick)
    self.sortOrderFunc = pick
end

function SortManagerMixin:FindComparatorTbl(sortOrder)
    for _, column in ipairs(self.comparatorsTbls) do
        if column.sortOrder == sortOrder then
            return column
        end
    end
end

function SortManagerMixin:ToggleSortAscending(sortOrder)
    local column = self:FindComparatorTbl(sortOrder)
    column.ascending = not column.ascending
end

function SortManagerMixin:SetSortAscending(sortOrder, ascending)
    self:FindComparatorTbl(sortOrder).ascending = ascending
end

function SortManagerMixin:IsSortAscending(sortOrder)
    return self:FindComparatorTbl(sortOrder).ascending
end

function SortManagerMixin:CreateComparator()
    local manager = self
    local function compareBy(column, a, b)
        return NegateIf(column.comparator(a, b), column.ascending)
    end
    return function(a, b)
        local first = manager.sortOrderFunc and manager.sortOrderFunc()
        local column = first and manager:FindComparatorTbl(first)
        if column then
            local result = compareBy(column, a, b)
            if result ~= 0 then
                return result < 0
            end
        end
        for _, other in ipairs(manager.comparatorsTbls) do
            if other ~= column then
                local result = compareBy(other, a, b)
                if result ~= 0 then
                    return result < 0
                end
            end
        end
        if not manager.defaultComparatorFunc then
            error("SortManager: a default comparator that leaves no ties is required", 2)
        end
        return manager.defaultComparatorFunc(a, b)
    end
end

function SortUtil.CreateSortManager()
    local manager = CreateFromMixins(SortManagerMixin)
    manager:Init()
    return manager
end

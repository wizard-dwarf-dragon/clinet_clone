-- The macro language: bracketed conditions, the commands a macro line may name, the runner that
-- feeds a body to the chat edit box one line at a time, and what a macro shows on its button.
--
-- Loaded with one argument, the host table (macro_run.rs), and returns the table the host keeps:
-- `install_commands` (run once FrameXML has built `SlashCmdList`), `run`, `shown` and `dirty`.
--
-- Every command ends in a verb the stock UI or another binding already exposes, with the
-- arguments a click or a typed stock command would hand it. A command with no such verb is not
-- defined here.

local host = ...
local M = { dirty = false }

local strfind, strsub, strlower, strupper, gsub = string.find, string.sub, string.lower, string.upper, string.gsub
local strlen = string.len
local tonumber, tostring, type, pcall, floor = tonumber, tostring, type, pcall, math.floor
local tinsert = table.insert

local function trim(text)
    return (gsub(text, "^%s*(.-)%s*$", "%1"))
end

-- `text` cut at every `sep` byte that sits outside square brackets.
local function split(text, sep)
    local parts, depth, from = {}, 0, 1
    for at = 1, strlen(text) do
        local c = strsub(text, at, at)
        if c == "[" then
            depth = depth + 1
        elseif c == "]" then
            if depth > 0 then depth = depth - 1 end
        elseif c == sep and depth == 0 then
            tinsert(parts, strsub(text, from, at - 1))
            from = at + 1
        end
    end
    tinsert(parts, strsub(text, from))
    return parts
end

-- Every `sep`-separated piece of `text`, brackets or not.
local function pieces(text, sep)
    local parts, from = {}, 1
    while true do
        local at = strfind(text, sep, from, true)
        if not at then break end
        tinsert(parts, strsub(text, from, at - 1))
        from = at + 1
    end
    tinsert(parts, strsub(text, from))
    return parts
end

------------------------------------------------------------------------------------------------
-- The running macro
------------------------------------------------------------------------------------------------

-- One entry per body being run, innermost last: { index, button, mouse, stopped }.
local running = {}

local function top()
    return running[table.getn(running)]
end

-- StopMacro(): the innermost running body runs no further line.
function StopMacro()
    local state = top()
    if state then state.stopped = true end
end

-- GetRunningMacro() -> the index of the macro whose body is running, nil outside one and for
-- text run by RunMacroText.
function GetRunningMacro()
    local state = top()
    return state and state.index or nil
end

-- GetRunningMacroButton() -> the button name the running body was started with, nil for a body
-- an action button started.
function GetRunningMacroButton()
    local state = top()
    return state and state.button or nil
end

local function run_body(state, body)
    tinsert(running, state)
    local ran = false
    local ok, err = pcall(function()
        for _, raw in ipairs(pieces(gsub(body, "\r", "\n"), "\n")) do
            local line = trim(raw)
            -- A `#` line is a directive for the button, never a line to run.
            if line ~= "" and strsub(line, 1, 1) ~= "#" then
                ran = true
                host.fire_line(line)
                if state.stopped then break end
            end
        end
    end)
    table.remove(running)
    if not ok then error(err, 0) end
    return ran
end

-- RunMacroText(text [, button]): run `text` as a macro body. Only its first 1023 bytes run.
function RunMacroText(text, button)
    if type(text) == "number" then text = tostring(text) end
    if type(text) ~= "string" then
        error('Usage: RunMacroText("text" [, "button"])', 2)
    end
    if type(button) ~= "string" then button = nil end
    run_body({ button = button }, strsub(text, 1, 1023))
end

-- The host's entry for a macro an action button or a key ran.
function M.run(index, body, button, mouse)
    return run_body({ index = index, button = button, mouse = mouse }, body)
end

------------------------------------------------------------------------------------------------
-- Conditions
------------------------------------------------------------------------------------------------

-- A unit word as a token: itself when the unit verbs accept it, else the token of a unit by
-- that name, else nil.
local function unit_token(word)
    if pcall(UnitExists, word) then return word end
    return UnitTokenFromName(word)
end

local BUTTON_NAMES = { "leftbutton", "rightbutton", "middlebutton", "button4", "button5" }

local function any(args, test)
    for _, a in ipairs(args) do
        if test(a) then return true end
    end
    return false
end

local function never() return false end

local conditions = {
    combat = function() return UnitAffectingCombat("player") end,
    exists = function(unit) return UnitExists(unit) end,
    dead = function(unit) return UnitIsDeadOrGhost(unit) end,
    help = function(unit) return UnitExists(unit) and UnitCanAssist("player", unit) end,
    harm = function(unit) return UnitExists(unit) and UnitCanAttack("player", unit) end,
    party = function(unit) return UnitInParty(unit) end,
    raid = function(unit) return UnitInRaid(unit) end,
    group = function(_, args)
        local party, raid = GetNumPartyMembers() > 0, GetNumRaidMembers() > 0
        if not args[1] then return party or raid end
        return any(args, function(a)
            if a == "raid" then return raid end
            if a == "party" then return party or raid end
            return false
        end)
    end,
    stance = function(_, args)
        local form = GetShapeshiftForm(true)
        if not args[1] then return form > 0 end
        return any(args, function(a) return tonumber(a) == form end)
    end,
    stealth = function() return IsStealthed() end,
    mounted = function() return IsMounted() end,
    swimming = function() return IsSwimming() end,
    indoors = function() return IsIndoors() end,
    outdoors = function() return IsOutdoors() end,
    mod = function(_, args)
        if not args[1] then return IsModifierKeyDown() end
        return any(args, function(a)
            a = strlower(a)
            if a == "shift" then return IsShiftKeyDown() end
            if a == "ctrl" then return IsControlKeyDown() end
            if a == "alt" then return IsAltKeyDown() end
            -- A one-sided modifier name or a modified-click action.
            return IsModifiedClick(a)
        end)
    end,
    button = function(_, args)
        local state = top()
        local clicked = GetMouseButtonClicked()
            or (state and (state.mouse or state.button))
            or "LeftButton"
        clicked = strlower(clicked)
        return any(args, function(a)
            local n = tonumber(a)
            if n then return BUTTON_NAMES[n] == clicked end
            return strlower(a) == clicked
        end)
    end,
    bar = function(_, args)
        local page = GetActionBarPage()
        return any(args, function(a) return tonumber(a) == page end)
    end,
    bonusbar = function(_, args)
        local offset = GetBonusBarOffset()
        if not args[1] then return offset > 0 end
        return any(args, function(a) return tonumber(a) == offset end)
    end,
    pet = function(_, args)
        if not UnitExists("pet") then return false end
        if not args[1] then return true end
        local name = strlower(UnitName("pet") or "")
        local family = strlower(UnitCreatureFamily("pet") or "")
        return any(args, function(a)
            a = strlower(a)
            return a == name or a == family
        end)
    end,
    channeling = function(_, args)
        local name = UnitChannelInfo("player")
        if not name then return false end
        if not args[1] then return true end
        name = strlower(name)
        return any(args, function(a) return strlower(a) == name end)
    end,
    equipped = function(_, args)
        return any(args, function(a) return IsEquippedItemType(a) end)
    end,
    cursor = function()
        return CursorHasItem() or CursorHasSpell() or CursorHasMoney()
    end,
    -- One talent specialisation, always the first.
    spec = function(_, args)
        if not args[1] then return true end
        return any(args, function(a) return tonumber(a) == 1 end)
    end,
    known = function(_, args)
        return any(args, function(a)
            local id = tonumber(a)
            if id then return IsPlayerSpell(id) end
            return host.spell_id(a) ~= nil
        end)
    end,
    -- Nothing flies and nothing is a vehicle here.
    flying = never,
    flyable = never,
    vehicleui = never,
    unithasvehicleui = never,
}
conditions.form = conditions.stance
conditions.modifier = conditions.mod
conditions.btn = conditions.button
conditions.actionbar = conditions.bar
conditions.worn = conditions.equipped

local warned = {}

-- One bracket group. Returns whether it holds, the unit it names (nil for none), and the first
-- condition name it does not know.
local function group_holds(text)
    local unit, tests = nil, {}
    for _, raw in ipairs(pieces(text, ",")) do
        local cond = trim(raw)
        if cond ~= "" then
            local _, _, named = strfind(cond, "^@(.*)$")
            if not named then _, _, named = strfind(cond, "^target=(.*)$") end
            if named then
                unit = trim(named)
            else
                tinsert(tests, cond)
            end
        end
    end

    local token = unit
    if unit and unit ~= "none" and unit ~= "cursor" then
        token = unit_token(unit)
        if not token then return false, nil, nil end
        -- A group that only names a unit holds while that unit is there.
        if not tests[1] and not UnitExists(token) then return false, nil, nil end
    end
    local subject = token
    if not subject or subject == "none" or subject == "cursor" then subject = "target" end

    for _, cond in ipairs(tests) do
        local _, _, name, rest = strfind(cond, "^([^:]*):?(.*)$")
        local negate = false
        if not conditions[name] and strsub(name, 1, 2) == "no" then
            negate = true
            name = strsub(name, 3)
        end
        local test = conditions[name]
        if not test then return false, nil, name end
        local args = {}
        if rest ~= "" then
            for _, a in ipairs(pieces(rest, "/")) do tinsert(args, trim(a)) end
        end
        local holds = test(subject, args) and true or false
        if holds == negate then return false, nil, nil end
    end
    return true, token, nil
end

-- SecureCmdOptionParse(options [, quiet]) -> value, target, unknown
--
-- `options` is `;`-separated clauses, each zero or more `[...]` groups and then a value. A
-- clause with no group always matches; otherwise one of its groups must hold, a group being
-- comma-separated conditions that must all hold. The first matching clause answers its value and
-- the unit its group named. Nothing matching answers nil. `unknown` is the first condition name
-- met that is not a condition, said once in the chat frame unless `quiet`.
function SecureCmdOptionParse(options, quiet)
    if type(options) == "number" then options = tostring(options) end
    if type(options) ~= "string" then return nil end
    local unknown
    for _, clause in ipairs(split(options, ";")) do
        local rest = gsub(clause, "^%s+", "")
        local groups = {}
        while strsub(rest, 1, 1) == "[" do
            local close = strfind(rest, "]", 1, true)
            if not close then break end
            tinsert(groups, strsub(rest, 2, close - 1))
            rest = gsub(strsub(rest, close + 1), "^%s+", "")
        end
        local value = trim(rest)
        if not groups[1] then return value, nil, unknown end
        for _, group in ipairs(groups) do
            local holds, unit, missing = group_holds(group)
            if missing and not unknown then
                unknown = missing
                if not quiet and not warned[missing] then
                    warned[missing] = true
                    local frame = DEFAULT_CHAT_FRAME
                    if frame and frame.AddMessage then
                        frame:AddMessage("Unknown macro option: " .. missing)
                    end
                end
            end
            if holds then return value, unit, unknown end
        end
    end
    return nil, nil, unknown
end

------------------------------------------------------------------------------------------------
-- Casting and using
------------------------------------------------------------------------------------------------

-- GetActionBarPage() -> the main bar's page, 1 to 6.
function GetActionBarPage()
    return CURRENT_ACTIONBAR_PAGE or 1
end

-- GetClickFrame(name) -> the frame of that name, nil when the global of that name is not a
-- frame answering to it.
function GetClickFrame(name)
    if type(name) ~= "string" then return nil end
    local frame = getglobal(name)
    if type(frame) ~= "table" or type(frame.GetName) ~= "function" then return nil end
    local ok, own = pcall(frame.GetName, frame)
    if ok and own == name then return frame end
    return nil
end

-- What a `/cast` word names, without acting on it:
--   "bag", bag, slot [, itemID]   a bag slot
--   "inv", slot [, itemID]        a worn slot
--   "spell", idOrName, known      a spell (known is its id when the book holds it)
-- `slots` is the highest worn-slot number a bare number may mean.
local function classify(word, slots)
    local _, _, bag, slot = strfind(word, "^(%d+)%s+(%d+)$")
    if bag then
        bag, slot = tonumber(bag), tonumber(slot)
        local link = GetContainerItemLink(bag, slot)
        local _, _, id = strfind(link or "", "item:(%d+)")
        return "bag", bag, slot, tonumber(id)
    end
    local n = tonumber(word)
    if n then
        if n >= 1 and n <= slots and floor(n) == n then
            local link = GetInventoryItemLink("player", n)
            local _, _, id = strfind(link or "", "item:(%d+)")
            return "inv", n, tonumber(id)
        end
        return "spell", n, IsPlayerSpell(n) and n or nil
    end
    local kind, a, b, id = host.find_item(word)
    if kind == "bag" then return "bag", a, b, id end
    if kind == "inv" then return "inv", a, id end
    return "spell", word, host.spell_id(word)
end

local function use_item(kind, a, b)
    -- A use at an open merchant, bank or repair cursor is a sale, a deposit or a repair. A macro
    -- line uses an item or does nothing.
    if host.use_blocked() then return false end
    if kind == "bag" then
        UseContainerItem(a, b)
    else
        UseInventoryItem(a)
    end
    return true
end

local function cast_spell(spell, unit, toggle)
    if unit == "cursor" then
        C_Spell.CastAtCursor(spell)
    elseif not toggle then
        CastSpellNoToggle(spell, (unit and unit ~= "none") and unit or nil)
    elseif unit and unit ~= "target" and unit ~= "none" then
        C_Spell.CastAtUnit(spell, unit)
    elseif type(spell) == "number" then
        CastSpellByID(spell)
    else
        CastSpellByName(spell)
    end
end

-- Act on one `/cast` word. Returns "item" or "spell" for what was asked of the client, nil for
-- an empty word, and beside it the spell's id when the book holds it.
local function act(word, unit)
    local toggle = true
    if strsub(word, 1, 1) == "!" then
        toggle = false
        word = trim(strsub(word, 2))
    end
    if word == "" then return nil end
    local kind, a, b = classify(word, 19)
    if kind == "spell" then
        cast_spell(a, unit, toggle)
        return "spell", b
    end
    use_item(kind, a, b)
    return "item"
end

------------------------------------------------------------------------------------------------
-- Sequences and random picks
------------------------------------------------------------------------------------------------

-- Keyed by the command's own text: { step, entries, reset = { target, combat, shift, ctrl, alt,
-- seconds }, pressed }.
local sequences = {}
-- The sequence whose step was last asked for and the spell id that step casts.
local awaiting
-- Keyed by the command's text: the entry a random pick is holding until a cast succeeds.
local held = {}
local held_awaiting

local function parse_sequence(text)
    local seq = { step = 1, entries = {}, reset = {} }
    local _, last, spec = strfind(text, "^reset=(%S+)%s*")
    if spec then
        text = strsub(text, last + 1)
        for _, word in ipairs(pieces(spec, "/")) do
            word = strlower(word)
            if tonumber(word) then
                seq.reset.seconds = tonumber(word)
            else
                seq.reset[word] = true
            end
        end
    end
    for _, entry in ipairs(pieces(text, ",")) do
        entry = trim(entry)
        if entry ~= "" then tinsert(seq.entries, entry) end
    end
    return seq
end

local function sequence(text)
    local seq = sequences[text]
    if not seq then
        seq = parse_sequence(text)
        sequences[text] = seq
    end
    return seq
end

-- Whether an entry can be acted on at all: a spell the book holds, or an item.
local function castable(entry)
    local word = entry
    if strsub(word, 1, 1) == "!" then word = trim(strsub(word, 2)) end
    if word == "" then return false end
    local kind, _, known = classify(word, 19)
    return kind ~= "spell" or known ~= nil
end

local function advance(seq)
    local count = table.getn(seq.entries)
    seq.step = seq.step + 1
    if seq.step > count then seq.step = 1 end
end

-- The step a sequence is on, moved past entries that cannot be cast.
local function current_step(seq)
    local count = table.getn(seq.entries)
    for _ = 1, count do
        if castable(seq.entries[seq.step]) then return seq.entries[seq.step] end
        advance(seq)
    end
    return nil
end

local function press_sequence(text, unit)
    local seq = sequence(text)
    local reset, now = seq.reset, GetTime()
    if (reset.seconds and seq.pressed and now - seq.pressed > reset.seconds)
        or (reset.shift and IsShiftKeyDown())
        or (reset.ctrl and IsControlKeyDown())
        or (reset.alt and IsAltKeyDown()) then
        seq.step = 1
    end
    seq.pressed = now
    local entry = current_step(seq)
    if not entry then return end
    local kind, id = act(entry, unit)
    if kind == "spell" then
        -- The step moves on when this cast is reported to have succeeded.
        awaiting = { seq = seq, id = id }
    elseif kind == "item" then
        awaiting = nil
        advance(seq)
    end
end

local function press_random(text, unit)
    local entry = held[text]
    if not entry then
        local entries = {}
        for _, e in ipairs(pieces(text, ",")) do
            e = trim(e)
            if e ~= "" then tinsert(entries, e) end
        end
        local count = table.getn(entries)
        if count == 0 then return end
        entry = entries[math.random(count)]
        held[text] = entry
    end
    local kind, id = act(entry, unit)
    if kind == "spell" then
        held_awaiting = { text = text, id = id }
    else
        held[text] = nil
    end
end

local function on_event()
    if event == "UNIT_SPELLCAST_SUCCEEDED" then
        if arg1 ~= "player" then return end
        if awaiting and (not awaiting.id or awaiting.id == arg3) then
            advance(awaiting.seq)
            awaiting = nil
            M.dirty = true
        end
        if held_awaiting and (not held_awaiting.id or held_awaiting.id == arg3) then
            held[held_awaiting.text] = nil
            held_awaiting = nil
        end
        return
    end
    local key = event == "PLAYER_TARGET_CHANGED" and "target" or "combat"
    for _, seq in pairs(sequences) do
        if seq.reset[key] and seq.step ~= 1 then
            seq.step = 1
            M.dirty = true
        end
    end
end

------------------------------------------------------------------------------------------------
-- The commands
------------------------------------------------------------------------------------------------

-- name -> { aliases, handler }. A handler takes the text after the command.
local commands = {}

local function define(name, aliases, handler)
    commands[name] = { aliases = aliases, handler = handler }
end

-- A handler that runs `verb` when the line's conditions hold, handing it the value and unit.
local function when(verb)
    return function(msg)
        local value, unit = SecureCmdOptionParse(msg)
        if value then verb(value, unit) end
    end
end

local function reverse(value)
    return value == "1" and 1 or nil
end

local function cast_line(value, unit)
    act(value, unit)
end

define("CAST", { "/cast", "/spell", "/use" }, when(cast_line))
define("CASTSEQUENCE", { "/castsequence" }, when(function(value, unit)
    if value ~= "" then press_sequence(value, unit) end
end))
define("CASTRANDOM", { "/castrandom", "/userandom" }, when(function(value, unit)
    if value ~= "" then press_random(value, unit) end
end))

define("STOPCASTING", { "/stopcasting" }, when(function() SpellStopCasting() end))
define("STOPMACRO", { "/stopmacro" }, when(function() StopMacro() end))
define("CANCELFORM", { "/cancelform" }, when(function() CancelShapeshiftForm() end))
define("DISMOUNT", { "/dismount" }, when(function() Dismount() end))
define("CANCELAURA", { "/cancelaura" }, when(function(value)
    if value == "" then return end
    local aura = C_UnitAuras.GetAuraDataBySpellName("player", value, "HELPFUL")
    if aura and aura.spellId then C_Spell.CancelSpellByID(aura.spellId) end
end))

define("EQUIP", { "/equip" }, when(function(value)
    if value == "" then return end
    local kind, bag, slot, _, equippable = host.find_item(value)
    -- Only an item that is in a bag and can be worn: using anything else would use it.
    if kind == "bag" and equippable then use_item("bag", bag, slot) end
end))
define("EQUIPSLOT", { "/equipslot" }, when(function(value)
    local _, _, slot, item = strfind(value, "^(%d+)%s+(.+)$")
    slot = tonumber(slot)
    if slot and slot >= 1 and slot <= 19 then C_Item.EquipItemByName(item, slot) end
end))

define("CHANGEACTIONBAR", { "/changeactionbar" }, when(function(value)
    local page = tonumber(value)
    if page and page >= 1 and page <= (NUM_ACTIONBAR_PAGES or 6) and floor(page) == page then
        CURRENT_ACTIONBAR_PAGE = page
        ChangeActionBarPage(page)
    end
end))
define("SWAPACTIONBAR", { "/swapactionbar" }, when(function(value)
    local _, _, a, b = strfind(value, "^(%d+)%s+(%d+)$")
    a, b = tonumber(a), tonumber(b)
    local pages = NUM_ACTIONBAR_PAGES or 6
    if not a or a < 1 or a > pages or b < 1 or b > pages then return end
    local page = GetActionBarPage() == a and b or a
    CURRENT_ACTIONBAR_PAGE = page
    ChangeActionBarPage(page)
end))

define("PETATTACK", { "/petattack" }, when(function() PetAttack() end))
define("PETFOLLOW", { "/petfollow" }, when(function() PetFollow() end))
define("PETSTAY", { "/petstay" }, when(function() PetWait() end))
define("PETPASSIVE", { "/petpassive" }, when(function() PetPassiveMode() end))
define("PETDEFENSIVE", { "/petdefensive" }, when(function() PetDefensiveMode() end))
define("PETAGGRESSIVE", { "/petaggressive" }, when(function() PetAggressiveMode() end))

-- The pet bar slot holding a spell of that name and whether it is autocasting; nil for no such
-- slot or one that cannot autocast.
local function pet_autocast(name)
    name = strlower(name)
    for slot = 1, NUM_PET_ACTION_SLOTS or 10 do
        local spell, _, _, _, _, allowed, enabled = GetPetActionInfo(slot)
        if spell and strlower(spell) == name and allowed then
            return slot, enabled and true or false
        end
    end
    return nil
end

local function autocast(want)
    return when(function(value)
        if value == "" then return end
        local slot, enabled = pet_autocast(value)
        if slot and (want == nil or want ~= enabled) then TogglePetAutocast(slot) end
    end)
end
define("PETAUTOCASTON", { "/petautocaston" }, autocast(true))
define("PETAUTOCASTOFF", { "/petautocastoff" }, autocast(false))
define("PETAUTOCASTTOGGLE", { "/petautocasttoggle" }, autocast(nil))

define("CLICK", { "/click" }, when(function(value)
    local _, _, name, button = strfind(value, "^(%S+)%s*(%S*)")
    if not name then return end
    local frame = GetClickFrame(name)
    if frame and type(frame.Click) == "function" then
        frame:Click(button ~= "" and button or "LeftButton")
    end
end))

define("TARGETEXACT", { "/targetexact" }, when(function(value, unit)
    if unit and unit ~= "none" and unit ~= "cursor" then
        TargetUnit(unit)
    elseif value ~= "" then
        TargetByName(value, 1)
    end
end))
define("CLEARTARGET", { "/cleartarget" }, when(function() ClearTarget() end))
define("TARGETLASTTARGET", { "/targetlasttarget" }, when(function() TargetLastTarget() end))
define("TARGETLASTENEMY", { "/targetlastenemy" }, when(function() TargetLastEnemy() end))
define("TARGETENEMY", { "/targetenemy" }, when(function(v) TargetNearestEnemy(reverse(v)) end))
define("TARGETFRIEND", { "/targetfriend" }, when(function(v) TargetNearestFriend(reverse(v)) end))
define("TARGETENEMYPLAYER", { "/targetenemyplayer" }, when(function(v)
    TargetNearestEnemyPlayer(reverse(v))
end))
define("TARGETFRIENDPLAYER", { "/targetfriendplayer" }, when(function(v)
    TargetNearestFriendPlayer(reverse(v))
end))
define("TARGETPARTY", { "/targetparty" }, when(function(v) TargetNearestPartyMember(reverse(v)) end))
define("TARGETRAID", { "/targetraid" }, when(function(v) TargetNearestRaidMember(reverse(v)) end))

-- The stock handler for `/target`, `/assist` and `/follow` keeps every line with no bracket in
-- it; a bracketed line is parsed here and ends in the unit verb, or in the stock handler with
-- the value the conditions chose.
local function unit_command(stock, by_unit, on_none)
    return function(msg, ...)
        if type(msg) ~= "string" or not strfind(msg, "[", 1, true) then
            if stock then return stock(msg, ...) end
            return
        end
        local value, unit = SecureCmdOptionParse(msg)
        if not value then return end
        if unit == "none" then
            if on_none then on_none() end
        elseif unit and unit ~= "cursor" then
            by_unit(unit)
        elseif stock then
            return stock(value, ...)
        end
    end
end

local frame

-- Register every command with the chat edit box's own table. Runs once FrameXML has assigned
-- `SlashCmdList`; the frame that follows cast results is made on the first run.
function M.install_commands()
    if type(SlashCmdList) ~= "table" then return end
    for name, command in pairs(commands) do
        for i, alias in ipairs(command.aliases) do
            setglobal("SLASH_" .. name .. i, alias)
        end
        SlashCmdList[name] = command.handler
    end
    SlashCmdList["TARGET"] = unit_command(SlashCmdList["TARGET"], function(unit) TargetUnit(unit) end,
        function() ClearTarget() end)
    SlashCmdList["ASSIST"] = unit_command(SlashCmdList["ASSIST"], function(unit) AssistUnit(unit) end)
    SlashCmdList["FOLLOW"] = unit_command(SlashCmdList["FOLLOW"], function(unit) FollowUnit(unit) end)
    if not frame then
        frame = CreateFrame("Frame")
        frame:RegisterEvent("UNIT_SPELLCAST_SUCCEEDED")
        frame:RegisterEvent("PLAYER_TARGET_CHANGED")
        frame:RegisterEvent("PLAYER_REGEN_ENABLED")
        frame:SetScript("OnEvent", on_event)
    end
end

------------------------------------------------------------------------------------------------
-- What a macro shows
------------------------------------------------------------------------------------------------

-- Command word (lower case, with its slash) -> how its value names what the button shows.
local shows = {
    ["/cast"] = "cast", ["/spell"] = "cast", ["/use"] = "cast",
    ["/castsequence"] = "sequence",
    ["/castrandom"] = "random", ["/userandom"] = "random",
    ["/equip"] = "item", ["/equipslot"] = "slotitem",
}

-- A word as what the button shows: "spell", id / "item", id / "none" / "unresolved".
-- `directive` widens the worn-slot numbers to the bag slots and reads `spell:N` and `none`.
local function shown_word(word, directive)
    if strsub(word, 1, 1) == "!" then word = trim(strsub(word, 2)) end
    if word == "" then return "none" end
    if directive then
        if strlower(word) == "none" then return "none" end
        local _, _, id = strfind(word, "^spell:(%d+)$")
        if id then return "spell", tonumber(id) end
    end
    local _, _, linked = strfind(word, "item:(%d+)")
    if linked then return "item", tonumber(linked) end
    local kind, a, b, c = classify(word, directive and 23 or 19)
    if kind == "bag" then
        if c then return "item", c end
        return "none"
    elseif kind == "inv" then
        if b then return "item", b end
        return "none"
    end
    -- A spell named by number shows whether or not the book holds it.
    if type(a) == "number" then return "spell", a end
    if b then return "spell", b end
    if directive then return "none" end
    return "unresolved"
end

local function first_entry(text)
    local _, last = strfind(text, "^reset=%S+%s*")
    if last then text = strsub(text, last + 1) end
    local entry = pieces(text, ",")[1]
    return trim(entry or "")
end

-- What a body's action lines show: the first line whose conditions hold, reading no further
-- than the first line with no condition. nil when no line is an action line at all, or when a
-- condition is not one this client knows, which leaves the button to the engine's own reading.
local function shown_by_lines(lines)
    local seen = false
    for _, line in ipairs(lines) do
        local _, _, word, rest = strfind(line, "^(/%S+)%s*(.*)$")
        local how = word and shows[strlower(word)]
        if how then
            seen = true
            local value, _, unknown = SecureCmdOptionParse(rest, true)
            if unknown then return nil end
            if value then
                if how == "sequence" then
                    local seq = sequence(value)
                    value = current_step(seq) or first_entry(value)
                elseif how == "random" then
                    value = first_entry(value)
                elseif how == "slotitem" then
                    local _, _, item = strfind(value, "^%d+%s+(.+)$")
                    value = item or ""
                end
                if value ~= "" then return shown_word(value, false) end
            end
            if not strfind(rest, "[", 1, true) then break end
        end
    end
    if seen then return "none" end
    return nil
end

-- Per macro index: what SetMacroSpell/SetMacroItem asked for, held while the body is unchanged.
local chosen = {}
-- Per macro index: what C_Macro.SetMacroDisplay asked for, held until released.
local display = {}

-- The host's question for one macro: "spell", id / "item", id / "none" / "unresolved" / nil.
function M.shown(index, body)
    local pinned = display[index]
    if pinned then
        if pinned.kind then return pinned.kind, pinned.id end
        return "none"
    end
    local pick = chosen[index]
    if pick then
        if pick.body == body then return pick.kind, pick.id end
        chosen[index] = nil
    end

    local lines = {}
    for _, raw in ipairs(pieces(gsub(body, "\r", "\n"), "\n")) do
        local line = trim(raw)
        if line ~= "" then tinsert(lines, line) end
    end
    for _, line in ipairs(lines) do
        local lower = strlower(line)
        local rest
        if strsub(lower, 1, 12) == "#showtooltip" then
            rest = strsub(line, 13)
        elseif strsub(lower, 1, 5) == "#show" then
            rest = strsub(line, 6)
        end
        if rest then
            local value, _, unknown = SecureCmdOptionParse(rest, true)
            if unknown then return nil end
            if not value then return "none" end
            if value ~= "" then return shown_word(value, true) end
            break
        end
    end
    return shown_by_lines(lines)
end

-- A macro argument as an index holding a macro, nil otherwise.
local function macro_index(macro)
    local index = macro
    if type(macro) == "string" and not tonumber(macro) then
        index = GetMacroIndexByName(macro)
    end
    index = tonumber(index)
    if not index or index < 1 or not GetMacroInfo(index) then return nil end
    return index
end

local function choose(index, kind, id, known)
    chosen[index] = { kind = kind, id = id, body = host.body(index) }
    M.dirty = true
    if known then return 1 end
    return nil
end

-- SetMacroSpell(macro, spell [, target]) -> 1 when the book holds the spell, nil when the button
-- shows it greyed, nothing for a macro that does not exist. The button shows that spell until
-- the macro's body changes. `target` is accepted and unread.
function SetMacroSpell(macro, spell, target)
    if type(spell) ~= "string" and type(spell) ~= "number" then
        error("Usage: SetMacroSpell(macro, spell [,target])", 2)
    end
    local index = macro_index(macro)
    if not index then return end
    local id = tonumber(spell)
    if id then return choose(index, "spell", id, IsPlayerSpell(id)) end
    id = host.spell_id(spell)
    if id then return choose(index, "spell", id, true) end
    chosen[index] = { kind = "unresolved", body = host.body(index) }
    M.dirty = true
    return nil
end

-- SetMacroItem(macro, item [, target]) -> 1 when the item is worn or carried, nil when the
-- button shows it greyed, nothing for a macro that does not exist.
function SetMacroItem(macro, item, target)
    if type(item) ~= "string" and type(item) ~= "number" then
        error("Usage: SetMacroItem(macro, item [,target])", 2)
    end
    local index = macro_index(macro)
    if not index then return end
    local id = tonumber(item)
    if not id then
        local _, _, linked = strfind(item, "item:(%d+)")
        id = tonumber(linked)
    end
    if id then return choose(index, "item", id, (C_Item.GetItemCount(id) or 0) > 0) end
    local kind, _, _, found = host.find_item(item)
    if kind then return choose(index, "item", found, true) end
    chosen[index] = { kind = "unresolved", body = host.body(index) }
    M.dirty = true
    return nil
end

if type(C_Macro) ~= "table" then C_Macro = {} end

-- C_Macro.SetMacroDisplay(slot, value [, unit]) -> true when `value` named a spell or an item.
-- `false` shows the macro's own icon and nothing else, nil hands the button back to the body.
-- The choice outlives edits to the macro.
function C_Macro.SetMacroDisplay(slot, value, unit)
    if unit ~= nil then
        if type(unit) ~= "string" or not pcall(UnitExists, unit) then
            error("Unknown unit name: " .. tostring(unit), 2)
        end
    end
    local index = tonumber(slot)
    if not index then return false end
    M.dirty = true
    if value == nil then
        display[index] = nil
        return false
    end
    if value == false then
        display[index] = {}
        return false
    end
    if type(value) ~= "string" and type(value) ~= "number" then return false end
    local kind, id = shown_word(tostring(value), true)
    if kind == "spell" or kind == "item" then
        display[index] = { kind = kind, id = id }
        return true
    end
    return false
end

return M

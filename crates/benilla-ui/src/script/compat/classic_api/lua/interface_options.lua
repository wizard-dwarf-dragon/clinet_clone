-- The Interface Options window of later clients, as ClassicAPI gives it to 1.12: the window an
-- addon lists its option panel in. `InterfaceOptions_AddCategory(panel)` adds a panel under its
-- `name` (under the category `panel.parent` names, when it names one), and
-- `InterfaceOptionsFrame_OpenToCategory(panel or name)` opens the window on it. The window keeps
-- the later clients' frame names, which addons and libraries read: `InterfaceOptionsFrame`, the
-- list `InterfaceOptionsFrameAddOns` with its `buttons`, `buttonHeight` and `update`, its scroll
-- frame `InterfaceOptionsFrameAddOnsList`, the panel area `InterfaceOptionsFramePanelContainer`
-- with its `displayedPanel`, and the category list `INTERFACEOPTIONS_ADDONCATEGORIES`.
--
-- Okay and Cancel call each panel's `okay` / `cancel`; Escape is Cancel. Defaults calls `default`
-- on the panel shown, and showing a panel calls its `refresh`. The game menu gets an AddOn Options
-- button under its Options button, and a window opened from it gives the game menu back when it
-- closes.
--
-- The window is built on first use: this file runs before FrameXML, and every name it builds on
-- (`UIParent`, `GameMenuFrame`, the stock button templates) exists only once an addon can call it.
-- So the window and its game menu button exist once an addon has listed a panel or opened the
-- window, and not before.

INTERFACEOPTIONS_ADDONCATEGORIES = {}

local ROW, LIST_WIDTH = 18, 185
local frame, list, scroll, container

local function report(failure)
    local handler = geterrorhandler and geterrorhandler()
    if handler then handler(failure) end
end

-- Runs one of a panel's handlers; a raise is reported and the others still run.
local function call(panel, method)
    local fn = type(panel) == "table" and panel[method]
    if type(fn) ~= "function" then return end
    local ok, failure = pcall(fn, panel)
    if not ok then report(failure) end
end

local function each(method)
    local categories = INTERFACEOPTIONS_ADDONCATEGORIES
    for i = 1, table.getn(categories) do call(categories[i], method) end
end

local function find(name)
    local categories = INTERFACEOPTIONS_ADDONCATEGORIES
    for i = 1, table.getn(categories) do
        if categories[i].name == name then return categories[i] end
    end
end

local function hasChildren(panel)
    local categories = INTERFACEOPTIONS_ADDONCATEGORIES
    for i = 1, table.getn(categories) do
        if categories[i].parent == panel.name then return true end
    end
    return false
end

-- The rows the list shows: every top-level category, and the children of an expanded one.
local function visible()
    local rows = {}
    local categories = INTERFACEOPTIONS_ADDONCATEGORIES
    for i = 1, table.getn(categories) do
        local panel = categories[i]
        local parent = panel.parent and find(panel.parent)
        if not parent or not parent.collapsed then rows[table.getn(rows) + 1] = panel end
    end
    return rows
end

local DIALOG_BACKDROP = {
    bgFile = "Interface\\DialogFrame\\UI-DialogBox-Background",
    edgeFile = "Interface\\DialogFrame\\UI-DialogBox-Border",
    tile = true, tileSize = 32, edgeSize = 32,
    insets = { left = 11, right = 12, top = 12, bottom = 11 },
}
local INSET_BACKDROP = {
    edgeFile = "Interface\\Tooltips\\UI-Tooltip-Border",
    tile = true, tileSize = 16, edgeSize = 16,
    insets = { left = 5, right = 5, top = 5, bottom = 5 },
}

function InterfaceAddOnsList_Update()
    if not frame then return end
    local rows = visible()
    local offset = FauxScrollFrame_GetOffset(scroll)
    local shown = container.displayedPanel
    for i = 1, table.getn(list.buttons) do
        local button = list.buttons[i]
        local panel = rows[i + offset]
        if panel then
            local child = panel.parent ~= nil
            button.element = panel
            button.text:SetText(panel.name)
            button.text:ClearAllPoints()
            button.text:SetPoint("LEFT", button, "LEFT", child and 20 or 8, 0)
            button.text:SetPoint("RIGHT", button, "RIGHT", -18, 0)
            if child then
                button.text:SetTextColor(1, 1, 1)
            else
                button.text:SetTextColor(1, 0.82, 0)
            end
            if not child and hasChildren(panel) then
                local state = panel.collapsed and "Plus" or "Minus"
                button.toggle:SetNormalTexture("Interface\\Buttons\\UI-" .. state .. "Button-Up")
                button.toggle:SetPushedTexture("Interface\\Buttons\\UI-" .. state .. "Button-Down")
                button.toggle:Show()
            else
                button.toggle:Hide()
            end
            if panel == shown then button:LockHighlight() else button:UnlockHighlight() end
            button:Show()
        else
            button.element = nil
            button:Hide()
        end
    end
    FauxScrollFrame_Update(scroll, table.getn(rows), table.getn(list.buttons), ROW)
end

local function display(panel)
    local shown = container.displayedPanel
    if shown and shown ~= panel then shown:Hide() end
    container.displayedPanel = panel
    panel:SetParent(container)
    panel:ClearAllPoints()
    panel:SetPoint("TOPLEFT", container, "TOPLEFT", 4, -4)
    panel:SetPoint("BOTTOMRIGHT", container, "BOTTOMRIGHT", -4, 4)
    call(panel, "refresh")
    panel:Show()
    InterfaceAddOnsList_Update()
end

function InterfaceOptionsListButton_OnClick(button)
    button = button or this
    if button and button.element then display(button.element) end
end

function InterfaceOptionsListButton_ToggleSubCategories(button)
    button = button or this
    local panel = button and button.element
    if not panel then return end
    panel.collapsed = not panel.collapsed
    InterfaceAddOnsList_Update()
end

local function listButton(index)
    local button = CreateFrame("Button", "InterfaceOptionsFrameAddOnsButton" .. index, list)
    button:SetHeight(ROW)
    button:SetPoint("LEFT", list, "LEFT", 5, 0)
    button:SetPoint("RIGHT", list, "RIGHT", -28, 0)
    if index == 1 then
        button:SetPoint("TOP", list, "TOP", 0, -8)
    else
        button:SetPoint("TOP", list.buttons[index - 1], "BOTTOM", 0, 0)
    end
    local text = button:CreateFontString(button:GetName() .. "Text", "ARTWORK", "GameFontNormal")
    text:SetJustifyH("LEFT")
    text:SetHeight(ROW)
    button.text = text
    local highlight = button:CreateTexture(nil, "HIGHLIGHT")
    highlight:SetTexture("Interface\\QuestFrame\\UI-QuestTitleHighlight")
    highlight:SetBlendMode("ADD")
    highlight:SetAllPoints(button)
    button:SetHighlightTexture(highlight)
    local toggle = CreateFrame("Button", button:GetName() .. "Toggle", button)
    toggle:SetWidth(14)
    toggle:SetHeight(14)
    toggle:SetPoint("RIGHT", button, "RIGHT", -2, 0)
    toggle:SetScript("OnClick", function() InterfaceOptionsListButton_ToggleSubCategories(button) end)
    toggle:Hide()
    button.toggle = toggle
    button:SetScript("OnClick", function() InterfaceOptionsListButton_OnClick(button) end)
    return button
end

-- Closes the window after Okay or Cancel has run; Escape and every other close is Cancel.
local function close(method)
    frame.handled = true
    each(method)
    HideUIPanel(frame)
end

local function panelButton(name, label, point, x, onClick)
    local button = CreateFrame("Button", name, frame, "UIPanelButtonTemplate")
    button:SetWidth(96)
    button:SetHeight(22)
    button:SetPoint(point, frame, point, x, 16)
    button:SetText(label)
    button:SetScript("OnClick", onClick)
    return button
end

-- The game menu's button, right under its Options button: what hung below Options hangs below
-- it, and the menu grows by its height.
local function addMenuButton()
    local menu, above = GameMenuFrame, GameMenuButtonOptions
    if not (menu and above) or GameMenuButtonAddOnOptions then return end
    local button = CreateFrame("Button", "GameMenuButtonAddOnOptions", menu, "GameMenuButtonTemplate")
    button:SetText("AddOn Options")
    local children = { menu:GetChildren() }
    for i = 1, table.getn(children) do
        local child = children[i]
        local point, relativeTo, relativePoint, x, y = child:GetPoint(1)
        if child ~= button and relativeTo == above then
            child:ClearAllPoints()
            child:SetPoint(point, button, relativePoint, x, y)
        end
    end
    button:SetPoint("TOPLEFT", above, "BOTTOMLEFT", 0, 0)
    menu:SetHeight(menu:GetHeight() + button:GetHeight())
    button:SetScript("OnClick", function()
        PlaySound("igMainMenuOption")
        HideUIPanel(menu)
        frame.lastFrame = menu
        ShowUIPanel(frame)
    end)
end

local function build()
    if frame then return frame end
    frame = CreateFrame("Frame", "InterfaceOptionsFrame", UIParent)
    frame:Hide()
    frame:SetWidth(648)
    frame:SetHeight(568)
    frame:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
    frame:SetFrameStrata("DIALOG")
    frame:SetToplevel(true)
    frame:EnableMouse(true)
    frame:SetBackdrop(DIALOG_BACKDROP)
    local header = frame:CreateTexture(nil, "ARTWORK")
    header:SetTexture("Interface\\DialogFrame\\UI-DialogBox-Header")
    header:SetWidth(360)
    header:SetHeight(64)
    header:SetPoint("TOP", frame, "TOP", 0, 12)
    local title = frame:CreateFontString(nil, "OVERLAY", "GameFontNormal")
    title:SetPoint("TOP", header, "TOP", 0, -14)
    title:SetText(UIOPTIONS_MENU or "Interface Options")
    if UIPanelWindows then
        UIPanelWindows["InterfaceOptionsFrame"] = { area = "center", pushable = 0, whileDead = 1 }
    end

    list = CreateFrame("Frame", "InterfaceOptionsFrameAddOns", frame)
    list:SetWidth(LIST_WIDTH)
    list:SetPoint("TOPLEFT", frame, "TOPLEFT", 22, -40)
    list:SetPoint("BOTTOMLEFT", frame, "BOTTOMLEFT", 22, 50)
    list:SetBackdrop(INSET_BACKDROP)
    list:SetBackdropBorderColor(0.6, 0.6, 0.6, 1)
    list.buttonHeight = ROW
    list.update = InterfaceAddOnsList_Update
    list.buttons = {}
    local rows = math.floor((568 - 90 - 16) / ROW)
    for i = 1, rows do list.buttons[i] = listButton(i) end

    scroll = CreateFrame("ScrollFrame", "InterfaceOptionsFrameAddOnsList", list, "FauxScrollFrameTemplate")
    scroll:SetPoint("TOPLEFT", list, "TOPLEFT", 0, -8)
    scroll:SetPoint("BOTTOMRIGHT", list, "BOTTOMRIGHT", -30, 8)
    scroll:SetScript("OnVerticalScroll", function()
        FauxScrollFrame_OnVerticalScroll(ROW, InterfaceAddOnsList_Update)
    end)

    container = CreateFrame("Frame", "InterfaceOptionsFramePanelContainer", frame)
    container:SetPoint("TOPLEFT", list, "TOPRIGHT", 16, 0)
    container:SetPoint("BOTTOMRIGHT", frame, "BOTTOMRIGHT", -22, 50)
    container:SetBackdrop(INSET_BACKDROP)
    container:SetBackdropBorderColor(0.6, 0.6, 0.6, 1)

    panelButton("InterfaceOptionsFrameCancel", CANCEL or "Cancel", "BOTTOMRIGHT", -16,
        function() close("cancel") end)
    panelButton("InterfaceOptionsFrameOkay", OKAY or "Okay", "BOTTOMRIGHT", -114,
        function() close("okay") end)
    panelButton("InterfaceOptionsFrameDefaults", DEFAULTS or "Defaults", "BOTTOMLEFT", 16,
        function() call(container.displayedPanel, "default") end)

    frame:SetScript("OnShow", function()
        frame.handled = nil
        InterfaceAddOnsList_Update()
    end)
    frame:SetScript("OnHide", function()
        if not frame.handled then each("cancel") end
        frame.handled = nil
        local back = frame.lastFrame
        frame.lastFrame = nil
        if back then ShowUIPanel(back) end
    end)
    if UISpecialFrames then table.insert(UISpecialFrames, "InterfaceOptionsFrame") end
    addMenuButton()
    return frame
end

-- `addOn` and `position` are accepted for the later clients' signature; a panel is listed in the
-- order it was added, a child after its parent's last child.
function InterfaceOptions_AddCategory(panel, addOn, position)
    if type(panel) ~= "table" or type(panel.name) ~= "string" then
        error("Usage: InterfaceOptions_AddCategory(panel): the panel needs a name", 2)
    end
    build()
    local categories = INTERFACEOPTIONS_ADDONCATEGORIES
    local count = table.getn(categories)
    local at = count + 1
    if panel.parent then
        for i = 1, count do
            local other = categories[i]
            if other.name == panel.parent then
                -- A category with children starts collapsed.
                if other.collapsed == nil then other.collapsed = true end
                at = i + 1
                while categories[at] and categories[at].parent == panel.parent do at = at + 1 end
                break
            end
        end
    end
    table.insert(categories, at, panel)
    panel:SetParent(container)
    panel:Hide()
    if frame:IsShown() then InterfaceAddOnsList_Update() end
end

function InterfaceOptionsFrame_OpenToCategory(panel)
    build()
    if type(panel) == "string" then panel = find(panel) end
    if type(panel) ~= "table" then return end
    local parent = panel.parent and find(panel.parent)
    if parent then parent.collapsed = false end
    if not frame:IsShown() then ShowUIPanel(frame) end
    display(panel)
end

function InterfaceOptionsFrame_Show()
    build()
    if frame:IsShown() then HideUIPanel(frame) else ShowUIPanel(frame) end
end

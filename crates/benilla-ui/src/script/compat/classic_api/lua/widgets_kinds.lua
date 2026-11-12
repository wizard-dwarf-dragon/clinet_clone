-- Methods of single widget kinds that are sums of what the kind already answers: Button,
-- EditBox, FontString and Font, Model, StatusBar, Texture and GameTooltip.
--
-- The chunk returns its installer. `W` holds the method tables by class name, and `W.fire` runs
-- one of a widget's scripts the way the engine runs it.
return function(W)
    local getn, floor = table.getn, math.floor

    local function kept()
        return setmetatable({}, { __mode = "k" })
    end

    local function label(self)
        return (self.GetName and self:GetName()) or "<unnamed>"
    end

    local function each(tables, install)
        for i = 1, getn(tables) do install(tables[i]) end
    end

    -- ── Button ───────────────────────────────────────────────────────────────────────────────
    each({ W.Button, W.CheckButton, W.LootButton }, function(m)
        function m.SetFormattedText(self, format, ...)
            local kind = type(format)
            if kind ~= "string" and kind ~= "number" then
                error("Usage: " .. label(self) .. ":SetFormattedText(\"format\"[, ...])", 2)
            end
            self:SetText(string.format(format, ...))
        end
    end)

    -- ── EditBox ──────────────────────────────────────────────────────────────────────────────
    local box = W.EditBox

    function box.HasText(self)
        local text = self:GetText()
        return text ~= nil and text ~= ""
    end

    -- The lines go and the limit stays.
    function box.ClearHistory(self)
        local limit = self:GetHistoryLines()
        self:SetHistoryLines(0)
        self:SetHistoryLines(limit)
    end

    -- The enabled flag. Each call runs its script, whether or not the state changed, and a box
    -- that is disabled gives up the keyboard.
    local disabled = kept()
    function box.Enable(self)
        disabled[self] = nil
        W.fire(self, "OnEnable")
    end
    function box.Disable(self)
        disabled[self] = true
        self:ClearFocus()
        W.fire(self, "OnDisable")
    end
    function box.IsEnabled(self)
        return not disabled[self]
    end
    -- SetEnabled also takes the mouse and the keyboard from the box; the flag follows it.
    local setEnabled = box.SetEnabled
    function box.SetEnabled(self, enabled)
        disabled[self] = (not enabled) or nil
        return setEnabled(self, enabled)
    end

    -- This client composes no input-method text.
    function box.IsInIMECompositionMode(self) return false end

    -- ── FontString and Font ──────────────────────────────────────────────────────────────────
    each({ W.FontString, W.Font }, function(m)
        function m.GetFontHeight(self)
            local _, height = self:GetFont()
            return height or 0
        end
        -- The same file and flags at a new height; a height of 0 or less changes nothing.
        function m.SetFontHeight(self, height)
            if type(height) ~= "number" then
                error("Usage: " .. label(self) .. ":SetFontHeight(height)", 2)
            end
            local file, _, flags = self:GetFont()
            if type(file) ~= "string" then
                error(label(self) .. ":SetFontHeight(): Font not set", 2)
            end
            if height <= 0 then return end
            self:SetFont(file, height, flags)
        end
    end)

    local str = W.FontString

    -- GetStringWidth measures on one line already.
    function str.GetUnboundedStringWidth(self)
        return self:GetStringWidth()
    end

    -- The text, then the width of that text on one line. Empty text leaves no width set.
    function str.SetTextToFit(self, text)
        self:SetText(text)
        self:SetWidth(self:GetStringWidth())
    end

    function str.GetLineHeight(self)
        local _, height = self:GetFont()
        return height or 0
    end

    -- The lines the text is laid out on, 0 for no text. Read off the laid-out height, which is
    -- lines of the font's height with the spacing between them, and never fewer than the line
    -- breaks in the text make.
    function str.GetNumLines(self)
        local text = self:GetText()
        if text == nil or text == "" then return 0 end
        local written = 1
        for _ in string.gfind(text, "\n") do written = written + 1 end
        local _, line = self:GetFont()
        local height = self:GetStringHeight()
        if not line or line <= 0 or not height or height <= 0 then return written end
        local gap = self:GetSpacing() or 0
        return math.max(written, floor((height + gap) / (line + gap) + 0.5))
    end

    -- A string made by a script has no byte capacity.
    function str.GetFieldSize(self)
        return 1 / 0
    end

    -- Whether the text is cut short: wider than the string on one line, or, for a string that
    -- wraps, taller than it once wrapped. A string with no size of its own cuts nothing.
    function str.IsTruncated(self)
        local text = self:GetText()
        if text == nil or text == "" then return false end
        if self:CanWordWrap() then
            local height = self:GetHeight() or 0
            return height > 0 and (self:GetStringHeight() or 0) > height + 0.5
        end
        local width = self:GetWidth() or 0
        return width > 0 and (self:GetStringWidth() or 0) > width + 0.5
    end

    -- A string as a new one is: no anchors, no text, opaque and shown.
    function str.SetToDefaults(self)
        self:ClearAllPoints()
        self:SetText(nil)
        self:SetAlpha(1)
        self:Show()
    end

    -- ── Model ────────────────────────────────────────────────────────────────────────────────
    -- A model here has no glow term: the argument is checked and nothing changes.
    each({ W.Model, W.PlayerModel, W.DressUpModel, W.TabardModel }, function(m)
        function m.SetGlow(self, value)
            if type(value) ~= "number" then
                error("Usage: " .. label(self) .. ":SetGlow(value)", 2)
            end
        end
    end)

    -- ── StatusBar ────────────────────────────────────────────────────────────────────────────
    local bar = W.StatusBar

    -- The four below act on the bar texture, and a bar without one ignores them.
    function bar.SetStatusBarDesaturated(self, desaturated)
        local fill = self:GetStatusBarTexture()
        if fill then fill:SetDesaturation(desaturated and 1 or 0) end
    end
    function bar.IsStatusBarDesaturated(self)
        local fill = self:GetStatusBarTexture()
        if not fill then return false end
        return (fill:GetDesaturation() or 0) > 0
    end
    function bar.SetStatusBarDesaturation(self, desaturation)
        if type(desaturation) ~= "number" then
            error("Usage: " .. label(self) .. ":SetStatusBarDesaturation(desaturation)", 2)
        end
        local fill = self:GetStatusBarTexture()
        if fill then fill:SetDesaturation(desaturation) end
    end
    function bar.GetStatusBarDesaturation(self)
        local fill = self:GetStatusBarTexture()
        if not fill then return 0 end
        return fill:GetDesaturation() or 0
    end

    -- The bar texture in one colour. A bar without a bar texture gets one in ARTWORK.
    function bar.SetColorFill(self, r, g, b, a)
        if type(r) ~= "number" or type(g) ~= "number" or type(b) ~= "number" then
            error("Usage: " .. label(self) .. ":SetColorFill(r, g, b [, a])", 2)
        end
        local fill = self:GetStatusBarTexture()
        if not fill then
            fill = self:CreateTexture(nil, "ARTWORK")
            self:SetStatusBarTexture(fill)
        end
        fill:SetTexture(r, g, b, type(a) == "number" and a or 1)
    end

    -- ── Texture ──────────────────────────────────────────────────────────────────────────────
    local tex = W.Texture

    -- A flat colour fill, the later clients' name for SetColorTexture.
    function tex.SetColorFill(self, r, g, b, a)
        self:SetColorTexture(r, g, b, a)
    end

    -- A texture's file is read when it is set, so the texture is always loaded.
    function tex.IsObjectLoaded(self)
        return true
    end

    -- A texture as a new one is: no file, no anchors, the whole image, untinted, not
    -- desaturated, opaque and shown.
    function tex.SetToDefaults(self)
        self:ClearAllPoints()
        self:SetTexture(nil)
        self:SetTexCoord(0, 1, 0, 1)
        self:SetVertexColor(1, 1, 1, 1)
        self:SetDesaturated(false)
        self:SetAlpha(1)
        self:Show()
    end

    -- One cell of an even grid, counted from 1, left to right and then down. A cell that is not
    -- on the grid changes nothing.
    function tex.SetSpriteSheetCell(self, cell, numRows, numColumns)
        if type(cell) ~= "number" or type(numRows) ~= "number" or type(numColumns) ~= "number" then
            error("Usage: " .. label(self) .. ":SetSpriteSheetCell(cell, numRows, numColumns)", 2)
        end
        local rows, columns, index = floor(numRows), floor(numColumns), floor(cell) - 1
        if rows < 1 or columns < 1 or index < 0 or index >= rows * columns then return end
        local row = floor(index / columns)
        local column = index - row * columns
        self:SetTexCoord(column / columns, (column + 1) / columns, row / rows, (row + 1) / rows)
    end

    -- A mask from a file: a mask texture of this one's parent, stretched over this texture. It
    -- is apart from the masks AddMaskTexture lists. nil or "" takes it away.
    local fileMasks = kept()
    function tex.SetMask(self, path)
        local mask = fileMasks[self]
        if path == nil or path == "" then
            if mask then
                self:RemoveMaskTexture(mask)
                mask:SetTexture(nil)
                fileMasks[self] = nil
            end
            return
        end
        if type(path) ~= "string" then return end
        if not mask then
            local owner = self:GetParent()
            if not (owner and owner.CreateMaskTexture) then return end
            mask = owner:CreateMaskTexture()
            mask:SetAllPoints(self)
            fileMasks[self] = mask
        end
        mask:SetTexture(path)
        self:AddMaskTexture(mask)
    end

    -- The mask list is AddMaskTexture's: the file mask is not one of them.
    local countMasks, maskAt = tex.GetNumMaskTextures, tex.GetMaskTexture
    function tex.GetNumMaskTextures(self)
        local count = countMasks(self)
        if fileMasks[self] and count > 0 then count = count - 1 end
        return count
    end
    function tex.GetMaskTexture(self, index)
        local hidden = fileMasks[self]
        if not hidden then return maskAt(self, index) end
        local wanted, seen = index or 1, 0
        for i = 1, countMasks(self) do
            local mask = maskAt(self, i)
            if mask ~= hidden then
                seen = seen + 1
                if seen == wanted then return mask end
            end
        end
        return nil
    end

    -- ── GameTooltip ──────────────────────────────────────────────────────────────────────────
    local tip = W.GameTooltip

    -- The plain item, as its hyperlink shows it.
    function tip.SetItemByID(self, itemID)
        if type(itemID) ~= "number" then
            error("Usage: " .. label(self) .. ":SetItemByID(itemID)", 2)
        end
        local id = floor(itemID)
        if id > 0 then
            self:SetHyperlink("item:" .. id .. ":0:0:0:0:0:0:0")
        end
    end

    -- The worn copy of an item, enchants and all: the lowest equipment slot that holds it.
    -- Nothing happens for an item that is not worn.
    function tip.SetInventoryItemByID(self, itemID)
        if type(itemID) ~= "number" then
            error("Usage: " .. label(self) .. ":SetInventoryItemByID(itemID)", 2)
        end
        local id = floor(itemID)
        if id <= 0 then return end
        for slot = 1, 19 do
            if GetInventoryItemID("player", slot) == id then
                self:SetInventoryItem("player", slot)
                return
            end
        end
    end

    -- 1 when the tooltip shows `unit`. A token that names no unit matches nothing.
    function tip.IsUnit(self, unit)
        if type(unit) ~= "string" then
            error("Usage: " .. label(self) .. ":IsUnit(\"unit\")", 2)
        end
        local _, shown = self:GetUnit()
        if not shown then return nil end
        local ok, same = pcall(UnitIsUnit, shown, unit)
        if ok and same then return 1 end
        return nil
    end

    -- The totem in a slot: its name, then the time it has left, and the tooltip shows itself.
    -- Under a minute the time is whole seconds rounded down, from a minute on minutes rounded up.
    function tip.SetTotem(self, slot)
        if type(slot) ~= "number" then
            error("Usage: " .. label(self) .. ":SetTotem(slot)", 2)
        end
        local index = floor(slot)
        if index < 1 or index > 4 then return end
        local active, name, start, duration = GetTotemInfo(index)
        if not active then return end
        local left = math.max(0, (start or 0) + (duration or 0) - GetTime())
        local color = NORMAL_FONT_COLOR or { r = 1, g = 0.82, b = 0 }
        self:ClearLines()
        self:AddLine(name or "", color.r, color.g, color.b)
        if left < 60 then
            self:AddLine(string.format(SPELL_TIME_REMAINING_SEC or "%d Sec", floor(left)), 1, 1, 1)
        else
            self:AddLine(string.format(SPELL_TIME_REMAINING_MIN or "%d Min", math.ceil(left / 60)), 1, 1, 1)
        end
        self:Show()
    end

    -- A summary of an equipment set: its name, then how many items it has and where they are.
    -- A name that is no set changes nothing, and the caller shows the tooltip.
    function tip.SetEquipmentSet(self, setName)
        if type(setName) ~= "string" then
            error("Usage: " .. label(self) .. ":SetEquipmentSet(\"setName\")", 2)
        end
        local setID = C_EquipmentSet.GetEquipmentSetID(setName)
        if not setID then return end
        local name, _, _, _, items, worn, carried, missing, ignored =
            C_EquipmentSet.GetEquipmentSetInfo(setID)
        if not name then return end
        self:ClearLines()
        self:AddLine(name, 1, 1, 1)
        self:AddLine(string.format("%d items", items or 0), 1, 1, 1)
        if (worn or 0) > 0 then
            self:AddLine(string.format("%d equipped", worn), 0, 1, 0)
        end
        if (carried or 0) > 0 then
            self:AddLine(string.format("%d in inventory", carried), 1, 1, 1)
        end
        if (ignored or 0) > 0 then
            self:AddLine(string.format("%d slots ignored", ignored), 0.5, 0.5, 0.5)
        end
        if (missing or 0) > 0 then
            self:AddLine(string.format("%d missing", missing), 1, 0, 0)
        end
    end
end

-- Region and frame methods that are sums of the stock ones: rect and anchor readers, anchor
-- edits, the bounds of a frame's subtree, and the answers of a client with no protected frames.
--
-- The chunk returns its installer. `W` holds the method tables by class name.
return function(W)
    local getn, insert = table.getn, table.insert

    local function label(self)
        return (self.GetName and self:GetName()) or "<unnamed>"
    end

    -- Every anchor of a region as { point, relativeTo, relativePoint, x, y }, in GetPoint order.
    local function points(self)
        local out = {}
        for i = 1, self:GetNumPoints() or 0 do
            local point, relativeTo, relativePoint, x, y = self:GetPoint(i)
            if point then
                insert(out, { point, relativeTo, relativePoint, x or 0, y or 0 })
            end
        end
        return out
    end

    -- Set one anchor again with new offsets. A screen anchor reads back with a nil target, and
    -- the nil is passed on as written so it stays a screen anchor.
    local function repoint(self, anchor, x, y)
        self:SetPoint(anchor[1], anchor[2], anchor[3], x, y)
    end

    local function region(m)
        -- The size in the units GetLeft and GetTop answer in. A placed region answers its rect;
        -- one that is not placed, or a caller passing ignoreRect, the size it was given.
        function m.GetUnscaledWidth(self, ignoreRect)
            if not ignoreRect then
                local left, right = self:GetLeft(), self:GetRight()
                if left and right then return right - left end
            end
            return self:GetWidth()
        end
        function m.GetUnscaledHeight(self, ignoreRect)
            if not ignoreRect then
                local top, bottom = self:GetTop(), self:GetBottom()
                if top and bottom then return top - bottom end
            end
            return self:GetHeight()
        end
        function m.GetUnscaledSize(self, ignoreRect)
            return self:GetUnscaledWidth(ignoreRect), self:GetUnscaledHeight(ignoreRect)
        end

        -- left, bottom, width, height in screen units; nothing for a region with no position.
        function m.GetScaledRect(self)
            local left, bottom = self:GetLeft(), self:GetBottom()
            if not (left and bottom) then return end
            local scale = self:GetEffectiveScale() or 1
            return left * scale, bottom * scale,
                self:GetUnscaledWidth() * scale, self:GetUnscaledHeight() * scale
        end

        function m.IsRectValid(self)
            return self:GetLeft() ~= nil and self:GetBottom() ~= nil
        end

        -- GetPoint's five values for the anchor on `point`, nothing when there is none.
        function m.GetPointByName(self, point)
            if type(point) ~= "string" then
                error("Usage: " .. label(self) .. ":GetPointByName(\"point\")", 2)
            end
            local wanted = string.upper(point)
            local list = points(self)
            for i = 1, getn(list) do
                local a = list[i]
                if a[1] == wanted then return a[1], a[2], a[3], a[4], a[5] end
            end
        end

        -- SetPoint on a point that is already anchored replaces it where it stands, so the
        -- three edits below keep the order and the targets of the anchors they leave.
        function m.AdjustPointsOffset(self, x, y)
            local dx, dy = tonumber(x) or 0, tonumber(y) or 0
            local list = points(self)
            for i = 1, getn(list) do
                repoint(self, list[i], list[i][4] + dx, list[i][5] + dy)
            end
        end
        function m.ClearPointsOffset(self)
            local list = points(self)
            for i = 1, getn(list) do
                repoint(self, list[i], 0, 0)
            end
        end
        function m.ClearPoint(self, point)
            if type(point) ~= "string" then
                error("Usage: " .. label(self) .. ":ClearPoint(\"point\")", 2)
            end
            local gone = string.upper(point)
            local list = points(self)
            local kept, found = {}, false
            for i = 1, getn(list) do
                if list[i][1] == gone then found = true else insert(kept, list[i]) end
            end
            if not found then return end
            self:ClearAllPoints()
            for i = 1, getn(kept) do
                repoint(self, kept[i], kept[i][4], kept[i][5])
            end
        end

        -- No frame here is protected, so nothing is ever locked down.
        function m.IsProtected(self) return nil, nil end
        function m.CanChangeProtectedState(self) return 1 end
    end

    -- A texture or a font string has no scale of its own and is never dragged.
    local function leaf(m)
        function m.GetScale(self) return 1 end
        function m.GetEffectiveScale(self)
            local owner = self:GetParent()
            if owner and owner.GetEffectiveScale then return owner:GetEffectiveScale() end
            return 1
        end
        function m.IsDragging(self) return false end
    end

    region(W.Frame)
    region(W.Texture)
    region(W.FontString)
    leaf(W.Texture)
    leaf(W.FontString)

    local m = W.Frame

    function m.CanChangeAttribute(self) return 1 end
    function m.AllowAttributeChanges(self) end

    -- Motion is not passed to the frames behind, so the one hover frame is the whole focus.
    function m.IsMouseMotionFocus(self)
        return GetMouseFocus() == self
    end

    -- SetDesaturation on each texture of the frame (unless excludeRoot) and of every frame
    -- below it, hidden ones included.
    local function grey(frame, amount, own)
        if own then
            local regions = { frame:GetRegions() }
            for i = 1, getn(regions) do
                local r = regions[i]
                if r.SetDesaturation and r:GetObjectType() == "Texture" then
                    r:SetDesaturation(amount)
                end
            end
        end
        local children = { frame:GetChildren() }
        for i = 1, getn(children) do
            grey(children[i], amount, true)
        end
    end
    function m.DesaturateHierarchy(self, desaturation, excludeRoot)
        if type(desaturation) ~= "number" then
            error("Usage: " .. label(self) .. ":DesaturateHierarchy(desaturation [, excludeRoot])", 2)
        end
        grey(self, desaturation, not excludeRoot)
    end

    -- The box around the frame, its shown regions and its shown child frames, all the way down,
    -- in the frame's own units. A ScrollFrame's scroll child is not part of it. The sum is kept
    -- in screen units, since each child may carry a scale.
    local function widen(box, r)
        local left, right, top, bottom = r:GetLeft(), r:GetRight(), r:GetTop(), r:GetBottom()
        if not (left and right and top and bottom) then return end
        local scale = r:GetEffectiveScale() or 1
        box.left = math.min(box.left, left * scale)
        box.right = math.max(box.right, right * scale)
        box.bottom = math.min(box.bottom, bottom * scale)
        box.top = math.max(box.top, top * scale)
    end
    local function gather(box, frame)
        widen(box, frame)
        local regions = { frame:GetRegions() }
        for i = 1, getn(regions) do
            if regions[i]:IsShown() then widen(box, regions[i]) end
        end
        local skipped = frame.GetScrollChild and frame:GetScrollChild()
        local children = { frame:GetChildren() }
        for i = 1, getn(children) do
            local child = children[i]
            if child ~= skipped and child:IsShown() then gather(box, child) end
        end
    end
    function m.GetBoundsRect(self)
        local huge = math.huge or 1 / 0
        local box = { left = huge, bottom = huge, right = 0, top = 0 }
        gather(box, self)
        if box.right <= box.left or box.top <= box.bottom then return end
        local scale = self:GetEffectiveScale() or 1
        return box.left / scale, box.bottom / scale,
            (box.right - box.left) / scale, (box.top - box.bottom) / scale
    end
end

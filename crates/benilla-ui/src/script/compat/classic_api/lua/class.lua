-- Class names and class colours, over C_CreatureInfo's class rows and FrameXML's
-- RAID_CLASS_COLORS.

-- FillLocalizedClassList(classTable [, isFemale]) -> classTable, with [classFile] = display name
-- added for every class the client's class table has. 1.12 carries one name column, so isFemale
-- selects nothing.
function FillLocalizedClassList(classTable, isFemale)
    if type(classTable) ~= "table" then
        error("Usage: FillLocalizedClassList(classTable [, isFemale])", 2)
    end
    for classID = 1, 32 do
        local info = C_CreatureInfo.GetClassInfo(classID)
        if info and info.classFile and info.className then
            classTable[info.classFile] = info.className
        end
    end
    return classTable
end

-- One colour object per class, handed to every caller. It reads r, g and b through to the
-- class's RAID_CLASS_COLORS row at call time, so an addon that recolours a class is seen here,
-- and carries ColorMixin's methods without writing them into FrameXML's row.
local shared = {}

-- C_ClassColor.GetClassColor(classFile) -> ColorMixin | nil. The key is matched exactly as
-- RAID_CLASS_COLORS spells it: the uppercase token UnitClass answers second.
function C_ClassColor.GetClassColor(classFile)
    if type(classFile) ~= "string" then return nil end
    local colors = RAID_CLASS_COLORS
    local row = type(colors) == "table" and colors[classFile]
    if type(row) ~= "table" then return nil end
    local entry = shared[classFile]
    if not entry or entry.row ~= row then
        local color = setmetatable({}, {
            __index = function(_, key)
                local value = row[key]
                if value ~= nil then return value end
                -- FrameXML's rows carry no alpha; a ColorMixin is opaque unless told otherwise.
                if key == "a" then return 1 end
                return ColorMixin[key]
            end,
        })
        entry = { row = row, color = color }
        shared[classFile] = entry
    end
    return entry.color
end

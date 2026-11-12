-- Texture arithmetic and the `|T` / `|A` text escapes.

TextureUtil = {}

TextureKitConstants = {
    SetVisibility = true,
    DoNotSetVisibility = false,
    UseAtlasSize = true,
    IgnoreAtlasSize = false,
    AddressModeClamp = 1,
    AddressModeWrap = 2,
    AddressModeAllowAssetToDetermine = 3,
}

local format = string.format

-- The texture coordinates of one cell of a sheet cut into equal cells: `column` and `row`
-- count from 1. Answers left, right, top, bottom.
function GetTexCoordsByGrid(column, row, sheetWidth, sheetHeight, cellWidth, cellHeight)
    local u = cellWidth / sheetWidth
    local v = cellHeight / sheetHeight
    return (column - 1) * u, column * u, (row - 1) * v, row * v
end

-- A whole texture as an escape. One size given draws a square.
function CreateSimpleTextureMarkup(file, width, height, xOffset, yOffset)
    return format("|T%s:%d:%d:%d:%d|t", file, height or width, width, xOffset or 0, yOffset or 0)
end

-- Part of a texture as an escape. The four edges arrive as 0..1 coordinates and are written
-- as pixels of the file, which is the form the escape takes.
function CreateTextureMarkup(file, fileWidth, fileHeight, width, height, left, right, top, bottom, xOffset, yOffset)
    return format(
        "|T%s:%d:%d:%d:%d:%d:%d:%d:%d:%d:%d|t",
        file,
        height,
        width,
        xOffset or 0,
        yOffset or 0,
        fileWidth,
        fileHeight,
        left * fileWidth,
        right * fileWidth,
        top * fileHeight,
        bottom * fileHeight
    )
end

-- An atlas member as an escape, with a vertex colour appended when one is given.
function CreateAtlasMarkup(atlasName, width, height, xOffset, yOffset, r, g, b)
    local head = format("|A:%s:%d:%d:%d:%d", atlasName, height or 0, width or 0, xOffset or 0, yOffset or 0)
    if r and g and b then
        return head .. format(":%d:%d:%d|a", r, g, b)
    end
    return head .. "|a"
end

-- Quarter-turn rotation done with texture coordinates, for art that cannot be rotated any
-- other way. The texture's own coordinates and size are remembered on the first turn, so
-- turning again starts from them and `ClearClampedTextureRotation` restores them. A quarter
-- turn swaps width and height.
--
-- Corners in `GetTexCoord` order are upper-left, lower-left, upper-right, lower-right; each
-- row names the remembered corner that lands in each of those places.
local cornerSources = {
    [0] = { 1, 2, 3, 4 },
    [90] = { 2, 4, 1, 3 },
    [180] = { 4, 3, 2, 1 },
    [270] = { 3, 1, 4, 2 },
}

local function unscaledSize(texture)
    if texture.GetUnscaledWidth then
        return texture:GetUnscaledWidth(), texture:GetUnscaledHeight()
    end
    return texture:GetWidth(), texture:GetHeight()
end

function SetClampedTextureRotation(texture, degrees)
    local sources = cornerSources[degrees]
    if not sources then
        error("SetClampedTextureRotation: the angle must be 0, 90, 180 or 270", 2)
    end
    if not texture.rotationDegrees then
        texture.origTexCoords = { texture:GetTexCoord() }
        texture.origWidth, texture.origHeight = unscaledSize(texture)
    end
    if texture.rotationDegrees == degrees then
        return
    end
    texture.rotationDegrees = degrees
    local width, height = texture.origWidth, texture.origHeight
    if degrees == 90 or degrees == 270 then
        width, height = height, width
    end
    texture:SetWidth(width)
    texture:SetHeight(height)
    local from = texture.origTexCoords
    local coords = {}
    for place, corner in ipairs(sources) do
        coords[place * 2 - 1] = from[corner * 2 - 1]
        coords[place * 2] = from[corner * 2]
    end
    texture:SetTexCoord(unpack(coords, 1, 8))
end

function ClearClampedTextureRotation(texture)
    if texture.rotationDegrees then
        SetClampedTextureRotation(texture, 0)
        texture.origTexCoords = nil
        texture.origWidth = nil
        texture.origHeight = nil
        texture.rotationDegrees = nil
    end
end

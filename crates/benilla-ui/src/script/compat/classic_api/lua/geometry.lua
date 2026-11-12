-- Geometry of the later clients beyond the 2D vector: three- and four-component vectors, the
-- axis-aligned rectangle, and the easing curves animations are timed with.

local sqrt, sin, cos, asin, atan2 = math.sqrt, math.sin, math.cos, math.asin, math.atan2

-- ── Vector3D ───────────────────────────────────────────────────────────────────────────────────
-- Bare-component arithmetic first: each takes and answers plain numbers.

function Vector3D_ScaleBy(scale, x, y, z)
    return x * scale, y * scale, z * scale
end

function Vector3D_DivideBy(divisor, x, y, z)
    return x / divisor, y / divisor, z / divisor
end

function Vector3D_Add(ax, ay, az, bx, by, bz)
    return ax + bx, ay + by, az + bz
end

function Vector3D_Subtract(ax, ay, az, bx, by, bz)
    return ax - bx, ay - by, az - bz
end

function Vector3D_Cross(ax, ay, az, bx, by, bz)
    return ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx
end

function Vector3D_Dot(ax, ay, az, bx, by, bz)
    return ax * bx + ay * by + az * bz
end

function Vector3D_GetLengthSquared(x, y, z)
    return x * x + y * y + z * z
end

function Vector3D_GetLength(x, y, z)
    return sqrt(x * x + y * y + z * z)
end

function Vector3D_Normalize(x, y, z)
    local length = sqrt(x * x + y * y + z * z)
    return x / length, y / length, z / length
end

-- The unit direction a yaw (around the vertical, from +x towards +y) and a pitch (positive
-- downwards) point along, and back.
function Vector3D_CalculateNormalFromYawPitch(yaw, pitch)
    local flat = cos(pitch)
    return flat * cos(yaw), flat * sin(yaw), -sin(pitch)
end

function Vector3D_CalculateYawPitchFromNormal(x, y, z)
    local yaw = 0
    if x ~= 0 or y ~= 0 then
        yaw = atan2(y, x)
    end
    return yaw, asin(-z)
end

Vector3DMixin = {}

function Vector3DMixin:OnLoad(x, y, z)
    self:SetXYZ(x, y, z)
end

function Vector3DMixin:SetXYZ(x, y, z)
    self.x, self.y, self.z = x, y, z
end

function Vector3DMixin:GetXYZ()
    return self.x, self.y, self.z
end

function Vector3DMixin:IsEqualTo(other)
    return self.x == other.x and self.y == other.y and self.z == other.z
end

function Vector3DMixin:ScaleBy(scale)
    self:SetXYZ(Vector3D_ScaleBy(scale, self:GetXYZ()))
end

function Vector3DMixin:DivideBy(divisor)
    self:SetXYZ(Vector3D_DivideBy(divisor, self:GetXYZ()))
end

function Vector3DMixin:Add(other)
    self:SetXYZ(self.x + other.x, self.y + other.y, self.z + other.z)
end

function Vector3DMixin:Subtract(other)
    self:SetXYZ(self.x - other.x, self.y - other.y, self.z - other.z)
end

-- Becomes the cross product of itself and `other`.
function Vector3DMixin:Cross(other)
    self:SetXYZ(Vector3D_Cross(self.x, self.y, self.z, other.x, other.y, other.z))
end

function Vector3DMixin:Dot(other)
    return Vector3D_Dot(self.x, self.y, self.z, other.x, other.y, other.z)
end

function Vector3DMixin:GetLengthSquared()
    return Vector3D_GetLengthSquared(self:GetXYZ())
end

function Vector3DMixin:GetLength()
    return Vector3D_GetLength(self:GetXYZ())
end

function Vector3DMixin:Normalize()
    self:SetXYZ(Vector3D_Normalize(self:GetXYZ()))
end

function Vector3DMixin:Clone()
    return CreateVector3D(self:GetXYZ())
end

function CreateVector3D(x, y, z)
    local vector = CreateFromMixins(Vector3DMixin)
    vector:OnLoad(x, y, z)
    return vector
end

function AreVector3DEqual(a, b)
    if a and b then
        return a:IsEqualTo(b)
    end
    return a == b
end

-- The vector-taking forms: each answers a new vector and leaves its arguments alone.
function Vector3D_AddVector(a, b)
    local out = a:Clone()
    out:Add(b)
    return out
end

function Vector3D_SubtractVector(a, b)
    local out = a:Clone()
    out:Subtract(b)
    return out
end

function Vector3D_NormalizeVector(vector)
    local out = vector:Clone()
    out:Normalize()
    return out
end

function Vector3D_ScaleVector(scale, vector)
    local out = vector:Clone()
    out:ScaleBy(scale)
    return out
end

function Vector3D_CalculateYawPitchFromNormalVector(vector)
    return Vector3D_CalculateYawPitchFromNormal(vector:GetXYZ())
end

function Vector3D_CreateNormalVectorFromYawPitch(yaw, pitch)
    return CreateVector3D(Vector3D_CalculateNormalFromYawPitch(yaw, pitch))
end

-- ── Vector4D ───────────────────────────────────────────────────────────────────────────────────

function Vector4D_ScaleBy(scale, x, y, z, w)
    return x * scale, y * scale, z * scale, w * scale
end

function Vector4D_DivideBy(divisor, x, y, z, w)
    return x / divisor, y / divisor, z / divisor, w / divisor
end

function Vector4D_Add(ax, ay, az, aw, bx, by, bz, bw)
    return ax + bx, ay + by, az + bz, aw + bw
end

function Vector4D_Subtract(ax, ay, az, aw, bx, by, bz, bw)
    return ax - bx, ay - by, az - bz, aw - bw
end

function Vector4D_Dot(ax, ay, az, aw, bx, by, bz, bw)
    return ax * bx + ay * by + az * bz + aw * bw
end

function Vector4D_GetLengthSquared(x, y, z, w)
    return x * x + y * y + z * z + w * w
end

function Vector4D_GetLength(x, y, z, w)
    return sqrt(x * x + y * y + z * z + w * w)
end

function Vector4D_Normalize(x, y, z, w)
    local length = sqrt(x * x + y * y + z * z + w * w)
    return x / length, y / length, z / length, w / length
end

Vector4DMixin = {}

function Vector4DMixin:OnLoad(x, y, z, w)
    self:SetXYZW(x, y, z, w)
end

function Vector4DMixin:SetXYZW(x, y, z, w)
    self.x, self.y, self.z, self.w = x, y, z, w
end

function Vector4DMixin:GetXYZW()
    return self.x, self.y, self.z, self.w
end

function Vector4DMixin:IsEqualTo(other)
    return self.x == other.x and self.y == other.y and self.z == other.z and self.w == other.w
end

function Vector4DMixin:ScaleBy(scale)
    self:SetXYZW(Vector4D_ScaleBy(scale, self:GetXYZW()))
end

function Vector4DMixin:DivideBy(divisor)
    self:SetXYZW(Vector4D_DivideBy(divisor, self:GetXYZW()))
end

function Vector4DMixin:Add(other)
    self:SetXYZW(self.x + other.x, self.y + other.y, self.z + other.z, self.w + other.w)
end

function Vector4DMixin:Subtract(other)
    self:SetXYZW(self.x - other.x, self.y - other.y, self.z - other.z, self.w - other.w)
end

function Vector4DMixin:Dot(other)
    return Vector4D_Dot(self.x, self.y, self.z, self.w, other.x, other.y, other.z, other.w)
end

function Vector4DMixin:GetLengthSquared()
    return Vector4D_GetLengthSquared(self:GetXYZW())
end

function Vector4DMixin:GetLength()
    return Vector4D_GetLength(self:GetXYZW())
end

function Vector4DMixin:Normalize()
    self:SetXYZW(Vector4D_Normalize(self:GetXYZW()))
end

function Vector4DMixin:Clone()
    return CreateVector4D(self:GetXYZW())
end

function CreateVector4D(x, y, z, w)
    local vector = CreateFromMixins(Vector4DMixin)
    vector:OnLoad(x, y, z, w)
    return vector
end

function AreVector4DEqual(a, b)
    if a and b then
        return a:IsEqualTo(b)
    end
    return a == b
end

function Vector4D_AddVector(a, b)
    local out = a:Clone()
    out:Add(b)
    return out
end

function Vector4D_SubtractVector(a, b)
    local out = a:Clone()
    out:Subtract(b)
    return out
end

function Vector4D_NormalizeVector(vector)
    local out = vector:Clone()
    out:Normalize()
    return out
end

function Vector4D_ScaleVector(scale, vector)
    local out = vector:Clone()
    out:ScaleBy(scale)
    return out
end

-- ── Rectangle ──────────────────────────────────────────────────────────────────────────────────
-- Four sides in a space where y grows upwards, as the UI's is: `top` is the larger y.

RectangleMixin = {}

function CreateRectangle(left, right, top, bottom)
    local rect = CreateFromMixins(RectangleMixin)
    rect:OnLoad(left, right, top, bottom)
    return rect
end

function RectangleMixin:OnLoad(left, right, top, bottom)
    self:SetSides(left or 0, right or 0, top or 0, bottom or 0)
end

function RectangleMixin:SetSides(left, right, top, bottom)
    self.left, self.right, self.top, self.bottom = left, right, top, bottom
end

function RectangleMixin:Reset()
    self:SetSides(0, 0, 0, 0)
end

-- Grows each side outwards by `x` horizontally and `y` vertically.
function RectangleMixin:Stretch(x, y)
    self.left, self.right = self.left - x, self.right + x
    self.bottom, self.top = self.bottom - y, self.top + y
end

function RectangleMixin:Move(x, y)
    self.left, self.right = self.left + x, self.right + x
    self.top, self.bottom = self.top + y, self.bottom + y
end

-- Adds to each side as given.
function RectangleMixin:Adjust(left, right, top, bottom)
    self:SetSides(self.left + left, self.right + right, self.top + top, self.bottom + bottom)
end

function RectangleMixin:IsEmpty()
    return self.left == self.right or self.top == self.bottom
end

function RectangleMixin:IsInsideOut()
    return self.left > self.right or self.bottom > self.top
end

function RectangleMixin:EnclosesPoint(x, y)
    return x >= self.left and x <= self.right and y >= self.bottom and y <= self.top
end

function RectangleMixin:EnclosesRect(other)
    return other.left >= self.left and other.right <= self.right
        and other.bottom >= self.bottom and other.top <= self.top
end

function RectangleMixin:IntersectsRect(other)
    return not (other.left > self.right or other.right < self.left
        or other.bottom > self.top or other.top < self.bottom)
end

function RectangleMixin:GetTop()
    return self.top
end

function RectangleMixin:GetBottom()
    return self.bottom
end

function RectangleMixin:GetLeft()
    return self.left
end

function RectangleMixin:GetRight()
    return self.right
end

function RectangleMixin:GetWidth()
    return self.right - self.left
end

function RectangleMixin:GetHeight()
    return self.top - self.bottom
end

function RectangleMixin:GetCenterH()
    return (self.left + self.right) / 2
end

function RectangleMixin:GetCenterV()
    return (self.top + self.bottom) / 2
end

function RectangleMixin:GetCenter()
    return self:GetCenterH(), self:GetCenterV()
end

function RectangleMixin:SetTop(top)
    self.top = top
end

function RectangleMixin:SetBottom(bottom)
    self.bottom = bottom
end

function RectangleMixin:SetLeft(left)
    self.left = left
end

function RectangleMixin:SetRight(right)
    self.right = right
end

-- Width and height move the right and top sides; the left and bottom stay.
function RectangleMixin:SetWidth(width)
    self.right = self.left + width
end

function RectangleMixin:SetHeight(height)
    self.top = self.bottom + height
end

function RectangleMixin:SetSize(width, height)
    self:SetWidth(width)
    self:SetHeight(height)
end

-- Moves the rectangle so its centre is at the point, keeping its size.
function RectangleMixin:SetCenter(x, y)
    local halfWidth, halfHeight = self:GetWidth() / 2, self:GetHeight() / 2
    self:SetSides(x - halfWidth, x + halfWidth, y + halfHeight, y - halfHeight)
end

-- ── EasingUtil ─────────────────────────────────────────────────────────────────────────────────
-- Each curve maps the share of an animation that has run (0..1) to the share of the change to
-- show. "In" starts slow, "Out" ends slow, "InOut" does both.

EasingUtil = {}

local function rising(power)
    return function(t)
        return t ^ power
    end
end

local function settling(power)
    return function(t)
        return 1 - (1 - t) ^ power
    end
end

local function both(power)
    return function(t)
        if t < 0.5 then
            return (2 * t) ^ power / 2
        end
        return 1 - (2 * (1 - t)) ^ power / 2
    end
end

for power, name in pairs({ [2] = "Quadratic", [3] = "Cubic", [4] = "Quartic", [5] = "Quintic" }) do
    EasingUtil["In" .. name] = rising(power)
    EasingUtil["Out" .. name] = settling(power)
    EasingUtil["InOut" .. name] = both(power)
end

function EasingUtil.InExponential(t)
    if t == 0 then
        return 0
    end
    return 2 ^ (10 * t - 10)
end

function EasingUtil.OutExponential(t)
    if t == 1 then
        return 1
    end
    return 1 - 2 ^ (-10 * t)
end

function EasingUtil.InOutExponential(t)
    if t == 0 or t == 1 then
        return t
    elseif t < 0.5 then
        return 2 ^ (20 * t - 10) / 2
    end
    return 1 - 2 ^ (10 - 20 * t) / 2
end

-- The "back" curves pull past the start (In) or overshoot the end (Out) by about a tenth.
local BACK = 1.70158

function EasingUtil.InBack(t)
    return (BACK + 1) * t ^ 3 - BACK * t ^ 2
end

function EasingUtil.OutBack(t)
    local u = t - 1
    return 1 + (BACK + 1) * u ^ 3 + BACK * u ^ 2
end

-- ── Catmull-Rom splines ────────────────────────────────────────────────────────────────────────
-- A curve through every point, each segment shaped by the points either side of it. `t` runs
-- 0..1 along one segment from p2 to p3; p1 and p4 bend it.

local function catmullRom(t, p1, p2, p3, p4)
    local t2 = t * t
    local t3 = t2 * t
    return 0.5 * (2 * p2 + (p3 - p1) * t + (2 * p1 - 5 * p2 + 4 * p3 - p4) * t2
        + (3 * p2 - p1 - 3 * p3 + p4) * t3)
end

function CatmullRom_CalculatePointOnCurve(t, p1, p2, p3, p4)
    return catmullRom(t, p1, p2, p3, p4)
end

function CatmullRom_Calculate2DPointOnCurve(t, p1x, p1y, p2x, p2y, p3x, p3y, p4x, p4y)
    return catmullRom(t, p1x, p2x, p3x, p4x), catmullRom(t, p1y, p2y, p3y, p4y)
end

function CatmullRom_Calculate3DPointOnCurve(t, p1x, p1y, p1z, p2x, p2y, p2z, p3x, p3y, p3z, p4x, p4y, p4z)
    return catmullRom(t, p1x, p2x, p3x, p4x), catmullRom(t, p1y, p2y, p3y, p4y),
        catmullRom(t, p1z, p2z, p3z, p4z)
end

function CatmullRom_Calculate4DPointOnCurve(t, p1x, p1y, p1z, p1w, p2x, p2y, p2z, p2w, p3x, p3y, p3z, p3w,
                                            p4x, p4y, p4z, p4w)
    return catmullRom(t, p1x, p2x, p3x, p4x), catmullRom(t, p1y, p2y, p3y, p4y),
        catmullRom(t, p1z, p2z, p3z, p4z), catmullRom(t, p1w, p2w, p3w, p4w)
end

-- A spline of 1 to 4 dimensions through the points added to it, in order.
CatmullRomSplineMixin = {}

function CreateCatmullRomSpline(dimensions)
    local spline = CreateFromMixins(CatmullRomSplineMixin)
    spline:OnLoad(dimensions)
    return spline
end

function CatmullRomSplineMixin:OnLoad(dimensions)
    if dimensions ~= 1 and dimensions ~= 2 and dimensions ~= 3 and dimensions ~= 4 then
        error("CreateCatmullRomSpline: a spline has 1 to 4 dimensions", 3)
    end
    self.numDimensions = dimensions
    self:ClearPoints()
end

function CatmullRomSplineMixin:GetNumDimensions()
    return self.numDimensions
end

function CatmullRomSplineMixin:ClearPoints()
    self.points = {}
end

function CatmullRomSplineMixin:GetNumPoints()
    return #self.points
end

-- One coordinate per dimension.
function CatmullRomSplineMixin:AddPoint(...)
    if select("#", ...) ~= self.numDimensions then
        error("CatmullRomSplineMixin:AddPoint: one coordinate per dimension is required", 2)
    end
    self.points[#self.points + 1] = { ... }
end

function CatmullRomSplineMixin:GetPoint(index)
    local point = self.points[index]
    if point then
        return unpack(point, 1, self.numDimensions)
    end
end

-- The segment a share of the whole curve falls in, and the share along that segment.
function CatmullRomSplineMixin:FindSegmentOnGlobalCurve(t)
    local segments = math.max(#self.points - 1, 1)
    local at = Saturate(t) * segments
    local index = math.min(math.floor(at) + 1, segments)
    return index, at - (index - 1)
end

-- The point `t` along segment `index`, which runs from point `index` to the next. The curve's
-- ends are held by repeating the first and last points.
function CatmullRomSplineMixin:CalculatePointOnLocalCurveSegment(index, t)
    local points = self.points
    local count = #points
    if count == 0 then
        return nil
    end
    local function at(i)
        return points[math.max(1, math.min(i, count))]
    end
    local p1, p2, p3, p4 = at(index - 1), at(index), at(index + 1), at(index + 2)
    local out = {}
    for axis = 1, self.numDimensions do
        out[axis] = catmullRom(t, p1[axis], p2[axis], p3[axis], p4[axis])
    end
    return unpack(out, 1, self.numDimensions)
end

function CatmullRomSplineMixin:CalculatePointOnGlobalCurve(t)
    local index, localT = self:FindSegmentOnGlobalCurve(t)
    return self:CalculatePointOnLocalCurveSegment(index, localT)
end

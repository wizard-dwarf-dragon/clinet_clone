-- Two-component vectors and the map point built from one: `CreateVector2D`, `Vector2DMixin`,
-- the `Vector2D_*` arithmetic that works on bare component pairs, and `UiMapPoint`.
--
-- A vector is a table with `x` and `y` and the mixin's methods copied onto it, so `v.x` and
-- `v:GetXY()` both read it. The `C_Map` members that answer a position build the same table
-- from Rust by copying this mixin, which is why the methods live on a global table and not
-- behind a metatable.

-- Component arithmetic. Each takes and returns plain numbers, so a caller holding two pairs
-- never has to build a table to combine them.

function Vector2D_ScaleBy(scale, x, y)
	return x * scale, y * scale
end

function Vector2D_DivideBy(divisor, x, y)
	return x / divisor, y / divisor
end

function Vector2D_Add(ax, ay, bx, by)
	return ax + bx, ay + by
end

function Vector2D_Subtract(ax, ay, bx, by)
	return ax - bx, ay - by
end

-- The z component of the 3D cross product of the two vectors laid in the plane: positive when
-- the second is counter-clockwise of the first.
function Vector2D_Cross(ax, ay, bx, by)
	return ax * by - ay * bx
end

function Vector2D_Dot(ax, ay, bx, by)
	return ax * bx + ay * by
end

function Vector2D_GetLengthSquared(x, y)
	return x * x + y * y
end

function Vector2D_GetLength(x, y)
	return math.sqrt(x * x + y * y)
end

-- A zero vector has no direction; the division by its zero length is left to answer what the
-- VM's arithmetic answers, and a caller that can meet one tests `IsZero` first.
function Vector2D_Normalize(x, y)
	local length = math.sqrt(x * x + y * y)
	return x / length, y / length
end

-- The signed angle, in radians, that turns the first vector onto the second.
function Vector2D_CalculateAngleBetween(ax, ay, bx, by)
	return math.atan2(by, bx) - math.atan2(ay, ax)
end

-- The vector turned counter-clockwise by an angle in radians.
function Vector2D_RotateDirection(radians, x, y)
	local c, s = math.cos(radians), math.sin(radians)
	return x * c - y * s, x * s + y * c
end

Vector2DMixin = {}

function Vector2DMixin:OnLoad(x, y)
	self:SetXY(x, y)
end

function Vector2DMixin:SetXY(x, y)
	self.x = x
	self.y = y
end

function Vector2DMixin:GetXY()
	return self.x, self.y
end

function Vector2DMixin:IsEqualTo(other)
	return self.x == other.x and self.y == other.y
end

function Vector2DMixin:IsZero()
	return self.x == 0 and self.y == 0
end

function Vector2DMixin:ScaleBy(scale)
	self:SetXY(Vector2D_ScaleBy(scale, self.x, self.y))
end

function Vector2DMixin:DivideBy(divisor)
	self:SetXY(Vector2D_DivideBy(divisor, self.x, self.y))
end

function Vector2DMixin:Add(other)
	self:SetXY(Vector2D_Add(self.x, self.y, other.x, other.y))
end

function Vector2DMixin:Subtract(other)
	self:SetXY(Vector2D_Subtract(self.x, self.y, other.x, other.y))
end

function Vector2DMixin:Cross(other)
	return Vector2D_Cross(self.x, self.y, other.x, other.y)
end

function Vector2DMixin:Dot(other)
	return Vector2D_Dot(self.x, self.y, other.x, other.y)
end

function Vector2DMixin:GetLengthSquared()
	return Vector2D_GetLengthSquared(self.x, self.y)
end

function Vector2DMixin:GetLength()
	return Vector2D_GetLength(self.x, self.y)
end

function Vector2DMixin:Normalize()
	self:SetXY(Vector2D_Normalize(self.x, self.y))
end

function Vector2DMixin:RotateDirection(radians)
	self:SetXY(Vector2D_RotateDirection(radians, self.x, self.y))
end

function Vector2DMixin:Clone()
	return CreateVector2D(self.x, self.y)
end

-- A missing component is 0, so `CreateVector2D()` is the origin and arithmetic on it runs.
function CreateVector2D(x, y)
	local vector = {}
	for name, method in pairs(Vector2DMixin) do
		vector[name] = method
	end
	vector.x = x or 0
	vector.y = y or 0
	return vector
end

function AreVector2DEqual(a, b)
	if a and b then
		return a.x == b.x and a.y == b.y
	end
	-- Two absent vectors are equal; one absent and one present are not.
	return a == b
end

-- The argument `C_Map.SetUserWaypoint` takes: a map id, a position on that map as fractions of
-- its width and height, and an optional height carried alongside.
UiMapPoint = {}

function UiMapPoint.CreateFromCoordinates(uiMapID, x, y, z)
	return { uiMapID = uiMapID, position = CreateVector2D(x, y), z = z }
end

function UiMapPoint.CreateFromVector2D(uiMapID, position, z)
	return { uiMapID = uiMapID, position = position, z = z }
end

-- A 3D vector's third component is the point's height.
function UiMapPoint.CreateFromVector3D(uiMapID, position)
	return { uiMapID = uiMapID, position = CreateVector2D(position.x, position.y), z = position.z }
end

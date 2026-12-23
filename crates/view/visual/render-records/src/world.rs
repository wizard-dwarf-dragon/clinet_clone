//! The world's objects, as the game registers them (step L3.1, docs/architecture/l3-sun-shadows.md).
//!
//! The game creates a mesh, a material and an instance once, and gets back a handle for each; then
//! it sends only what changes. An instance's owner and appearance arrive with the steps that first
//! read them.

/// What every handle is: a number, and a generation that tells a live handle from a released one
/// whose number was given out again.
macro_rules! handle {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name {
            /// Which one.
            pub index: u32,
            /// Which use of that number.
            pub generation: u32,
        }
    };
}

handle! {
    /// A mesh the renderer holds.
    MeshHandle
}
handle! {
    /// A texture the renderer holds.
    TextureHandle
}
handle! {
    /// A material the renderer holds.
    MaterialHandle
}
handle! {
    /// An object in the world.
    InstanceHandle
}

impl TextureHandle {
    /// No texture.
    pub const NONE: Self = Self {
        index: u32::MAX,
        generation: u32::MAX,
    };
}

impl Default for TextureHandle {
    fn default() -> Self {
        Self::NONE
    }
}

/// Why a call that creates something failed. Nothing was created.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateError {
    /// The mesh has no triangles.
    EmptyMesh,
    /// The material names a texture that was released, or never existed.
    StaleTexture,
    /// The instance names a mesh that was released, or never existed.
    StaleMesh,
    /// The instance names a material that was released, or never existed.
    StaleMaterial,
}

/// A box with its sides along the axes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    /// The lowest corner.
    pub min: [f32; 3],
    /// The highest corner.
    pub max: [f32; 3],
}

/// Where an object stands: the three rows of the matrix that takes a point of its mesh to the
/// world, `world = rows · (x, y, z, 1)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The matrix's rows.
    pub rows: [[f32; 4]; 3],
}

impl Default for Placement {
    /// At the world's origin, unturned and unscaled.
    fn default() -> Self {
        Self {
            rows: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        }
    }
}

/// How an object's shape is bent: its bones, by the place where they already are on the graphics card
/// (decided 2026-12-21: the memory is shared, not copied; the mesh says which memory). A bone is three
/// rows of a matrix, from the mesh's own space to the object's, and a point of the mesh goes with up
/// to four of them. What the bones hold may change every frame with no call.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    /// The first bone's first row, counted in rows from the start of the memory.
    pub first_row: u32,
    /// How many bones it has; 0 is an object that is not posed.
    pub bones: u32,
    /// No point of the posed shape is farther than this from the object's place (yards).
    pub reach: f32,
}

/// An object of the world: one mesh, in one material, in one place. It is visible until an
/// [`InstanceChange`] hides it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstanceData {
    /// Its shape.
    pub mesh: MeshHandle,
    /// Its surface.
    pub material: MaterialHandle,
    /// Where it stands.
    pub placement: Placement,
    /// The point it sways about when the wind moves it, in the world: the plant's foot.
    pub foot: [f32; 3],
    /// How its shape is bent: `world = placement · bones · point`.
    pub pose: Pose,
    /// The thing it is a part of: a number that all parts of one thing share, 0 for none. A lamp
    /// with the same number is part of that thing too, and it does not block that lamp's light.
    pub belongs_to: u32,
}

/// What changed about an instance. Only the fields named in `changed` are read.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InstanceChange {
    /// Which fields below changed: [`InstanceChange::PLACEMENT`], [`InstanceChange::VISIBLE`],
    /// [`InstanceChange::POSE`].
    pub changed: u32,
    /// Where it stands now.
    pub placement: Placement,
    /// The point it sways about now; it changes with `placement`.
    pub foot: [f32; 3],
    /// Whether it is there to be seen (and to cast a shadow).
    pub visible: bool,
    /// Where its bones are now.
    pub pose: Pose,
}

impl InstanceChange {
    /// `placement` changed, and `foot` with it.
    pub const PLACEMENT: u32 = 1;
    /// `visible` changed.
    pub const VISIBLE: u32 = 2;
    /// `pose` changed.
    pub const POSE: u32 = 4;
}

/// The camera the world is seen through. Its picture's other facts (target, its own light) arrive
/// with the whole frame description.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraView {
    /// Where the camera is.
    pub position: [f32; 3],
    /// Where it looks (unit length).
    pub forward: [f32; 3],
    /// Which way is up in its picture (unit length, at a right angle to `forward`).
    pub up: [f32; 3],
    /// How much it sees from top to bottom, in radians.
    pub vertical_fov: f32,
    /// The picture's width over its height.
    pub aspect: f32,
    /// The picture's width and height, in pixels.
    pub picture: [u32; 2],
    /// How near it sees (yards).
    pub near: f32,
    /// How far the world is drawn (yards).
    pub view_distance: f32,
    /// Where the thing the camera is about stands: in a game, the player's character.
    pub subject: [f32; 3],
    /// How far around the subject the view is about it (yards); 0 where it has none.
    pub subject_reach: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    /// The records' sizes are part of the interface: a C++ renderer reads the same bytes.
    #[test]
    fn records_have_fixed_c_layouts() {
        assert_eq!(size_of::<MeshHandle>(), 8);
        assert_eq!(size_of::<Bounds>(), 24);
        assert_eq!(size_of::<Placement>(), 48);
        assert_eq!(size_of::<Pose>(), 12);
        assert_eq!(size_of::<InstanceData>(), 92);
        assert_eq!(size_of::<InstanceChange>(), 80);
        assert_eq!(size_of::<CameraView>(), 76);
    }
}

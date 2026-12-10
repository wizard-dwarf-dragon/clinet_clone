//! A WMO doodad prop awaiting spawn.

use std::sync::Arc;

use benilla_assets::M2Model;
use bevy::prelude::*;

/// One WMO doodad prop at its world transform, spawned once its M2 loads.
pub(crate) struct WmoDoodadInst {
    pub(crate) handle: Handle<M2Model>,
    pub(crate) transform: Transform,
    /// The groups whose MODR names this prop, its portal-cull key: drawn while any is visible.
    /// Empty for a MODD no group names: never instantiated by the reference, drawn here with no
    /// room gate.
    pub(crate) groups: Arc<[u16]>,
    /// Named only by interior groups ([`benilla_assets::WmoModel::doodad_interior`]): the indoor
    /// sky share and the room's fog, and it spawns with its building rather than its ground tile.
    pub(crate) interior: bool,
    pub(crate) spawned: bool,
    /// Held unspawned off the pending count until its ground tile joins the loaded set
    /// (`Placements::awaiting_ground`).
    pub(crate) awaits_ground: bool,
}

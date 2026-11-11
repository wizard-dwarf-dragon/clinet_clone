//! The character's `C_EquipmentSet` sets on disk: `benilla-config/equipment-sets/
//! <realm>-<character>.txt`, the text the VM's own store renders and parses
//! (`benilla_ui::script::UiScript::load_equipment_sets`). Read once per character per VM, written
//! whenever a set is made, saved, renamed or deleted.

use bevy::prelude::*;

use benilla_ui::script::UiScript;

use crate::char_select::InWorldGated;

/// The file this session's sets live in. `None` is session-only (a capture, or no install):
/// nothing is written.
#[derive(Resource, Default)]
struct EquipmentSetFile {
    path: Option<std::path::PathBuf>,
    /// The `(realm, character)` the file was loaded for, per VM: a relog meets a fresh VM with no
    /// sets, even as the same character.
    identity: crate::ui_script::VmMemo<Option<(String, String)>>,
}

pub(crate) struct UiEquipmentSetsPlugin;

impl Plugin for UiEquipmentSetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EquipmentSetFile>().add_systems(
            Update,
            (
                // In-world only: the file is the character's.
                load_equipment_sets
                    .in_set(crate::ui_script::UiFeed)
                    .in_set(InWorldGated),
                // Every frame, in or out of world, so a `/logout` never strands an edit; after
                // the script tick that changed the sets.
                save_dirty_equipment_sets.after(crate::ui_script::UiInput),
            ),
        );
    }
}

/// Seed the VM's sets from disk, once per character per VM.
fn load_equipment_sets(
    script: Option<NonSendMut<UiScript>>,
    roster: Res<crate::char_select::Roster>,
    mut file: ResMut<EquipmentSetFile>,
) {
    let Some(mut script) = script else { return };
    let Some(id) = crate::ui_macro::identity(&roster) else {
        return;
    };
    if file.identity.get(&script).as_ref() == Some(&id) {
        return; // already loaded into this VM
    }
    file.path = crate::local_state::equipment_sets_character_path(&id.0, &id.1);
    *file.identity.get(&script) = Some(id);

    let text = match &file.path {
        None => String::new(),
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            // Absent is a character with no sets yet, not a failure.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                warn!("ui_equipment_sets: reading {}: {e}", path.display());
                String::new()
            }
        },
    };
    script.load_equipment_sets(&text);
    // A set list drawn before the file was in redraws on this, as after an edit.
    script.fire_event("EQUIPMENT_SETS_CHANGED", vec![]);
}

/// Persist on the store's dirty edge.
fn save_dirty_equipment_sets(script: Option<NonSendMut<UiScript>>, file: Res<EquipmentSetFile>) {
    let Some(mut script) = script else { return };
    let Some(text) = script.take_equipment_sets_dirty() else {
        return;
    };
    let Some(path) = &file.path else { return };
    if let Err(e) = crate::local_state::write_atomic(path, &text) {
        warn!("ui_equipment_sets: saving {}: {e}", path.display());
    }
}

//! Auto-login and the character screen's per-realm memory, benilla's native build of
//! `Minimalist-AutoLogin-Plus` (`Stormhand-dev/Minimalist-AutoLogin-Plus`, a GlueXML addon).
//!
//! **Why native.** That mod is Lua under `Interface\GlueXML\`, and this client runs no glue Lua
//! at all: the login, character-select and character-create screens are Rust (`login/`,
//! `char_select/`, `char_create/`), and the only glue files read are read as *data* — text, not
//! script (`glue_strings.rs`, `challenges.rs`). There is no glue VM, no `GlueXML.toc` loader and
//! no glue widget surface for an addon to build frames against, so the shipped `AutoLogin.lua`
//! is inert however it is installed. Its behaviour is rebuilt here instead, the same way the
//! injected DLLs' behaviour is rebuilt rather than loaded (`docs/ADDON_COMPAT.md`).
//!
//! **What is built**: the account and password are remembered and refilled, the character last
//! played on a realm is re-selected by name, and the character screen's reorder toggle with its
//! per-row arrows.
//!
//! **Deliberately not automatic.** The mod submits the login form and enters the world for you;
//! this fills the password box and stops. Both of those were built and then cut on the player's
//! own call — an auto-login that lands you in the world is a client you cannot get a screen out
//! of without knowing a trick, and the saving is one click. Filling the box is the part that
//! removes the typing.
//!
//! **Not built**: the multi-account manager (the account button column, labels,
//! autocomplete-by-letter, add/remove/reorder of accounts) — one account is what this store
//! holds, and the UI for the rest would be a second screen's worth of work. The mod's own
//! `ImportFile`/`ExportFile` persistence is SuperWoW's and also unbuilt; this writes its own
//! file.
//!
//! **The password is stored in plaintext**, which is the mod's behaviour and its own README's
//! warning. [`local_state::write_atomic_private`] keeps the file `0600`, so it is protected from
//! other users on the machine and from nothing else: anything running as this user can read it,
//! and it lands in any backup of the folder. Nothing is stored until the Remember Password box
//! is ticked, and unticking it clears what was stored, so a player who never opts in never has
//! a secret on disk.

use std::collections::BTreeMap;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::local_state;

/// The auto-login store, `benilla-config/autologin.toml`.
///
/// Loaded once at startup and written back whenever a field it owns changes. A missing or
/// unparseable file is [`Default`], never an error that blocks the screen: the login screen has
/// to come up even if this file is corrupt, since it is the only way to fix it.
#[derive(Resource, Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AutoLogin {
    /// Whether the password is kept and refilled. The screen's own Remember Password box.
    pub(crate) enabled: bool,
    /// The account name. Shared in spirit with `benilla-config/account` (the stock Remember
    /// Account Name box) but kept separately: that file is the reference's `accountName` and is
    /// written by the stock checkbox, and tying the two would make unticking one clear the other.
    pub(crate) account: String,
    /// **Plaintext.** Empty means no auto-login, whatever `enabled` says — see [`Self::armed`].
    pub(crate) password: String,
    /// The same credential as a blob, written by nampower's `EncryptedServerLogin`
    /// (`crate::credential`). When present it **wins** over [`Self::password`], and the login
    /// screen's refill is the only reader — [`Self::effective_password`] is that one read.
    ///
    /// Additive on purpose: the plaintext field stays exactly as it was, because storing the
    /// password in plaintext was the player's own explicit choice and swapping it out from under
    /// them is not what "implement these verbs" asked for. An addon (or a future tick-box) opts
    /// in by writing this one; nothing migrates by itself.
    pub(crate) password_encrypted: Option<String>,
    /// Per-realm memory, keyed by the realm's name as the realm list gives it.
    pub(crate) realms: BTreeMap<String, RealmMemory>,
}

/// What the character screen remembers for one realm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RealmMemory {
    /// The character last entered the world as, by name; the row auto-entry picks.
    pub(crate) last_character: Option<String>,
    /// The player's own row order, by character name. Names no longer on the account are
    /// ignored at apply time rather than pruned here, so a character deleted on another machine
    /// (or a realm temporarily returning a short roster) does not silently lose the whole order.
    pub(crate) order: Vec<String>,
    /// Whether the reorder arrows are hidden. The mod's `char_buttons_locked`, and locked is its
    /// default: the arrows sit on top of the row art, so they are opt-in.
    pub(crate) characters_locked: bool,
}

/// Locked is the resting state — the arrows sit over the row art, so they are opt-in — and a
/// derived `Default` would give `false`, so the impl is written out.
impl Default for RealmMemory {
    fn default() -> Self {
        Self {
            last_character: None,
            order: Vec::new(),
            characters_locked: true,
        }
    }
}

impl AutoLogin {
    /// The password to refill the login box with: the blob decrypted when there is one, else the
    /// plaintext field.
    ///
    /// A blob that does not decrypt — made on another machine, made before the key file was
    /// replaced, or tampered with — answers **empty**, not the plaintext field: falling back
    /// would refill a stale password the player has since replaced with the blob, and the box
    /// being empty is the signal that something needs retyping.
    pub(crate) fn effective_password(&self) -> String {
        match self.password_encrypted.as_deref() {
            Some(blob) => crate::credential::decrypt(blob).unwrap_or_default(),
            None => self.password.clone(),
        }
    }

    /// Store a credential as a blob, nampower's `EncryptedServerLogin`. The plaintext field is
    /// cleared, so the two never both hold a secret.
    pub(crate) fn store_encrypted(&mut self, account: &str, blob: &str) {
        self.enabled = true;
        self.account = account.to_string();
        self.password.clear();
        self.password_encrypted = Some(blob.to_string());
        self.save();
    }

    /// The store at [`local_state::autologin_path`]; defaults when absent, unreadable or
    /// malformed. A parse failure is warned about once rather than swallowed, because the file
    /// is hand-editable and a typo would otherwise look like the feature silently turning off.
    pub(crate) fn load() -> Self {
        let Some(path) = local_state::autologin_path() else {
            return Self::default();
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match toml::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                warn!(
                    "autologin: {} is not valid TOML ({e}) — ignoring it",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Write the store back, `0600`. Failure is warned about and dropped: losing the memory of
    /// which character was last played must never take the login screen down with it.
    pub(crate) fn save(&self) {
        let Some(path) = local_state::autologin_path() else {
            return;
        };
        // Nothing worth keeping and no file to clear: don't create one just to hold defaults.
        if *self == Self::default() && !path.exists() {
            return;
        }
        match toml::to_string_pretty(self) {
            Ok(text) => {
                if let Err(e) = local_state::write_atomic_private(&path, &text) {
                    warn!("autologin: saving {} failed: {e}", path.display());
                }
            }
            Err(e) => warn!("autologin: serializing failed: {e}"),
        }
    }

    /// The realm's memory, inserted empty on first use.
    pub(crate) fn realm_mut(&mut self, realm: &str) -> &mut RealmMemory {
        self.realms.entry(realm.to_string()).or_default()
    }

    /// The realm's memory if it has any; no entry is created by a read.
    pub(crate) fn realm(&self, realm: &str) -> Option<&RealmMemory> {
        self.realms.get(realm)
    }
}

/// Order `names` by the player's saved row order.
///
/// The contract, which is what the tests pin: every name in `names` comes out exactly once.
/// Saved names are taken first, in their saved order, and anything the order does not mention
/// keeps its server order on the end — so a character created since the order was saved appears
/// at the bottom rather than vanishing, and a name in the order that is no longer on the account
/// is skipped rather than leaving a hole.
pub(crate) fn apply_order(order: &[String], names: &[String]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(names.len());
    for want in order {
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(want)) {
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    for i in 0..names.len() {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn an_empty_order_keeps_the_servers_own_order() {
        let n = names(&["Aaa", "Bbb", "Ccc"]);
        assert_eq!(apply_order(&[], &n), vec![0, 1, 2]);
    }

    #[test]
    fn a_saved_order_is_applied() {
        let n = names(&["Aaa", "Bbb", "Ccc"]);
        assert_eq!(
            apply_order(&names(&["Ccc", "Aaa", "Bbb"]), &n),
            vec![2, 0, 1]
        );
    }

    /// A character made on another machine since the order was saved: it must still be shown.
    #[test]
    fn a_character_the_order_does_not_mention_lands_at_the_bottom() {
        let n = names(&["Aaa", "Bbb", "Ccc"]);
        assert_eq!(apply_order(&names(&["Ccc"]), &n), vec![2, 0, 1]);
    }

    /// A character deleted elsewhere: the order skips it rather than leaving a hole or panicking.
    #[test]
    fn an_order_naming_a_character_that_is_gone_skips_it() {
        let n = names(&["Aaa", "Bbb"]);
        assert_eq!(apply_order(&names(&["Zzz", "Bbb", "Aaa"]), &n), vec![1, 0]);
    }

    /// The property the screen depends on: a permutation, never a drop and never a duplicate.
    #[test]
    fn every_character_comes_out_exactly_once() {
        let n = names(&["Aaa", "Bbb", "Ccc", "Ddd"]);
        for order in [
            vec![],
            names(&["Ddd"]),
            names(&["Ddd", "Ccc", "Bbb", "Aaa"]),
            names(&["Zzz", "Zzz", "Bbb"]),
            // A duplicate in the file must not duplicate the row.
            names(&["Aaa", "Aaa", "Ccc"]),
        ] {
            let got = apply_order(&order, &n);
            let mut sorted = got.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, vec![0, 1, 2, 3], "order {order:?} gave {got:?}");
        }
    }

    /// The file is hand-editable, so it has to survive a round trip unchanged.
    #[test]
    fn the_store_round_trips_through_toml() {
        let mut v = AutoLogin {
            enabled: true,
            account: "ACCT".into(),
            password: "pw".into(),
            ..Default::default()
        };
        let m = v.realm_mut("C'Thun");
        m.last_character = Some("Testermcgeee".into());
        m.order = names(&["Testermcgeee", "Tesetertoo"]);
        m.characters_locked = false;

        let text = toml::to_string_pretty(&v).unwrap();
        assert_eq!(toml::from_str::<AutoLogin>(&text).unwrap(), v);
        assert!(
            text.contains("C'Thun"),
            "a realm name with an apostrophe has to survive its own quoting: {text}"
        );
    }

    /// A field benilla does not know is a typo or a newer build's key; either way it must not be
    /// silently dropped on the next save, which `deny_unknown_fields` turns into a load warning.
    #[test]
    fn an_unreadable_file_falls_back_to_defaults_rather_than_failing() {
        assert!(toml::from_str::<AutoLogin>("this is not toml").is_err());
        assert_eq!(
            toml::from_str::<AutoLogin>("").unwrap(),
            AutoLogin::default(),
            "an empty file is the same as no file"
        );
    }
}

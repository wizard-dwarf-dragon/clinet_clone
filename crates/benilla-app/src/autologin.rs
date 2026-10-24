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
//! holds, and the UI for the rest would be a second screen's worth of work. The mod persists
//! through SuperWoW's `ImportFile`/`ExportFile`, which this client now has
//! (`script/compat/nampower.rs`, fenced to `benilla-config/CustomFiles/`); this store still
//! writes its own file, because the fence deliberately cannot name it.
//!
//! **The password is stored encrypted** ([`crate::credential`]): an authenticated blob keyed on
//! 32 random bytes in a separate `0600` file, made by the same code nampower's `EncryptPassword`
//! and `EncryptedServerLogin` use. A plaintext password from an older build, or from a
//! hand-edited file, is upgraded in place the first time this store loads
//! ([`AutoLogin::migrate_plaintext`]).
//!
//! What that protects, stated so it is not mistaken for more: it answers the file being read by
//! another account on the machine, copied into a backup, or pasted into a bug report — the blob
//! is useless without the key file beside it. It does **not** protect against anything running
//! as this user, which reads the key as easily as the blob, and it cannot: the point of the
//! feature is logging in without typing a secret, so no secret of the player's is in the chain
//! to key it on. [`local_state::write_atomic_private`] keeps both files `0600` from their first
//! byte. Nothing is stored until the Remember Password box is ticked, and unticking it clears
//! both forms, so a player who never opts in never has a credential on disk.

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
    /// **The older plaintext form**, kept only so a file written by a build before
    /// [`Self::password_encrypted`] still logs in once. [`Self::migrate_plaintext`] empties it at
    /// startup, so a current build leaves it empty and nothing new is ever written here.
    pub(crate) password: String,
    /// The credential as an authenticated blob ([`crate::credential`]) — **what the Remember
    /// Password box writes**, and what nampower's `EncryptedServerLogin` writes. When present it
    /// wins over [`Self::password`], and the login screen's refill is the only reader:
    /// [`Self::effective_password`] is that one read.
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

/// Encrypt `password` **and read it back**, answering `None` unless the round trip holds.
///
/// The check is the point. `credential::encrypt` writes a blob against the key file it finds, and
/// a caller that then clears the plaintext has destroyed the only readable copy — so if the blob
/// and the key ever disagree, the password is simply gone, and the first anyone learns of it is a
/// login box that refills empty.
///
/// That is not hypothetical: it happened to the player's own store during this feature's own
/// development. Two unit tests ran concurrently, one of them redirecting the config directory
/// through a process-wide environment variable, and a blob written against one key landed in a
/// file beside another. A round trip checked here would have refused to clear the plaintext and
/// the password would have survived.
fn sealed(password: &str) -> Option<String> {
    let blob = crate::credential::encrypt(password)?;
    if crate::credential::decrypt(&blob).as_deref() != Some(password) {
        warn!("autologin: the sealed password did not read back — keeping what was there");
        return None;
    }
    Some(blob)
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

    /// Remember `account` and `password` as the Remember Password box's store — the password
    /// **encrypted**. The one write path the login screen uses.
    ///
    /// A no-op when the stored credential already matches, so an ordinary login neither rewrites
    /// the file nor re-rolls the blob's nonce; without that guard every login would look like a
    /// change to anything watching the folder, and the file's mtime would stop meaning anything.
    ///
    /// When encryption is unavailable — no config home, or a key file that cannot be written —
    /// **nothing is stored** and the warning says so. The alternative is falling back to the
    /// plaintext field, which is the one outcome this box is no longer allowed to produce: a
    /// silent downgrade is worse than a box that visibly did not take, because the player cannot
    /// see the difference.
    pub(crate) fn remember(&mut self, account: &str, password: &str) {
        if self.account == account
            && self.password.is_empty()
            && self.password_encrypted.is_some()
            && self.effective_password() == password
        {
            return;
        }
        let Some(blob) = sealed(password) else {
            warn!("autologin: the password could not be sealed — it was not stored");
            // The account is still worth keeping; any older secret is not. A password that
            // cannot be encrypted must not be left behind in the plaintext field either.
            self.account = account.to_string();
            self.password.clear();
            self.password_encrypted = None;
            self.save();
            return;
        };
        self.store_encrypted(account, &blob);
    }

    /// Upgrade a plaintext password from a build before [`Self::password_encrypted`] existed, or
    /// from a hand-edited file. Called once at startup; answers whether the file changed, which
    /// is what the tests read.
    ///
    /// A blob already present **wins**, which makes a non-empty plaintext field stale rather
    /// than a second credential: it is cleared, not encrypted, because
    /// [`Self::effective_password`] would never have read it and leaving it would be a secret on
    /// disk that nothing uses.
    ///
    /// If encryption fails the plaintext is **put back**. Losing the password the player asked
    /// this client to remember, because a key file could not be made, is a worse outcome than
    /// leaving the file exactly as it was found.
    pub(crate) fn migrate_plaintext(&mut self) -> bool {
        if self.password.is_empty() {
            return false;
        }
        if self.password_encrypted.is_some() {
            self.password.clear();
            self.save();
            return true;
        }
        let pass = std::mem::take(&mut self.password);
        match sealed(&pass) {
            Some(blob) => {
                self.password_encrypted = Some(blob);
                self.save();
                info!("autologin: the stored password was upgraded to the encrypted form");
                true
            }
            None => {
                self.password = pass;
                warn!(
                    "autologin: the password could not be sealed — the stored one is still in \
                     the older plaintext form"
                );
                false
            }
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

    /// A scoped config home, so a test's key file and store are its own. The lock is the env
    /// guard's: `BENILLA_HOME` is process-wide, so two of these running at once would each see
    /// the other's home.
    type Guards = (
        std::sync::MutexGuard<'static, ()>,
        local_state::test_env::EnvGuard,
        local_state::test_env::EnvGuard,
    );

    fn scoped_home(tag: &str) -> (std::path::PathBuf, Guards) {
        let lock = local_state::test_env::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("benilla-auto-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("temp dir");
        let g = local_state::test_env::EnvGuard::set("BENILLA_HOME", tmp.to_str().unwrap());
        let c = local_state::test_env::EnvGuard::unset("WOW_CAPTURE");
        (tmp.clone(), (lock, g, c))
    }

    /// What the Remember Password box now writes. Asserted against the file's own bytes, because
    /// the struct being right while the file holds the password would be the bug.
    #[test]
    fn remembering_a_password_writes_a_blob_and_not_the_password() {
        let (tmp, _guards) = scoped_home("remember");

        let mut auto = AutoLogin {
            enabled: true,
            ..Default::default()
        };
        auto.remember("MYACCOUNT", "hunter2");

        assert_eq!(auto.account, "MYACCOUNT");
        assert!(auto.password.is_empty(), "nothing is written in the clear");
        assert_eq!(auto.effective_password(), "hunter2", "and it reads back");

        let text = std::fs::read_to_string(tmp.join("autologin.toml")).expect("the store");
        assert!(
            !text.contains("hunter2"),
            "autologin.toml must not contain the password:\n{text}"
        );

        // The same credential again must not re-roll the blob: an unchanged login is not a write.
        let before = auto.password_encrypted.clone();
        auto.remember("MYACCOUNT", "hunter2");
        assert_eq!(
            auto.password_encrypted, before,
            "an unchanged credential leaves the blob alone"
        );

        // A changed password does replace it, and still decrypts to the new one.
        auto.remember("MYACCOUNT", "hunter3");
        assert_ne!(auto.password_encrypted, before);
        assert_eq!(auto.effective_password(), "hunter3");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A store written by a build before the blob existed: it logs in once, and the next launch
    /// upgrades it in place. This is the path grom's own file takes.
    #[test]
    fn a_plaintext_password_is_upgraded_in_place() {
        let (tmp, _guards) = scoped_home("migrate");

        let mut auto = AutoLogin {
            enabled: true,
            account: "MYACCOUNT".into(),
            password: "hunter2".into(),
            ..Default::default()
        };
        // Before the upgrade the old field is what refills — an older file still works.
        assert_eq!(auto.effective_password(), "hunter2");

        assert!(auto.migrate_plaintext(), "the file changed");
        assert!(auto.password.is_empty(), "the plaintext field is emptied");
        assert_eq!(
            auto.effective_password(),
            "hunter2",
            "and the credential survives the upgrade"
        );
        let text = std::fs::read_to_string(tmp.join("autologin.toml")).expect("the store");
        assert!(
            !text.contains("hunter2"),
            "the upgraded file must not contain the password:\n{text}"
        );

        // Idempotent: a second launch has nothing to do.
        assert!(!auto.migrate_plaintext(), "nothing left to upgrade");

        // A stale plaintext field beside a blob is cleared, not encrypted: `effective_password`
        // never read it, so keeping it would be a secret on disk that nothing uses.
        let mut both = AutoLogin {
            enabled: true,
            password: "stale".into(),
            password_encrypted: auto.password_encrypted.clone(),
            ..Default::default()
        };
        assert!(both.migrate_plaintext());
        assert!(both.password.is_empty());
        assert_eq!(both.effective_password(), "hunter2", "the blob still wins");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The branch that cost the player their stored password once: when the credential cannot be
    /// sealed, the plaintext must be **put back**, not dropped. Driven here by the hermetic
    /// capture flag, which is the one state in which `encrypt` honestly cannot work.
    #[test]
    fn a_password_that_cannot_be_sealed_is_kept_rather_than_lost() {
        let _lock = local_state::test_env::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _c = local_state::test_env::EnvGuard::set("WOW_CAPTURE", "1");

        assert!(
            sealed("hunter2").is_none(),
            "no config home, so there is no key to seal against"
        );
        let mut auto = AutoLogin {
            enabled: true,
            account: "MYACCOUNT".into(),
            password: "hunter2".into(),
            ..Default::default()
        };
        assert!(!auto.migrate_plaintext(), "nothing changed");
        assert_eq!(
            auto.password, "hunter2",
            "the only readable copy must still be there"
        );
        assert_eq!(auto.effective_password(), "hunter2");

        // And `remember` does not leave a blob nothing can read.
        auto.remember("MYACCOUNT", "hunter3");
        assert!(auto.password_encrypted.is_none());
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

/// A one-off check of the player's *real* store, run by hand: `cargo test -p benilla-app --lib
/// the_live_store_still_decrypts -- --ignored --nocapture`. Ignored because it reads the real
/// config directory, which no ordinary test may do.
#[cfg(test)]
mod live_check {
    /// Does the blob in the real `autologin.toml` still decrypt? Prints the length only — never
    /// the password, which is the whole point of the file.
    #[test]
    #[ignore = "reads the real benilla-config"]
    fn the_live_store_still_decrypts() {
        let auto = super::AutoLogin::load();
        println!(
            "enabled={} account_len={} plaintext_len={} blob={}",
            auto.enabled,
            auto.account.len(),
            auto.password.len(),
            auto.password_encrypted
                .as_deref()
                .map_or("none".to_string(), |b| format!("{} chars", b.len()))
        );
        let pw = auto.effective_password();
        println!("effective_password length = {}", pw.len());
        assert!(
            !pw.is_empty() || auto.password_encrypted.is_none(),
            "a stored blob that answers empty means the login box will refill empty"
        );
    }
}

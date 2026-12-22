//! Where the logins Plancia keeps are kept: the desktop's keyring.
//!
//! The logins (of a cluster's Prometheus and of its Argo CD) are one entry
//! of the keyring,
//! named "Plancia logins": the Secret Service on Linux (GNOME Keyring,
//! KWallet, KeePassXC), the Keychain on macOS. The entry holds the text
//! `logins.toml` used to hold, so the keyring is asked once at startup
//! and once for every change, and unlocks once.
//!
//! Versions before this one kept that text in `logins.toml`, a file
//! only its owner can read. [`load`] moves what such a file holds into
//! the keyring and removes the file, once the keyring gave it back as
//! it was written. Where there is no keyring to talk to (a session
//! without one, a keyring that stays locked), the file goes on being
//! used as before and [`Place::File`] says why, for the Settings dialog.
//!
//! Nothing here prints, logs or puts in an error what a login holds.

use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::settings::Logins;

/// One named secret text somewhere safe. The keyring in the app; a
/// value in memory in tests.
pub trait Vault: Send + Sync {
    /// The text kept, or `None` when nothing is.
    fn read(&self) -> Result<Option<String>, String>;
    /// Keep `text` in place of what was kept.
    fn write(&self, text: &str) -> Result<(), String>;
    /// Keep nothing.
    fn remove(&self) -> Result<(), String>;
}

/// Where the logins are kept now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Place {
    /// Not known yet: the keyring was asked and has not answered. Until
    /// it does, the logins are those of `logins.toml`, if there is one.
    #[default]
    Asking,
    /// In the desktop's keyring.
    Keyring,
    /// In `logins.toml`, because the keyring cannot be used: why, in
    /// words for the user.
    File(String),
}

/// What [`load`] found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Kept {
    pub logins: Logins,
    pub place: Place,
    /// How many logins were moved from `logins.toml` into the keyring.
    pub moved: usize,
    /// A problem worth telling, that names no login.
    pub warning: Option<String>,
}

/// Read the logins: from the keyring, taking in what `logins.toml`
/// still holds, or from that file where there is no keyring (`vault` is
/// `None` where it was turned off, with the reason).
pub fn load(vault: Result<&dyn Vault, String>, file: &Path) -> Kept {
    let (in_file, unread) = Logins::load(file);
    let from_file =
        |why: String| Kept { logins: in_file.clone(), place: Place::File(why), moved: 0, warning: unread.clone() };
    let vault = match vault {
        Ok(vault) => vault,
        Err(why) => return from_file(why),
    };
    let in_keyring = match vault.read() {
        Ok(None) => Logins::default(),
        Ok(Some(text)) => match Logins::from_text(&text) {
            Some(logins) => logins,
            // Never written over: a newer version may read it.
            None => return from_file("its entry \"Plancia logins\" cannot be read by this version".to_string()),
        },
        Err(why) => return from_file(why),
    };
    if in_file.is_empty() {
        return Kept { logins: in_keyring, place: Place::Keyring, moved: 0, warning: unread };
    }
    // A file beside a keyring is the newer of the two: it was written
    // by an older version, or while the keyring could not be used.
    let moved = in_file.len();
    let all = in_keyring.with(&in_file);
    let written = vault.write(&all.to_text()).and_then(|()| match vault.read()? {
        Some(back) if Logins::from_text(&back).as_ref() == Some(&all) => Ok(()),
        _ => Err("it did not give back what was written to it".to_string()),
    });
    match written {
        Ok(()) => {
            let warning = match std::fs::remove_file(file) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Some(format!(
                    "the logins are in the keyring now, but {} could not be removed: {err}",
                    file.display()
                )),
                _ => None,
            };
            Kept { logins: all, place: Place::Keyring, moved, warning }
        }
        Err(why) => Kept { logins: all, place: Place::File(why), moved: 0, warning: None },
    }
}

/// Keep `logins` at `place`: in the keyring, or in the file. A keyring
/// that refuses is answered by writing the file instead; the place the
/// logins are in afterwards comes back.
pub fn save(logins: &Logins, place: &Place, vault: Option<&dyn Vault>, file: &Path) -> Result<Place, String> {
    if let (Place::Keyring, Some(vault)) = (place, vault) {
        let kept = if logins.is_empty() { vault.remove() } else { vault.write(&logins.to_text()) };
        match kept {
            Ok(()) => return Ok(Place::Keyring),
            Err(why) => {
                logins.save(file).map_err(|err| format!("the logins could not be kept: {why}; {err}"))?;
                return Ok(Place::File(why));
            }
        }
    }
    logins.save(file).map_err(|err| format!("the logins file {} could not be written: {err}", file.display()))?;
    Ok(place.clone())
}

/// The desktop's keyring, for the logins that go with the settings file
/// at `settings`. `PLANCIA_KEYRING=off` turns it off.
pub fn system(settings: &Path) -> Result<Arc<dyn Vault>, String> {
    if std::env::var("PLANCIA_KEYRING").is_ok_and(|v| matches!(v.trim(), "off" | "0" | "no" | "false")) {
        return Err("it is turned off with PLANCIA_KEYRING".to_string());
    }
    keyring::open(&account(settings, crate::settings::default_path().as_deref()))
}

/// The name of the entry's account: "logins", or one of its own for
/// settings that are not at their usual place, so that a second set of
/// settings (a trial, a test) never reads or writes the first's logins.
fn account(settings: &Path, usual: Option<&Path>) -> String {
    match usual == Some(settings) {
        true => "logins".to_string(),
        false => format!("logins of {}", settings.display()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod keyring {
    use std::collections::HashMap;
    use std::sync::{Arc, OnceLock};

    use keyring_core::{CredentialStore, Entry, Error};

    use super::Vault;

    const SERVICE: &str = "plancia";

    pub fn open(account: &str) -> Result<Arc<dyn Vault>, String> {
        static STORE: OnceLock<Result<Arc<CredentialStore>, String>> = OnceLock::new();
        let store = STORE.get_or_init(|| store().map_err(|err| said(&err))).clone()?;
        #[cfg(target_os = "linux")]
        let named = HashMap::from([("label", "Plancia logins")]);
        #[cfg(not(target_os = "linux"))]
        let named: HashMap<&str, &str> = HashMap::new();
        let entry = Entry::new_in_store_with_modifiers(&store, SERVICE, account, &named).map_err(|err| said(&err))?;
        Ok(Arc::new(Keyring(entry)))
    }

    #[cfg(target_os = "linux")]
    fn store() -> Result<Arc<CredentialStore>, Error> {
        Ok(zbus_secret_service_keyring_store::Store::new()?)
    }

    #[cfg(target_os = "macos")]
    fn store() -> Result<Arc<CredentialStore>, Error> {
        Ok(apple_native_keyring_store::keychain::Store::new()?)
    }

    struct Keyring(Entry);

    impl Vault for Keyring {
        fn read(&self) -> Result<Option<String>, String> {
            match self.0.get_password() {
                Ok(text) => Ok(Some(text)),
                Err(Error::NoEntry) => Ok(None),
                Err(err) => Err(said(&err)),
            }
        }

        fn write(&self, text: &str) -> Result<(), String> {
            self.0.set_password(text).map_err(|err| said(&err))
        }

        fn remove(&self) -> Result<(), String> {
            match self.0.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(err) => Err(said(&err)),
            }
        }
    }

    /// A keyring's refusal in words. Some of its errors carry what was
    /// read or written, so only those that cannot are quoted.
    fn said(err: &Error) -> String {
        match err {
            Error::NoStorageAccess(why) => format!("it cannot be reached or stays locked ({why})"),
            Error::PlatformFailure(why) => format!("it answered with an error ({why})"),
            Error::NoDefaultStore => "there is none on this desktop".to_string(),
            Error::Ambiguous(_) => "it holds more than one entry named \"Plancia logins\"".to_string(),
            Error::TooLong(..) => "it does not take an entry of this size".to_string(),
            _ => "it could not read or write the entry \"Plancia logins\"".to_string(),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod keyring {
    pub fn open(_account: &str) -> Result<std::sync::Arc<dyn super::Vault>, String> {
        Err("this system's keyring is not supported yet".to_string())
    }
}

/// A vault in memory, for tests: it keeps what it is given, or refuses
/// everything as a desktop without a keyring does.
#[derive(Debug, Default)]
pub struct Memory {
    text: Mutex<Option<String>>,
    broken: Mutex<Option<String>>,
}

impl Memory {
    pub fn holding(text: &str) -> Self {
        Self { text: Mutex::new(Some(text.to_string())), broken: Mutex::default() }
    }

    /// From now on every question is refused with `why`; `None` mends it.
    pub fn refuse(&self, why: Option<&str>) {
        *self.broken.lock().unwrap() = why.map(str::to_string);
    }

    /// What is kept, whether or not it refuses.
    pub fn text(&self) -> Option<String> {
        self.text.lock().unwrap().clone()
    }

    fn open(&self) -> Result<(), String> {
        self.broken.lock().unwrap().clone().map_or(Ok(()), Err)
    }
}

impl Vault for Memory {
    fn read(&self) -> Result<Option<String>, String> {
        self.open()?;
        Ok(self.text())
    }

    fn write(&self, text: &str) -> Result<(), String> {
        self.open()?;
        *self.text.lock().unwrap() = Some(text.to_string());
        Ok(())
    }

    fn remove(&self) -> Result<(), String> {
        self.open()?;
        *self.text.lock().unwrap() = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_out_of_their_usual_place_have_an_entry_of_their_own() {
        let usual = Path::new("/home/ada/.config/plancia/settings.toml");
        assert_eq!(account(usual, Some(usual)), "logins");
        assert_eq!(
            account(Path::new("/tmp/x/plancia/settings.toml"), Some(usual)),
            "logins of /tmp/x/plancia/settings.toml"
        );
        assert_eq!(account(usual, None), "logins of /home/ada/.config/plancia/settings.toml");
    }
}

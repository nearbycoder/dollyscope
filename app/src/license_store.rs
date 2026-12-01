//! Persists the license key and the trial clock. The trial clock lives in two places (a file in
//! the config folder and the OS credential store) and the two are merged, so deleting the file
//! doesn't restart the trial.

use licensing::{Entitlement, License, LicenseError, TrialState};
use serde::{Deserialize, Serialize};

use crate::paths::Paths;

const CREDENTIAL_SERVICE: &str = "com.dollyscope.app.trial";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredLicense {
    key: String,
    activated_at: i64,
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub struct LicenseStore {
    paths: Paths,
    use_keychain: bool,
}

impl LicenseStore {
    pub fn new(paths: Paths) -> Self {
        // Tests and headless runs never touch the person's credential store.
        let use_keychain = std::env::var_os("DOLLYSCOPE_HOME").is_none() && rune::tooling::headless_run().is_none();
        Self { paths, use_keychain }
    }

    fn read_keychain(&self) -> Option<TrialState> {
        if !self.use_keychain {
            return None;
        }
        let cred = rune::credentials::Credentials::system().read(CREDENTIAL_SERVICE).ok().flatten()?;
        serde_json::from_slice(cred.secret()).ok()
    }

    fn write_keychain(&self, t: &TrialState) {
        if !self.use_keychain {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec(t) {
            let _ = rune::credentials::Credentials::system().write(CREDENTIAL_SERVICE, "trial", &bytes);
        }
    }

    /// Loads (or starts) the trial and records that the app ran now.
    pub fn trial(&self) -> TrialState {
        let file: Option<TrialState> = std::fs::read(self.paths.trial_file()).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let kc = self.read_keychain();
        let now = now();
        let mut t = TrialState::merge(file, kc).unwrap_or_else(|| TrialState::start(now));
        t.touch(now);
        let _ = model::write_atomic(&self.paths.trial_file(), &serde_json::to_vec(&t).unwrap_or_default());
        self.write_keychain(&t);
        t
    }

    pub fn license(&self) -> Option<License> {
        let bytes = std::fs::read(self.paths.license_file()).ok()?;
        let stored: StoredLicense = serde_json::from_slice(&bytes).ok()?;
        licensing::verify(&stored.key).ok()
    }

    /// Verifies and saves a key.
    pub fn activate(&self, key: &str) -> Result<License, LicenseError> {
        let lic = licensing::verify(key)?;
        let stored = StoredLicense { key: lic.key.clone(), activated_at: now() };
        let _ = model::write_atomic(&self.paths.license_file(), &serde_json::to_vec_pretty(&stored).unwrap_or_default());
        Ok(lic)
    }

    /// Removes the license from this computer (to move it to another).
    pub fn deactivate(&self) {
        let _ = std::fs::remove_file(self.paths.license_file());
    }

    pub fn entitlement(&self) -> Entitlement {
        licensing::entitlement(now(), &self.trial(), self.license().as_ref())
    }
}

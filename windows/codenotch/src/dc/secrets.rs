//! Where AgentIsland keeps keys: the Windows Credential Manager, never config.json or a log.
//!
//! Everything secret goes through `SecretStore`, so tests run against `MemoryStore` and never
//! touch the user's real vault. Targets are namespaced `AgentIsland/<kind>/<id>` so they are easy
//! to find (and remove) in Control Panel → Credential Manager.

#[cfg(any(test, not(windows)))]
use std::collections::HashMap;
#[cfg(any(test, not(windows)))]
use std::sync::Mutex;

/// Longest secret accepted; the Credential Manager blob limit is 2560 bytes.
pub const MAX_SECRET_BYTES: usize = 2048;

pub trait SecretStore: Send + Sync {
    fn get(&self, target: &str) -> Option<String>;
    fn set(&self, target: &str, secret: &str) -> Result<(), String>;
    /// Removing a target that does not exist is not an error.
    fn delete(&self, target: &str) -> Result<(), String>;
}

pub fn target(kind: &str, id: &str) -> String {
    format!("{}/{kind}/{id}", agentisland_brand::APP_NAME)
}

fn validate(secret: &str) -> Result<(), String> {
    if secret.is_empty() {
        return Err("empty secret".into());
    }
    if secret.len() > MAX_SECRET_BYTES {
        return Err(format!("secret longer than {MAX_SECRET_BYTES} bytes"));
    }
    if secret.chars().any(|c| c.is_control()) {
        return Err("secret contains control characters".into());
    }
    Ok(())
}

/// The process-wide store: the Windows vault on Windows, memory elsewhere (the app is Windows-only;
/// the fallback only keeps other platforms compiling).
pub fn store() -> &'static dyn SecretStore {
    #[cfg(windows)]
    {
        static S: WinCredStore = WinCredStore;
        &S
    }
    #[cfg(not(windows))]
    {
        static S: std::sync::OnceLock<MemoryStore> = std::sync::OnceLock::new();
        S.get_or_init(MemoryStore::default)
    }
}

#[cfg(any(test, not(windows)))]
#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, String>>,
}

#[cfg(any(test, not(windows)))]
impl SecretStore for MemoryStore {
    fn get(&self, target: &str) -> Option<String> {
        self.map.lock().unwrap().get(target).cloned()
    }
    fn set(&self, target: &str, secret: &str) -> Result<(), String> {
        validate(secret)?;
        self.map.lock().unwrap().insert(target.into(), secret.into());
        Ok(())
    }
    fn delete(&self, target: &str) -> Result<(), String> {
        self.map.lock().unwrap().remove(target);
        Ok(())
    }
}

#[cfg(windows)]
pub struct WinCredStore;

#[cfg(windows)]
impl SecretStore for WinCredStore {
    fn get(&self, target: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
        let t: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let mut pcred: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            if CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, 0, &mut pcred).is_err() || pcred.is_null() {
                return None;
            }
            let c = &*pcred;
            let bytes = if c.CredentialBlobSize > 0 && !c.CredentialBlob.is_null() {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            } else {
                Vec::new()
            };
            CredFree(pcred as *const core::ffi::c_void);
            String::from_utf8(bytes).ok().filter(|s| !s.is_empty())
        }
    }

    fn set(&self, target: &str, secret: &str) -> Result<(), String> {
        use windows::core::PWSTR;
        use windows::Win32::Security::Credentials::{CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
        validate(secret)?;
        let mut t: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let mut user: Vec<u16> = agentisland_brand::APP_NAME.encode_utf16().chain(Some(0)).collect();
        let mut blob = secret.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(t.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        let r = unsafe { CredWriteW(&cred, 0) }.map_err(|e| format!("Credential Manager: {e}"));
        blob.iter_mut().for_each(|b| *b = 0); // do not leave the key in freed memory longer than needed
        r
    }

    fn delete(&self, target: &str) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};
        let t: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        match unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, 0) } {
            Ok(()) => Ok(()),
            // ERROR_NOT_FOUND (1168): nothing to delete
            Err(e) if e.code().0 as u32 == 0x8007_0490 => Ok(()),
            Err(e) => Err(format!("Credential Manager: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip() {
        let s = MemoryStore::default();
        assert_eq!(s.get("x"), None);
        s.set("x", "sk-abc").unwrap();
        assert_eq!(s.get("x").as_deref(), Some("sk-abc"));
        s.delete("x").unwrap();
        s.delete("x").unwrap();
        assert_eq!(s.get("x"), None);
    }

    #[test]
    fn secrets_are_validated() {
        let s = MemoryStore::default();
        assert!(s.set("x", "").is_err());
        assert!(s.set("x", "a\nb").is_err());
        assert!(s.set("x", &"k".repeat(MAX_SECRET_BYTES + 1)).is_err());
    }

    #[test]
    fn targets_are_namespaced() {
        assert_eq!(target("relay", "r1"), "AgentIsland/relay/r1");
    }

    /// Writes, reads and deletes one throwaway entry in the real vault. Opt in: it touches the
    /// user's Credential Manager (and cleans up after itself).
    #[cfg(windows)]
    #[test]
    #[ignore = "Writes a throwaway entry to the real Windows Credential Manager; opt in explicitly"]
    fn windows_vault_roundtrip() {
        let t = target("selftest", &format!("{}", std::process::id()));
        WinCredStore.set(&t, "sk-roundtrip-测试").unwrap();
        assert_eq!(WinCredStore.get(&t).as_deref(), Some("sk-roundtrip-测试"));
        WinCredStore.delete(&t).unwrap();
        assert_eq!(WinCredStore.get(&t), None);
        WinCredStore.delete(&t).unwrap();
    }
}

//! A join code admits a link. A per-profile signing key identifies a returning player.
//! The host pins the public key on first join, including across reconnect lobbies.
use crate::log::{digest, Alg};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use windows_sys::Win32::Security::Cryptography::{
    BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair,
    BCryptImportKeyPair, BCryptSignHash, BCryptVerifySignature, BCRYPT_ECCPRIVATE_BLOB,
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_KEY_HANDLE,
};

pub(crate) const UPDATE: &str =
    "Join proof missing. Update wartales-mp on both PCs and join by code again.";

#[derive(Default)]
pub(crate) struct Grant(Mutex<Option<(String, [u8; 32])>>);

impl Grant {
    pub fn issue(&self, lobby: &str) -> Value {
        let mut nonce = [0; 32];
        crate::rand_bytes(&mut nonce);
        self.set(lobby, nonce);
        json!(nonce)
    }

    pub fn set(&self, lobby: &str, nonce: [u8; 32]) {
        *self.0.lock().unwrap() = Some((lobby.to_owned(), nonce));
    }

    fn message(&self, lobby: &str, game: &str) -> Result<Vec<u8>> {
        let grant = self.0.lock().unwrap();
        let Some((id, nonce)) = &*grant else {
            bail!(UPDATE)
        };
        if id != lobby {
            bail!("Join this lobby by its own code first");
        }
        Ok(serde_json::to_vec(&(
            "wartales-mp/join/1",
            lobby,
            game,
            nonce,
        ))?)
    }

    pub(super) fn sign(&self, lobby: &str, game: &str, key: &Key) -> Result<Value> {
        let hash = digest(Alg::Sha256, &self.message(lobby, game)?);
        let mut signature = [0; 64];
        let mut size = 0;
        // SAFETY: live P-256 key, SHA-256 digest and fixed-width r || s output.
        check(unsafe {
            BCryptSignHash(
                key.0,
                null(),
                hash.as_ptr(),
                32,
                signature.as_mut_ptr(),
                64,
                &raw mut size,
                0,
            )
        })?;
        anyhow::ensure!(size == 64, "Missing join signature");
        Ok(json!([key.export(false)?, signature.as_slice()]))
    }

    pub fn verify(&self, lobby: &str, game: &str, proof: &Value) -> Result<Vec<u8>> {
        let hash = digest(Alg::Sha256, &self.message(lobby, game)?);
        if proof.is_null() {
            bail!(UPDATE)
        }
        let bytes = |v: &Value, n| -> Result<Vec<u8>> {
            let invalid = || anyhow!("Invalid player proof");
            let items = v.as_array().filter(|a| a.len() == n).ok_or_else(invalid)?;
            items
                .iter()
                .map(|x| {
                    x.as_u64()
                        .and_then(|i| u8::try_from(i).ok())
                        .ok_or_else(invalid)
                })
                .collect()
        };
        let public = bytes(&proof[0], 72)?;
        let signature = bytes(&proof[1], 64)?;
        let key = Key::import(&public, false)?;
        // SAFETY: imported public key and buffers of the checked lengths above.
        check(unsafe {
            BCryptVerifySignature(key.0, null(), hash.as_ptr(), 32, signature.as_ptr(), 64, 0)
        })?;
        Ok(public)
    }
}

pub(super) struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this handle was created or imported once and is uniquely owned.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

fn check(status: i32) -> Result<()> {
    anyhow::ensure!(status == 0, "Player proof failed ({status:#x})");
    Ok(())
}

impl Key {
    fn generate() -> Result<Self> {
        let mut h = null_mut();
        // SAFETY: the CNG P-256 pseudo-handle accepts a 256-bit key and a writable handle.
        check(unsafe { BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &raw mut h, 256, 0) })?;
        let key = Self(h);
        // SAFETY: h holds the generated, unfinalized pair.
        check(unsafe { BCryptFinalizeKeyPair(h, 0) })?;
        Ok(key)
    }

    fn import(bytes: &[u8], private: bool) -> Result<Self> {
        let mut h = null_mut();
        let kind = if private {
            BCRYPT_ECCPRIVATE_BLOB
        } else {
            BCRYPT_ECCPUBLIC_BLOB
        };
        let len = u32::try_from(bytes.len())?;
        anyhow::ensure!(len == if private { 104 } else { 72 }, "Invalid player key");
        // SAFETY: valid CNG algorithm, blob type and buffer. CNG validates the point.
        check(unsafe {
            BCryptImportKeyPair(
                BCRYPT_ECDSA_P256_ALG_HANDLE,
                null_mut(),
                kind,
                &raw mut h,
                bytes.as_ptr(),
                len,
                0,
            )
        })?;
        Ok(Self(h))
    }

    fn export(&self, private: bool) -> Result<Vec<u8>> {
        let kind = if private {
            BCRYPT_ECCPRIVATE_BLOB
        } else {
            BCRYPT_ECCPUBLIC_BLOB
        };
        // BCRYPT_ECCKEY_BLOB header + two 32-byte coordinates + optional private scalar.
        let mut buf = [0; 104];
        let mut size = 0;
        // SAFETY: live key, fixed buffer of the stated capacity and writable length.
        check(unsafe {
            BCryptExportKey(
                self.0,
                null_mut(),
                kind,
                buf.as_mut_ptr(),
                104,
                &raw mut size,
                0,
            )
        })?;
        anyhow::ensure!(size == if private { 104 } else { 72 }, "Invalid player key");
        Ok(buf[..size as usize].to_vec())
    }
}

fn load(path: &std::path::Path) -> Result<Key> {
    use std::io::{ErrorKind, Write};
    if path.try_exists()? {
        return Key::import(&std::fs::read(path)?, true);
    }
    let key = Key::generate()?;
    let bytes = key.export(true)?;
    match std::fs::File::create_new(path) {
        Ok(mut file) => {
            file.write_all(&bytes)?;
            file.sync_all()?;
            Ok(key)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Key::import(&std::fs::read(path)?, true),
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(test))]
pub(super) fn local_key() -> Result<Key> {
    // Keep the private key out of the directory players share for log reports.
    let dir = std::path::PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow!("No local profile"))?,
    );
    load(&dir.join("wartales-mp-player.key"))
}

#[cfg(test)]
pub(super) fn local_key() -> Result<Key> {
    static KEY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    Key::import(
        KEY.get_or_init(|| Key::generate().unwrap().export(true).unwrap()),
        true,
    )
}

#[cfg(test)]
#[test]
fn restart_keeps_identity_but_requires_a_new_signature() {
    let path = std::env::temp_dir().join(format!("wmp-{}-test.key", std::process::id()));
    let first = load(&path).unwrap();
    let next = load(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let g = Grant::default();
    assert!(g.sign("L1", "G1", &first).is_err());
    g.issue("L1");
    let old = g.sign("L1", "G1", &first).unwrap();
    let id = g.verify("L1", "G1", &old).unwrap();
    assert!(g.verify("L2", "G1", &old).is_err());
    assert!(g.verify("L1", "G2", &old).is_err());
    g.issue("L1");
    assert!(g.verify("L1", "G1", &old).is_err());
    let new = g.sign("L1", "G1", &next).unwrap();
    assert_eq!(g.verify("L1", "G1", &new).unwrap(), id);
}

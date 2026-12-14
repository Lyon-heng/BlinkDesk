use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use ed25519_dalek::{SigningKey, VerifyingKey};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

pub const ARGON2_M_KIB: u32 = 65536;
pub const ARGON2_T_COST: u32 = 3;
pub const ARGON2_P_COST: u32 = 1;

const MAX_CONSECUTIVE_FAILURES: u32 = 5;
const SAFE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const PAIR_CODE_ALPHABET: &[u8] = b"23456789abcdefghjkmnpqrstuvwxyz";
const DPAPI_PREFIX: &str = "dpapi:";

#[derive(Debug, Clone)]
pub struct HostAuthState {
    pub device_id: String,
    pub pwd_salt: [u8; 16],
    pub verifying_key: [u8; 32],
    pub signing_key: SigningKey,
    pub consecutive_failures: u32,
    pub locked_until: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyOutcome {
    Accepted { host_proof_hex: String },
    RejectedInvalid { remaining_attempts: u32 },
    LockedOut { retry_after_sec: u32 },
}

impl HostAuthState {
    /// Initializes ephemeral host auth state from a machine seed (kept for tests).
    pub fn new(machine_seed: &str, initial_password: &str) -> anyhow::Result<Self> {
        let device_id = derive_device_id(machine_seed);
        let mut key_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key_bytes);
        let signing_key = SigningKey::from_bytes(&key_bytes);

        let mut state = Self {
            device_id,
            pwd_salt: [0u8; 16],
            verifying_key: [0u8; 32],
            signing_key,
            consecutive_failures: 0,
            locked_until: None,
        };
        state.set_password(initial_password)?;
        Ok(state)
    }

    /// Loads or creates a persistent Ed25519 identity keypair protected by Windows DPAPI
    /// and derives `device_id` directly from SHA-256(public_key).
    pub fn load_or_create(identity_path: &Path, initial_password: &str) -> anyhow::Result<Self> {
        let key_bytes = if identity_path.exists() {
            let raw = fs::read_to_string(identity_path)?;
            let plain = dpapi_unprotect_bytes(raw.trim())?;
            if plain.len() != 32 {
                anyhow::bail!("corrupted identity key length: {}", plain.len());
            }
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&plain);
            arr
        } else {
            let mut arr = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut arr);
            let encoded = dpapi_protect_bytes(&arr)?;
            if let Some(parent) = identity_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            fs::write(identity_path, encoded)?;
            arr
        };

        let signing_key = SigningKey::from_bytes(&key_bytes);
        let device_id = derive_device_id_from_pubkey(&signing_key.verifying_key());
        let mut state = Self {
            device_id,
            pwd_salt: [0u8; 16],
            verifying_key: [0u8; 32],
            signing_key,
            consecutive_failures: 0,
            locked_until: None,
        };
        state.set_password(initial_password)?;
        Ok(state)
    }

    /// Generates an 8-character ambiguous-free temporary connection password.
    pub fn generate_temp_password() -> String {
        let mut rng = rand::thread_rng();
        let mut bytes = [0u8; 8];
        rng.fill_bytes(&mut bytes);
        bytes
            .iter()
            .map(|b| SAFE_ALPHABET[(*b as usize) % SAFE_ALPHABET.len()] as char)
            .collect()
    }

    /// Generates a 6-character ambiguous-free human-friendly pairing code (e.g. `x7k2q9`).
    pub fn generate_pair_code() -> String {
        let mut rng = rand::thread_rng();
        let mut bytes = [0u8; 6];
        rng.fill_bytes(&mut bytes);
        bytes
            .iter()
            .map(|b| PAIR_CODE_ALPHABET[(*b as usize) % PAIR_CODE_ALPHABET.len()] as char)
            .collect()
    }

    pub fn pwd_salt_hex(&self) -> String {
        hex::encode(self.pwd_salt)
    }

    pub fn pub_key_ed25519_b64(&self) -> String {
        let vk: VerifyingKey = self.signing_key.verifying_key();
        base64::engine::general_purpose::STANDARD.encode(vk.as_bytes())
    }

    /// Full SHA-256 hex fingerprint of the permanent Ed25519 identity public key.
    pub fn identity_fingerprint(&self) -> String {
        let vk = self.signing_key.verifying_key();
        hex::encode(Sha256::digest(vk.as_bytes()))
    }

    /// Re-derives Argon2id verifying key with a fresh 16-byte salt; plaintext is never retained.
    pub fn set_password(&mut self, password: &str) -> anyhow::Result<()> {
        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        let key = derive_verifying_key(password, &salt)?;
        self.pwd_salt = salt;
        self.verifying_key = key;
        self.consecutive_failures = 0;
        self.locked_until = None;
        Ok(())
    }

    /// 局域网免密直连使用的公开口令。仅在用户显式开启「局域网免密」时才通过 UDP 广播，
    /// 默认关闭时客户端无法获得，也就无法用该口令通过校验。
    pub fn lan_passwordless_secret(&self) -> String {
        let mut mac = HmacSha256::new_from_slice(self.signing_key.as_bytes())
            .expect("HMAC accepts any key length");
        mac.update(b"p2p-remote-lan-passwordless-v1");
        hex::encode(mac.finalize().into_bytes())
    }

    /// Verifies client HMAC proof in constant time and enforces exponential lockout after 5 failures.
    pub fn verify_client_proof(
        &mut self,
        nonce_hex: &str,
        session_req_id: &str,
        client_id: &str,
        client_proof_hex: &str,
    ) -> VerifyOutcome {
        self.verify_client_proof_with_lan(nonce_hex, session_req_id, client_id, client_proof_hex, None)
    }

    /// 与 `verify_client_proof` 相同，但额外允许用「局域网免密口令」派生的密钥通过校验。
    /// `lan_secret` 仅在配置开启局域网免密时传入，否则保持与普通密码校验完全一致。
    pub fn verify_client_proof_with_lan(
        &mut self,
        nonce_hex: &str,
        session_req_id: &str,
        client_id: &str,
        client_proof_hex: &str,
        lan_secret: Option<&str>,
    ) -> VerifyOutcome {
        let now = Instant::now();
        if let Some(until) = self.locked_until {
            if now < until {
                let rem = (until - now).as_secs().max(1) as u32;
                return VerifyOutcome::LockedOut {
                    retry_after_sec: rem,
                };
            }
            self.locked_until = None;
        }

        let provided = match hex::decode(client_proof_hex.trim()) {
            Ok(b) if b.len() == 32 => b,
            _ => return self.record_failure(now),
        };

        let mut matched_key = None;
        let expected = compute_client_proof(&self.verifying_key, nonce_hex, &self.device_id, session_req_id);
        if bool::from(expected.ct_eq(&provided)) {
            matched_key = Some(self.verifying_key);
        } else if let Some(secret) = lan_secret.filter(|s| !s.is_empty()) {
            if let Ok(alt_key) = derive_verifying_key(secret, &self.pwd_salt) {
                let alt_expected =
                    compute_client_proof(&alt_key, nonce_hex, &self.device_id, session_req_id);
                if bool::from(alt_expected.ct_eq(&provided)) {
                    matched_key = Some(alt_key);
                }
            }
        }

        if let Some(key) = matched_key {
            self.consecutive_failures = 0;
            self.locked_until = None;
            let host_proof = compute_host_proof(&key, nonce_hex, client_id);
            VerifyOutcome::Accepted {
                host_proof_hex: hex::encode(host_proof),
            }
        } else {
            self.record_failure(now)
        }
    }

    fn record_failure(&mut self, now: Instant) -> VerifyOutcome {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= MAX_CONSECUTIVE_FAILURES {
            let tier = self.consecutive_failures - MAX_CONSECUTIVE_FAILURES;
            let backoff_sec = match tier {
                0 => 30,
                1 => 120,
                _ => 600,
            };
            self.locked_until = Some(now + Duration::from_secs(backoff_sec));
            VerifyOutcome::LockedOut {
                retry_after_sec: backoff_sec as u32,
            }
        } else {
            VerifyOutcome::RejectedInvalid {
                remaining_attempts: MAX_CONSECUTIVE_FAILURES - self.consecutive_failures,
            }
        }
    }
}

pub fn derive_device_id_from_pubkey(vk: &VerifyingKey) -> String {
    let digest = Sha256::digest(vk.as_bytes());
    format!("dev_{}", hex::encode(&digest[..16]))
}

pub fn derive_device_id(machine_seed: &str) -> String {
    let ns = Uuid::NAMESPACE_OID;
    let id = Uuid::new_v5(&ns, machine_seed.as_bytes());
    format!("dev_{}", id.simple())
}

pub fn derive_verifying_key(password: &str, salt: &[u8; 16]) -> anyhow::Result<[u8; 32]> {
    let params = Params::new(ARGON2_M_KIB, ARGON2_T_COST, ARGON2_P_COST, Some(32))
        .map_err(|e| anyhow::anyhow!("argon2 params: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon2
        .hash_password_into(password.as_bytes(), salt, &mut out)
        .map_err(|e| anyhow::anyhow!("argon2 hash: {e}"))?;
    Ok(out)
}

pub fn compute_client_proof(
    verifying_key: &[u8; 32],
    nonce_hex: &str,
    device_id: &str,
    session_req_id: &str,
) -> [u8; 32] {
    if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(verifying_key) {
        let msg = format!("{nonce_hex}:{device_id}:{session_req_id}");
        mac.update(msg.as_bytes());
        return mac.finalize().into_bytes().into();
    }
    [0u8; 32]
}

pub fn compute_host_proof(verifying_key: &[u8; 32], nonce_hex: &str, client_id: &str) -> [u8; 32] {
    if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(verifying_key) {
        let msg = format!("HOST:{nonce_hex}:{client_id}");
        mac.update(msg.as_bytes());
        return mac.finalize().into_bytes().into();
    }
    [0u8; 32]
}

/// Encrypts arbitrary secret bytes for the current Windows user with DPAPI (`dpapi:<b64>`).
pub fn dpapi_protect_bytes(plain: &[u8]) -> anyhow::Result<String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_buf = plain.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: in_buf.len() as u32,
        pbData: in_buf.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let encoded = base64::engine::general_purpose::STANDARD.encode(slice);
        let _ = LocalFree(windows::Win32::Foundation::HLOCAL(out_blob.pbData as *mut _));
        Ok(format!("{DPAPI_PREFIX}{encoded}"))
    }
}

/// Decrypts a `dpapi:<b64>` string previously produced by `dpapi_protect_bytes`.
pub fn dpapi_unprotect_bytes(stored: &str) -> anyhow::Result<Vec<u8>> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) else {
        anyhow::bail!("missing dpapi prefix");
    };
    let mut cipher = base64::engine::general_purpose::STANDARD.decode(b64.trim())?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )?;
        let plain = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        let _ = LocalFree(windows::Win32::Foundation::HLOCAL(out_blob.pbData as *mut _));
        Ok(plain)
    }
}

pub fn dpapi_protect_string(plain: &str) -> anyhow::Result<String> {
    if plain.starts_with(DPAPI_PREFIX) {
        return Ok(plain.to_string());
    }
    dpapi_protect_bytes(plain.as_bytes())
}

pub fn dpapi_unprotect_string(stored: &str) -> anyhow::Result<String> {
    if !stored.starts_with(DPAPI_PREFIX) {
        return Ok(stored.to_string());
    }
    let bytes = dpapi_unprotect_bytes(stored)?;
    Ok(String::from_utf8(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_response_and_lockout_work() {
        let mut auth = HostAuthState::new("win-machine-guid-123", "A7K9M2P4").unwrap();
        let nonce = "aabbccddeeff00112233445566778899";
        let req_id = "req_01";
        let client_id = "android_1";

        let valid_key = derive_verifying_key("A7K9M2P4", &auth.pwd_salt).unwrap();
        let client_proof = hex::encode(compute_client_proof(&valid_key, nonce, &auth.device_id, req_id));

        let ok = auth.verify_client_proof(nonce, req_id, client_id, &client_proof);
        assert!(matches!(ok, VerifyOutcome::Accepted { .. }));

        for idx in 0..4 {
            let res = auth.verify_client_proof(nonce, req_id, client_id, "00".repeat(32).as_str());
            assert_eq!(
                res,
                VerifyOutcome::RejectedInvalid {
                    remaining_attempts: 4 - idx
                }
            );
        }
        let locked = auth.verify_client_proof(nonce, req_id, client_id, "00".repeat(32).as_str());
        assert_eq!(locked, VerifyOutcome::LockedOut { retry_after_sec: 30 });
    }

    #[test]
    fn dpapi_and_persistent_identity_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("p2p_id_test_{}.key", std::process::id()));
        let _ = fs::remove_file(&tmp);

        let a1 = HostAuthState::load_or_create(&tmp, "SecretPass99").unwrap();
        let a2 = HostAuthState::load_or_create(&tmp, "SecretPass99").unwrap();
        assert_eq!(a1.device_id, a2.device_id);
        assert_eq!(a1.identity_fingerprint(), a2.identity_fingerprint());
        assert!(a1.device_id.starts_with("dev_"));

        let protected = dpapi_protect_string("MyFixedPwd").unwrap();
        assert!(protected.starts_with("dpapi:"));
        assert_eq!(dpapi_unprotect_string(&protected).unwrap(), "MyFixedPwd");

        let pair = HostAuthState::generate_pair_code();
        assert_eq!(pair.len(), 6);
        assert!(pair.chars().all(|c| !matches!(c, '0' | 'o' | '1' | 'i' | 'l')));

        let _ = fs::remove_file(&tmp);
    }
}

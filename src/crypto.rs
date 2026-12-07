use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use std::path::Path;

pub const ENC_PREFIX: &str = "enc:v1:";

/// Resolve the 32-byte master key from `NET_WARDEN_MASTER_KEY` env var
/// or a local `.master.key` file next to `config.toml` (mode 0600).
pub fn resolve_master_key(config_path: &Path, create_if_missing: bool) -> Result<[u8; 32]> {
    if let Ok(env_key) = std::env::var("NET_WARDEN_MASTER_KEY") {
        if !env_key.trim().is_empty() {
            let hash = digest(&SHA256, env_key.as_bytes());
            let mut key = [0u8; 32];
            key.copy_from_slice(hash.as_ref());
            return Ok(key);
        }
    }

    let key_path = config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(".master.key");

    if key_path.exists() {
        let raw = std::fs::read_to_string(&key_path)
            .with_context(|| format!("Failed to read master key {}", key_path.display()))?;
        let bytes = STANDARD
            .decode(raw.trim())
            .context("Invalid base64 in .master.key")?;
        if bytes.len() != 32 {
            return Err(anyhow!("Invalid master key length in {}", key_path.display()));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes);
        return Ok(key);
    }

    if !create_if_missing {
        return Err(anyhow!(
            "Encrypted config value found, but master key is missing (expected {} or NET_WARDEN_MASTER_KEY)",
            key_path.display()
        ));
    }

    if let Some(parent) = key_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let rng = SystemRandom::new();
    let mut key = [0u8; 32];
    rng.fill(&mut key)
        .map_err(|_| anyhow!("Failed to generate random master key"))?;

    std::fs::write(&key_path, STANDARD.encode(key))
        .with_context(|| format!("Failed to write master key {}", key_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
    }

    Ok(key)
}

pub fn is_encrypted(val: &str) -> bool {
    val.starts_with(ENC_PREFIX)
}

pub fn encrypt_secret(key_bytes: &[u8; 32], plaintext: &str) -> Result<String> {
    if plaintext.is_empty() || is_encrypted(plaintext) {
        return Ok(plaintext.to_string());
    }
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key_bytes)
        .map_err(|_| anyhow!("Invalid encryption key"))?;
    let key = LessSafeKey::new(unbound);

    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| anyhow!("Failed to generate nonce"))?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);

    let mut in_out = plaintext.as_bytes().to_vec();
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut in_out)
        .map_err(|_| anyhow!("Failed to encrypt secret"))?;

    let mut combined = Vec::with_capacity(12 + in_out.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&in_out);
    Ok(format!("{ENC_PREFIX}{}", STANDARD.encode(combined)))
}

pub fn decrypt_secret(key_bytes: &[u8; 32], value: &str) -> Result<String> {
    if !is_encrypted(value) {
        return Ok(value.to_string());
    }
    let b64 = &value[ENC_PREFIX.len()..];
    let combined = STANDARD
        .decode(b64.trim())
        .context("Invalid base64 in encrypted secret")?;
    if combined.len() < 12 + 16 {
        return Err(anyhow!("Encrypted secret payload is too short"));
    }

    let (nonce_bytes, ct) = combined.split_at(12);
    let mut nonce_arr = [0u8; 12];
    nonce_arr.copy_from_slice(nonce_bytes);
    let nonce = Nonce::assume_unique_for_key(nonce_arr);

    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key_bytes)
        .map_err(|_| anyhow!("Invalid decryption key"))?;
    let key = LessSafeKey::new(unbound);

    let mut in_out = ct.to_vec();
    let plain = key
        .open_in_place(nonce, Aad::empty(), &mut in_out)
        .map_err(|_| anyhow!("Failed to decrypt secret (wrong master key or corrupted value)"))?;

    String::from_utf8(plain.to_vec()).context("Decrypted secret is not valid UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encrypt_decrypt_roundtrip() {
        let key = [42u8; 32];
        let secret = "super-secret-password-123!";
        let enc = encrypt_secret(&key, secret).unwrap();
        assert!(enc.starts_with(ENC_PREFIX));
        assert_ne!(enc, secret);

        let dec = decrypt_secret(&key, &enc).unwrap();
        assert_eq!(dec, secret);

        // Plaintext passthrough
        assert_eq!(decrypt_secret(&key, "plain").unwrap(), "plain");
    }
}

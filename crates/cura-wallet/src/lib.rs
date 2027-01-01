//! Encrypted keystore (Argon2id + AES-256-GCM) and BIP39 24-word Ed25519 wallet library.

use std::fs;
use std::path::Path;

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, Context, Result};
use argon2::Argon2;
use bip39::{Language, Mnemonic};
use cura_core::{pubkey_to_address, Transaction, TxPayload};
use ed25519_dalek::{Signer, SigningKey};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Debug, Serialize, Deserialize)]
pub struct EncryptedKeystore {
    pub version: u32,
    pub address: String,
    pub pubkey_hex: String,
    pub kdf: String,
    pub salt_hex: String,
    pub nonce_hex: String,
    pub ciphertext_hex: String,
}

/// Derive a deterministic 32-byte Ed25519 seed from a 24-word BIP39 mnemonic + optional passphrase.
pub fn mnemonic_to_signing_key(mnemonic: &Mnemonic, bip39_passphrase: &str) -> SigningKey {
    let seed = Zeroizing::new(mnemonic.to_seed(bip39_passphrase));
    let mut h = blake3::Hasher::new();
    h.update(b"CURAHASH_ED25519_KEY_V1");
    h.update(&*seed);
    let key_bytes = Zeroizing::new(*h.finalize().as_bytes());
    SigningKey::from_bytes(&key_bytes)
}

fn derive_aes_key(password: &str, salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut *out)
        .map_err(|e| anyhow!("argon2 kdf failed: {e}"))?;
    Ok(out)
}

pub fn create_encrypted_keystore(
    sk: &SigningKey,
    password: &str,
) -> Result<EncryptedKeystore> {
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let aes_key = derive_aes_key(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&*aes_key).map_err(|e| anyhow!("cipher init: {e}"))?;
    let secret = Zeroizing::new(sk.to_bytes());
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), secret.as_slice())
        .map_err(|e| anyhow!("encryption failed: {e}"))?;

    let pk = sk.verifying_key().to_bytes();
    Ok(EncryptedKeystore {
        version: 1,
        address: pubkey_to_address(&pk),
        pubkey_hex: hex::encode(pk),
        kdf: "argon2id-v19".to_string(),
        salt_hex: hex::encode(salt),
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_hex: hex::encode(ciphertext),
    })
}

pub fn save_keystore(path: &Path, ks: &EncryptedKeystore) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let json = serde_json::to_string_pretty(ks)?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(path, json)?;
    }
    Ok(())
}

pub fn load_keystore(path: &Path) -> Result<EncryptedKeystore> {
    let raw = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn unlock_keystore(ks: &EncryptedKeystore, password: &str) -> Result<SigningKey> {
    let salt_vec = hex::decode(&ks.salt_hex)?;
    let nonce_vec = hex::decode(&ks.nonce_hex)?;
    let ct = hex::decode(&ks.ciphertext_hex)?;
    if salt_vec.len() != 16 || nonce_vec.len() != 12 {
        return Err(anyhow!("corrupted keystore metadata"));
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&salt_vec);

    let aes_key = derive_aes_key(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&*aes_key).map_err(|e| anyhow!("cipher init: {e}"))?;
    let pt = Zeroizing::new(
        cipher
            .decrypt(Nonce::from_slice(&nonce_vec), ct.as_slice())
            .map_err(|_| anyhow!("wrong password or tampered keystore"))?,
    );
    if pt.len() != 32 {
        return Err(anyhow!("corrupted key length"));
    }
    let mut arr = Zeroizing::new([0u8; 32]);
    arr.copy_from_slice(&pt);
    let sk = SigningKey::from_bytes(&arr);
    if pubkey_to_address(&sk.verifying_key().to_bytes()) != ks.address {
        return Err(anyhow!("keystore address mismatch"));
    }
    Ok(sk)
}

pub fn generate_new_wallet(password: &str) -> Result<(String, EncryptedKeystore)> {
    if password.len() < 8 { anyhow::bail!("password must be at least 8 characters"); }
    let mut entropy = Zeroizing::new([0u8; 32]);
    rand::thread_rng().fill_bytes(&mut *entropy);
    let mnemonic = Mnemonic::from_entropy_in(Language::English, &*entropy)?;
    let sk = mnemonic_to_signing_key(&mnemonic, "");
    let ks = create_encrypted_keystore(&sk, password)?;
    Ok((mnemonic.to_string(), ks))
}

pub fn restore_wallet(words: &str, password: &str) -> Result<EncryptedKeystore> {
    if password.len() < 8 {
        anyhow::bail!("password must be at least 8 characters");
    }
    let mnemonic = Mnemonic::parse_in_normalized(Language::English, words)?;
    let sk = mnemonic_to_signing_key(&mnemonic, "");
    create_encrypted_keystore(&sk, password)
}

pub fn build_signed_tx(
    sk: &SigningKey,
    nonce: u64,
    fee_mol: u64,
    payload: TxPayload,
) -> Transaction {
    let pk = sk.verifying_key().to_bytes();
    let mut tx = Transaction {
        chain_id: cura_core::MAINNET_CHAIN_ID,
        from: pubkey_to_address(&pk),
        pubkey_hex: hex::encode(pk),
        nonce,
        fee_mol,
        payload,
        signature_hex: String::new(),
    };
    let sig = sk.sign(&tx.signing_bytes());
    tx.signature_hex = hex::encode(sig.to_bytes());
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bip39_encrypt_decrypt_and_sign_roundtrip() {
        let (words, ks) = generate_new_wallet("super-secret-pass").unwrap();
        assert_eq!(words.split_whitespace().count(), 24);
        assert!(ks.address.starts_with("cura1"));

        // Wrong password must fail
        assert!(unlock_keystore(&ks, "wrong-pass").is_err());

        // Right password unlocks & matches restored wallet
        let sk1 = unlock_keystore(&ks, "super-secret-pass").unwrap();
        let ks2 = restore_wallet(&words, "other-pass").unwrap();
        assert_eq!(ks.address, ks2.address);
        let sk2 = unlock_keystore(&ks2, "other-pass").unwrap();
        assert_eq!(sk1.to_bytes(), sk2.to_bytes());

        // Sign and verify transaction
        let tx = build_signed_tx(
            &sk1,
            0,
            10_000,
            TxPayload::Transfer {
                to: ks.address.clone(),
                amount_mol: 1_000_000,
            },
        );
        assert!(tx.verify_signature().is_ok());
    }
}

pub fn build_signed_tx_for_chain(
    chain_id: u32,
    sk: &SigningKey,
    nonce: u64,
    fee_mol: u64,
    payload: TxPayload,
) -> Transaction {
    let mut tx = build_signed_tx(sk, nonce, fee_mol, payload);
    tx.chain_id = chain_id;
    let sig = sk.sign(&tx.signing_bytes());
    tx.signature_hex = hex::encode(sig.to_bytes());
    tx
}

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use keyring::{Entry, Error as KeyringError};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

const SERVICE_NAME: &str = "ProjectParadigm.RoFarm";
const KEY_USER: &str = "vault_master_key";

#[derive(Serialize, Deserialize, Clone)]
pub struct SecretAccount {
    pub id: u64,
    pub username: String,
    pub password: String,
    pub cookie: String,
}

fn vault_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("vault.enc"))
}

fn get_existing_key() -> Result<Option<[u8; 32]>, String> {
    let entry = Entry::new(SERVICE_NAME, KEY_USER).map_err(|e| e.to_string())?;
    match entry.get_password() {
        Ok(b64) => {
            let bytes = B64.decode(b64).map_err(|e| e.to_string())?;
            if bytes.len() != 32 {
                return Err("Stored vault key has invalid length".to_string());
            }
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            Ok(Some(key))
        }
        Err(KeyringError::NoEntry) => Ok(None),
        Err(e) => Err(format!("Failed to read vault key from Credential Manager: {}", e)),
    }
}

fn get_or_create_key() -> Result<[u8; 32], String> {
    if let Some(key) = get_existing_key()? {
        return Ok(key);
    }

    let entry = Entry::new(SERVICE_NAME, KEY_USER).map_err(|e| e.to_string())?;
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    entry
        .set_password(&B64.encode(key))
        .map_err(|e| format!("Failed to save vault key to Credential Manager: {}", e))?;
    Ok(key)
}

pub fn load_vault(app: &AppHandle) -> Result<HashMap<u64, SecretAccount>, String> {
    let path = vault_path(app)?;
    if !path.exists() {
        return Ok(HashMap::new());
    }

    let raw = std::fs::read(&path).map_err(|e| e.to_string())?;
    if raw.len() < 12 {
        let _ = std::fs::remove_file(&path);
        return Ok(HashMap::new());
    }

    let Some(key) = get_existing_key()? else {
        return Err("Vault key missing from Windows Credential Manager. Delete vault.enc and re-add your accounts.".to_string());
    };

    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let nonce = Nonce::from_slice(&raw[..12]);
    let plaintext = cipher
        .decrypt(nonce, &raw[12..])
        .map_err(|_| "Failed to decrypt vault (key mismatch or corrupted vault.enc)".to_string())?;

    let map: HashMap<u64, SecretAccount> =
        serde_json::from_slice(&plaintext).map_err(|e| e.to_string())?;
    Ok(map)
}

pub fn save_vault(app: &AppHandle, map: &HashMap<u64, SecretAccount>) -> Result<(), String> {
    let path = vault_path(app)?;
    let key = get_or_create_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;

    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let plaintext = serde_json::to_vec(map).map_err(|e| e.to_string())?;
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_ref())
        .map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);

    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(())
}

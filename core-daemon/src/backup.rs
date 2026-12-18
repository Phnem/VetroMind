#![allow(dead_code)]
use serde::{Deserialize, Serialize};

/// Схема манифеста локального контейнера `.vetrobackup` (ZIP64, док. 04, раздел 8).
/// Чаты, настройки и вложения НЕ шифруются паролем; шифруется только секция `secrets.enc`
/// (AES-256-GCM + Argon2id, соль и nonce сохраняются в манифесте).
/// Закрытые ключи QR-сопряжения и веса моделей по умолчанию НЕ включаются.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupManifest {
    pub format_version: u32,
    pub app_version: String,
    pub created_at_ms: i64,
    pub includes_chats: bool,
    pub includes_settings: bool,
    pub includes_attachments: bool,
    pub includes_encrypted_secrets: bool,
    pub excludes_model_weights: bool,
    pub excludes_pairing_private_keys: bool,
    pub secrets_kdf: Option<SecretsEncryptionParams>,
    pub checksums_sha256: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretsEncryptionParams {
    pub cipher: String,       // "AES-256-GCM"
    pub kdf: String,          // "Argon2id"
    pub salt_b64: String,
    pub nonce_b64: String,
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

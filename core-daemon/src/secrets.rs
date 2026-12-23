use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::RwLock;

const SERVICE_NAME: &str = "ai.vetro.hostd";

/// Имена секретов, разрешённых к хранению в системном защищённом хранилище ОС (док. 04, раздел 4).
/// Секреты никогда не записываются в SQLite, конфиги или логи.
pub const ALLOWED_SECRET_KEYS: &[&str] = &[
    "hf_access_token",
    "vast_api_key",
    "runpod_api_key",
    "gcp_tpu_token",
    "colab_oauth_token",
    "colab_refresh_token",
    "colab_client_id",
    "colab_client_secret",
    "relay_auth_token",
    "cloudflare_api_token",
    "cloudflare_account_id",
    "cloudflare_oauth_client_id",
    "cloudflare_oauth_refresh",
    "iroh_secret_key",
    "relay_e2e_key",
    "trust_host_x25519",
    "mcp_vault_key",
    "agent_api_key",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretStatus {
    pub key: String,
    pub configured: bool,
    pub backend: String,
}

pub trait SecretBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn set_secret(&self, key: &str, value: &str) -> Result<()>;
    fn get_secret(&self, key: &str) -> Result<Option<String>>;
    fn delete_secret(&self, key: &str) -> Result<()>;
}

/// Системное хранилище учётных данных (Windows Credential Manager / macOS Keychain / Linux Secret Service)
pub struct OsKeyringBackend;

impl SecretBackend for OsKeyringBackend {
    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "windows_credential_manager"
        }
        #[cfg(target_os = "macos")]
        {
            "macos_keychain"
        }
        #[cfg(target_os = "linux")]
        {
            "linux_secret_service"
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            "os_keyring"
        }
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, key)?;
        entry.set_password(value)?;
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        let entry = keyring::Entry::new(SERVICE_NAME, key)?;
        match entry.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow!("keyring read failed: {e}")),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(anyhow!("keyring delete failed: {e}")),
        }
    }
}

/// Безопасный fallback в памяти (для headless-тестов и сред без доступного Secret Service).
/// Данные никогда не пишутся на диск в открытом виде.
pub struct MemorySecretBackend {
    map: RwLock<HashMap<String, String>>,
}

impl MemorySecretBackend {
    pub fn new() -> Self {
        Self {
            map: RwLock::new(HashMap::new()),
        }
    }
}

impl SecretBackend for MemorySecretBackend {
    fn backend_name(&self) -> &'static str {
        "ephemeral_memory"
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        self.map
            .write()
            .unwrap()
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        Ok(self.map.read().unwrap().get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        self.map.write().unwrap().remove(key);
        Ok(())
    }
}

pub struct SecretStore {
    primary: Box<dyn SecretBackend>,
    fallback: MemorySecretBackend,
}

impl SecretStore {
    pub fn os_default() -> Self {
        // Test and CI runs must not touch the real keychain that a running host shares: set VETRO_SECRET_BACKEND=memory.
        if std::env::var("VETRO_SECRET_BACKEND").is_ok_and(|v| v == "memory") {
            return Self::in_memory();
        }
        Self {
            primary: Box::new(OsKeyringBackend),
            fallback: MemorySecretBackend::new(),
        }
    }

    #[allow(dead_code)]
    pub fn in_memory() -> Self {
        Self {
            primary: Box::new(MemorySecretBackend::new()),
            fallback: MemorySecretBackend::new(),
        }
    }

    fn validate_key(key: &str) -> Result<()> {
        if !ALLOWED_SECRET_KEYS.contains(&key) {
            return Err(anyhow!("unsupported secret key: {key}"));
        }
        Ok(())
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        Self::validate_key(key)?;
        if value.trim().is_empty() {
            return self.delete(key);
        }
        if let Err(err) = self.primary.set_secret(key, value.trim()) {
            if matches!(
                key,
                "vast_api_key" | "runpod_api_key" | "colab_oauth_token" | "colab_refresh_token"
            ) {
                return Err(anyhow!(
                    "Системное хранилище ключей недоступно. Аренда отключена."
                ));
            }
            tracing::warn!(
                key = key,
                "OS secret vault unavailable ({err}); keeping secret in ephemeral memory only"
            );
            self.fallback.set_secret(key, value.trim())?;
        }
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<String> {
        if Self::validate_key(key).is_err() {
            return None;
        }
        if let Ok(Some(val)) = self.primary.get_secret(key) {
            return Some(val);
        }
        self.fallback.get_secret(key).ok().flatten()
    }

    pub fn delete(&self, key: &str) -> Result<()> {
        Self::validate_key(key)?;
        self.primary.delete_secret(key)?;
        let _ = self.fallback.delete_secret(key);
        Ok(())
    }

    pub fn statuses(&self) -> Vec<SecretStatus> {
        ALLOWED_SECRET_KEYS
            .iter()
            .map(|&k| {
                let in_primary = self.primary.get_secret(k).ok().flatten().is_some();
                let in_fallback = self.fallback.get_secret(k).ok().flatten().is_some();
                SecretStatus {
                    key: k.to_string(),
                    configured: in_primary || in_fallback,
                    backend: if in_primary {
                        self.primary.backend_name().to_string()
                    } else if in_fallback {
                        self.fallback.backend_name().to_string()
                    } else {
                        self.primary.backend_name().to_string()
                    },
                }
            })
            .collect()
    }
}

// Account keys have no generic REST name and must survive a host restart.
// Never fall back to the temporary store for a persisted source.
impl SecretStore {
    pub(crate) fn provider_key(&self, id: uuid::Uuid) -> Result<Option<String>> {
        self.primary.get_secret(&format!("provider-{id}"))
            .map_err(|_| anyhow!("Не удалось прочитать системное хранилище"))
    }

    pub(crate) fn save_provider_key(&self, id: uuid::Uuid, key: &str) -> Result<()> {
        self.primary.set_secret(&format!("provider-{id}"), key)
            .map_err(|_| anyhow!("Системное хранилище недоступно. Ключ не сохранён"))
    }

    pub(crate) fn delete_provider_key(&self, id: uuid::Uuid) -> Result<()> {
        self.primary.delete_secret(&format!("provider-{id}"))
            .map_err(|_| anyhow!("Не удалось удалить ключ из системного хранилища"))
    }

    pub(crate) fn save_trust_secret(&self, alias: &str, value: &str) -> Result<()> {
        self.primary.set_secret(alias, value)
            .map_err(|_| anyhow!("Системное хранилище недоступно. Секрет не сохранён"))
    }

    pub(crate) fn get_trust_secret(&self, alias: &str) -> Result<Option<String>> {
        self.primary.get_secret(alias)
            .map_err(|_| anyhow!("Не удалось прочитать секрет из системного хранилища"))
    }
}

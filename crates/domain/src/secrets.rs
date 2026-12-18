//! Secret storage port (P1.6). The real store is the platform keychain (deferred to Phase 9);
//! tests and development use `InMemorySecretStore`. Secret values never appear in `Debug` output.

/// The secrets MyMediaScanner keeps in secure storage. Non-secret values (Postgres host, TMDB
/// account ID and so on) are ordinary settings in the Rust app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    Tmdb,
    Discogs,
    UpcItemDb,
    GoogleBooks,
    Tvdb,
    Fanart,
    TwitchClientId,
    TwitchClientSecret,
    PostgresPassword,
    TmdbSessionId,
}

impl SecretKey {
    pub const ALL: [SecretKey; 10] = [
        SecretKey::Tmdb,
        SecretKey::Discogs,
        SecretKey::UpcItemDb,
        SecretKey::GoogleBooks,
        SecretKey::Tvdb,
        SecretKey::Fanart,
        SecretKey::TwitchClientId,
        SecretKey::TwitchClientSecret,
        SecretKey::PostgresPassword,
        SecretKey::TmdbSessionId,
    ];
    /// MyMediaScanner's key name.
    pub fn flutter_key(self) -> &'static str {
        match self {
            SecretKey::Tmdb => "api_key_tmdb",
            SecretKey::Discogs => "api_key_discogs",
            SecretKey::UpcItemDb => "api_key_upcitemdb",
            SecretKey::GoogleBooks => "api_key_google_books",
            SecretKey::Tvdb => "api_key_tvdb",
            SecretKey::Fanart => "api_key_fanart",
            SecretKey::TwitchClientId => "api_key_twitch_client_id",
            SecretKey::TwitchClientSecret => "api_key_twitch_client_secret",
            SecretKey::PostgresPassword => "pg_password",
            SecretKey::TmdbSessionId => "tmdb.session_id",
        }
    }
}

/// A secret value. `Debug` is redacted and there is no `Display`, so it can't reach a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }
    /// The value, for the one place that needs it (an HTTP header, a connection string).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(redacted)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretError(pub String);

pub trait SecretStore: Send + Sync {
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, SecretError>;
    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), SecretError>;
    fn delete(&self, key: SecretKey) -> Result<(), SecretError>;
}

/// Saves as MyMediaScanner's settings screens do: an empty (or blank) value deletes the key.
pub fn save_secret(
    store: &dyn SecretStore,
    key: SecretKey,
    value: &str,
) -> Result<(), SecretError> {
    let value = value.trim();
    if value.is_empty() {
        store.delete(key)
    } else {
        store.set(key, &Secret::new(value))
    }
}

#[derive(Default)]
pub struct InMemorySecretStore {
    values: std::sync::Mutex<std::collections::HashMap<SecretKey, Secret>>,
}

impl SecretStore for InMemorySecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, SecretError> {
        Ok(self.lock()?.get(&key).cloned())
    }
    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), SecretError> {
        self.lock()?.insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        self.lock()?.remove(&key);
        Ok(())
    }
}

impl InMemorySecretStore {
    fn lock(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, std::collections::HashMap<SecretKey, Secret>>, SecretError>
    {
        self.values
            .lock()
            .map_err(|_| SecretError("the secret store's lock was poisoned".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_use_mymediascanners_names() {
        let names: Vec<&str> = SecretKey::ALL.iter().map(|k| k.flutter_key()).collect();
        assert_eq!(
            names,
            [
                "api_key_tmdb",
                "api_key_discogs",
                "api_key_upcitemdb",
                "api_key_google_books",
                "api_key_tvdb",
                "api_key_fanart",
                "api_key_twitch_client_id",
                "api_key_twitch_client_secret",
                "pg_password",
                "tmdb.session_id"
            ]
        );
    }

    #[test]
    fn saving_stores_and_an_empty_value_deletes() {
        let store = InMemorySecretStore::default();
        save_secret(&store, SecretKey::Tmdb, "abc123").unwrap();
        assert_eq!(
            store.get(SecretKey::Tmdb).unwrap().unwrap().expose(),
            "abc123"
        );
        assert_eq!(store.get(SecretKey::Discogs).unwrap(), None);
        save_secret(&store, SecretKey::Tmdb, "  ").unwrap();
        assert_eq!(store.get(SecretKey::Tmdb).unwrap(), None);
    }

    #[test]
    fn secrets_never_print() {
        let s = Secret::new("hunter2");
        assert!(!format!("{s:?}").contains("hunter2"));
        assert!(!format!("{:?}", Some(s)).contains("hunter2"));
    }
}

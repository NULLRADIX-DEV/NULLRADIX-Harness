//! Sealing of provider secrets with XChaCha20-Poly1305 under a data key kept outside the database.

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::{AeadInOut, Key, KeyInit, XChaCha20Poly1305, XNonce};
use nullradix_domain::{Account, AccountKind, Id, RemoteChannel};
use strum::IntoStaticStr;
use zeroize::Zeroizing;

use super::{SecretStore, SecretValue, UNKNOWN_BACKEND};
use crate::AppError;

/// Bytes of the data key.
pub const KEY_LEN: usize = 32;
/// Bytes of the random nonce stored with every sealed secret.
pub const NONCE_LEN: usize = 24;
/// Bytes of the vault identifier.
pub const VAULT_ID_LEN: usize = 16;
/// Longest secret the vault seals; the table caps the ciphertext at this plus the tag.
pub const MAX_PLAINTEXT_LEN: usize = 8192;

/// Bytes of the authentication tag the ciphertext carries after the plaintext.
pub const TAG_LEN: usize = 16;
const AAD_LABEL: &[u8] = b"nullradix.secret.v1";
const CHANNEL_AAD_LABEL: &[u8] = b"nullradix.channel-secret.v1";
const CANARY: &[u8] = b"canary";
const CANARY_AAD_LABEL: &[u8] = b"nullradix.canary.v1";
const KEY_ENTRY_PREFIX: &str = "data-key/";

/// Failure of sealing or opening; the text never carries key or secret bytes.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("a secret holds 1 to {MAX_PLAINTEXT_LEN} bytes")]
    PlaintextSize,
    #[error("the secret could not be sealed")]
    Seal,
    #[error("the sealed secret does not authenticate")]
    Unauthentic,
    #[error("the system has no randomness")]
    Randomness(#[source] getrandom::Error),
}

/// Failure of a data key provider; the text never carries key bytes.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("the data key is not in the secret store")]
    Missing,
    #[error("a data key for this vault is already stored")]
    Exists,
    #[error("the stored data key is not valid base64")]
    NotBase64,
    #[error("the stored data key does not have {KEY_LEN} bytes")]
    WrongLength,
    #[error("the secret store failed")]
    Store(#[source] AppError),
}

/// The 32-byte key that seals every secret; zeroized on drop and never shown.
pub struct DataKey(Zeroizing<[u8; KEY_LEN]>);

impl DataKey {
    /// A fresh random key.
    pub fn generate() -> Result<Self, VaultError> {
        let mut bytes = Zeroizing::new([0_u8; KEY_LEN]);
        getrandom::fill(bytes.as_mut_slice()).map_err(VaultError::Randomness)?;
        Ok(Self(bytes))
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self, KeyError> {
        if bytes.len() != KEY_LEN {
            return Err(KeyError::WrongLength);
        }
        let mut key = Zeroizing::new([0_u8; KEY_LEN]);
        key.copy_from_slice(bytes);
        Ok(Self(key))
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(<&Key>::from(&*self.0))
    }
}

impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataKey(..)")
    }
}

/// Names the data key of one database; it is not secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VaultId([u8; VAULT_ID_LEN]);

impl VaultId {
    #[must_use]
    pub const fn new(bytes: [u8; VAULT_ID_LEN]) -> Self {
        Self(bytes)
    }

    pub fn generate() -> Result<Self, VaultError> {
        let mut bytes = [0_u8; VAULT_ID_LEN];
        getrandom::fill(&mut bytes).map_err(VaultError::Randomness)?;
        Ok(Self(bytes))
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; VAULT_ID_LEN] {
        &self.0
    }
}

impl fmt::Display for VaultId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// What a secret is for; the wire name is bound into the sealed secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum SecretPurpose {
    RunToken,
    ApiKey,
    OauthCredentials,
}

impl SecretPurpose {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Version of the data key a secret was sealed with, one or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyVersion(u32);

impl KeyVersion {
    pub const FIRST: Self = Self(1);

    #[must_use]
    pub const fn new(value: u32) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Everything a sealed secret is bound to; opening under any other context fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretContext {
    pub account: Id<Account>,
    pub kind: AccountKind,
    pub purpose: SecretPurpose,
    pub key_version: KeyVersion,
}

impl SecretContext {
    fn associated_data(&self) -> Vec<u8> {
        let kind = self.kind.as_str();
        let purpose = self.purpose.as_str();
        let mut data =
            Vec::with_capacity(AAD_LABEL.len() + 1 + 16 + kind.len() + 1 + purpose.len() + 1 + 4);
        data.extend_from_slice(AAD_LABEL);
        data.push(0);
        data.extend_from_slice(self.account.as_uuid().as_bytes());
        data.extend_from_slice(kind.as_bytes());
        data.push(0);
        data.extend_from_slice(purpose.as_bytes());
        data.push(0);
        data.extend_from_slice(&self.key_version.get().to_be_bytes());
        data
    }
}

/// Everything a sealed channel secret is bound to; opening under any other context fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelSecretContext {
    pub channel: RemoteChannel,
    pub key_version: KeyVersion,
}

impl ChannelSecretContext {
    fn associated_data(self) -> Vec<u8> {
        let channel = self.channel.as_str();
        let mut data = Vec::with_capacity(CHANNEL_AAD_LABEL.len() + 1 + channel.len() + 1 + 4);
        data.extend_from_slice(CHANNEL_AAD_LABEL);
        data.push(0);
        data.extend_from_slice(channel.as_bytes());
        data.push(0);
        data.extend_from_slice(&self.key_version.get().to_be_bytes());
        data
    }
}

/// A secret as stored: the nonce and the ciphertext with its tag.
#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    nonce: [u8; NONCE_LEN],
    ciphertext: Vec<u8>,
}

impl Sealed {
    #[must_use]
    pub const fn new(nonce: [u8; NONCE_LEN], ciphertext: Vec<u8>) -> Self {
        Self { nonce, ciphertext }
    }

    #[must_use]
    pub const fn nonce(&self) -> &[u8; NONCE_LEN] {
        &self.nonce
    }

    #[must_use]
    pub fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }
}

impl fmt::Debug for Sealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sealed")
            .field("nonce_len", &self.nonce.len())
            .field("ciphertext_len", &self.ciphertext.len())
            .finish()
    }
}

/// An opened secret; zeroized on drop and never shown.
pub struct Plaintext(Zeroizing<Vec<u8>>);

impl Plaintext {
    /// Wraps bytes, so they are wiped on drop; for the test doubles of `testing`.
    #[must_use]
    pub(super) fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Plaintext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Plaintext(..)")
    }
}

/// Seals `plaintext` under a fresh random nonce, bound to `context`.
pub fn seal(
    key: &DataKey,
    context: &SecretContext,
    plaintext: &[u8],
) -> Result<Sealed, VaultError> {
    seal_bound(key, &context.associated_data(), plaintext)
}

/// Opens a sealed secret; any other key or context fails.
pub fn open(
    key: &DataKey,
    context: &SecretContext,
    sealed: &Sealed,
) -> Result<Plaintext, VaultError> {
    open_bound(key, &context.associated_data(), sealed)
}

/// Seals a channel secret under a fresh random nonce, bound to `context`.
pub fn seal_channel(
    key: &DataKey,
    context: ChannelSecretContext,
    plaintext: &[u8],
) -> Result<Sealed, VaultError> {
    seal_bound(key, &context.associated_data(), plaintext)
}

/// Opens a sealed channel secret; any other key or context fails.
pub fn open_channel(
    key: &DataKey,
    context: ChannelSecretContext,
    sealed: &Sealed,
) -> Result<Plaintext, VaultError> {
    open_bound(key, &context.associated_data(), sealed)
}

fn seal_bound(key: &DataKey, aad: &[u8], plaintext: &[u8]) -> Result<Sealed, VaultError> {
    if plaintext.is_empty() || plaintext.len() > MAX_PLAINTEXT_LEN {
        return Err(VaultError::PlaintextSize);
    }
    let mut nonce = [0_u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(VaultError::Randomness)?;
    let mut buffer = Zeroizing::new(Vec::with_capacity(plaintext.len() + TAG_LEN));
    buffer.extend_from_slice(plaintext);
    key.cipher()
        .encrypt_in_place(&XNonce::from(nonce), aad, &mut *buffer)
        .map_err(|_| VaultError::Seal)?;
    Ok(Sealed::new(nonce, std::mem::take(&mut *buffer)))
}

fn open_bound(key: &DataKey, aad: &[u8], sealed: &Sealed) -> Result<Plaintext, VaultError> {
    let mut buffer = Zeroizing::new(sealed.ciphertext.clone());
    key.cipher()
        .decrypt_in_place(&XNonce::from(sealed.nonce), aad, &mut *buffer)
        .map_err(|_| VaultError::Unauthentic)?;
    Ok(Plaintext(buffer))
}

fn canary_aad(vault_id: &VaultId) -> Vec<u8> {
    let mut data = Vec::with_capacity(CANARY_AAD_LABEL.len() + 1 + VAULT_ID_LEN);
    data.extend_from_slice(CANARY_AAD_LABEL);
    data.push(0);
    data.extend_from_slice(vault_id.as_bytes());
    data
}

/// Seals the canary a vault row keeps to tell a wrong key from a missing one.
pub fn seal_canary(key: &DataKey, vault_id: &VaultId) -> Result<Sealed, VaultError> {
    seal_bound(key, &canary_aad(vault_id), CANARY)
}

/// Whether `key` opens the canary of `vault_id`.
#[must_use]
pub fn canary_opens(key: &DataKey, vault_id: &VaultId, canary: &Sealed) -> bool {
    open_bound(key, &canary_aad(vault_id), canary).is_ok_and(|opened| opened.expose() == CANARY)
}

/// Keeps the data key of each vault outside the database.
#[async_trait]
pub trait DataKeyProvider: Send + Sync {
    /// The key of `vault_id`; a key that is not there is `KeyError::Missing`, never a new key.
    async fn load(&self, vault_id: &VaultId) -> Result<DataKey, KeyError>;
    /// Stores the key of a fresh vault id, not atomically: an existing key is `KeyError::Exists`.
    async fn create(&self, vault_id: &VaultId, key: &DataKey) -> Result<(), KeyError>;
    /// Removes the key of `vault_id`; a missing one is no error.
    async fn delete(&self, vault_id: &VaultId) -> Result<(), KeyError>;
    /// Name of the place the keys are kept in, for people to read.
    fn backend(&self) -> &'static str {
        UNKNOWN_BACKEND
    }
}

/// Data keys in the platform secret store, one entry per vault.
pub struct SecretStoreKeys {
    store: Arc<dyn SecretStore>,
}

impl SecretStoreKeys {
    #[must_use]
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self { store }
    }

    fn entry(vault_id: &VaultId) -> String {
        format!("{KEY_ENTRY_PREFIX}{vault_id}")
    }
}

#[async_trait]
impl DataKeyProvider for SecretStoreKeys {
    async fn load(&self, vault_id: &VaultId) -> Result<DataKey, KeyError> {
        let stored = self
            .store
            .get(&Self::entry(vault_id))
            .await
            .map_err(KeyError::Store)?
            .ok_or(KeyError::Missing)?;
        let bytes = Zeroizing::new(
            STANDARD
                .decode(stored.expose())
                .map_err(|_| KeyError::NotBase64)?,
        );
        DataKey::from_slice(&bytes)
    }

    async fn create(&self, vault_id: &VaultId, key: &DataKey) -> Result<(), KeyError> {
        let entry = Self::entry(vault_id);
        if self
            .store
            .get(&entry)
            .await
            .map_err(KeyError::Store)?
            .is_some()
        {
            return Err(KeyError::Exists);
        }
        let value = SecretValue::new(STANDARD.encode(key.0.as_slice()));
        self.store
            .put(&entry, &value)
            .await
            .map_err(KeyError::Store)
    }

    async fn delete(&self, vault_id: &VaultId) -> Result<(), KeyError> {
        self.store
            .delete(&Self::entry(vault_id))
            .await
            .map_err(KeyError::Store)
    }

    fn backend(&self) -> &'static str {
        self.store.backend()
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::secrets::MemorySecretStore;
    use crate::secrets::testing::{FailingSecretStore, ForgetfulStore};

    const TOKEN: &[u8] = b"sk-ant-oat01-plain-token";

    fn key(byte: u8) -> DataKey {
        DataKey::from_slice(&[byte; KEY_LEN]).unwrap()
    }

    fn context() -> SecretContext {
        SecretContext {
            account: Id::from_uuid(Uuid::from_u128(1)),
            kind: AccountKind::Claude,
            purpose: SecretPurpose::RunToken,
            key_version: KeyVersion::FIRST,
        }
    }

    fn sealed() -> Sealed {
        seal(&key(1), &context(), TOKEN).unwrap()
    }

    fn keys_over(store: Arc<dyn SecretStore>) -> SecretStoreKeys {
        SecretStoreKeys::new(store)
    }

    #[test]
    fn a_sealed_secret_opens_to_the_same_bytes() {
        let opened = open(&key(1), &context(), &sealed()).unwrap();
        assert_eq!(opened.expose(), TOKEN);
    }

    #[test]
    fn the_ciphertext_hides_the_secret_and_carries_the_tag() {
        let sealed = sealed();
        assert_eq!(sealed.ciphertext().len(), TOKEN.len() + TAG_LEN);
        assert!(
            !sealed
                .ciphertext()
                .windows(TOKEN.len())
                .any(|window| window == TOKEN)
        );
    }

    #[test]
    fn a_wrong_key_does_not_open() {
        let result = open(&key(2), &context(), &sealed());
        assert!(matches!(result, Err(VaultError::Unauthentic)));
    }

    #[test]
    fn another_account_does_not_open() {
        let other = SecretContext {
            account: Id::from_uuid(Uuid::from_u128(2)),
            ..context()
        };
        assert!(matches!(
            open(&key(1), &other, &sealed()),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn another_kind_does_not_open() {
        let other = SecretContext {
            kind: AccountKind::Codex,
            ..context()
        };
        assert!(matches!(
            open(&key(1), &other, &sealed()),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn another_purpose_does_not_open() {
        let other = SecretContext {
            purpose: SecretPurpose::ApiKey,
            ..context()
        };
        assert!(matches!(
            open(&key(1), &other, &sealed()),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn another_key_version_does_not_open() {
        let other = SecretContext {
            key_version: KeyVersion::new(2).unwrap(),
            ..context()
        };
        assert!(matches!(
            open(&key(1), &other, &sealed()),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn a_flipped_ciphertext_bit_does_not_open() {
        let sealed = sealed();
        let mut ciphertext = sealed.ciphertext().to_vec();
        ciphertext[0] ^= 1;
        let forged = Sealed::new(*sealed.nonce(), ciphertext);
        assert!(matches!(
            open(&key(1), &context(), &forged),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn a_flipped_tag_bit_does_not_open() {
        let sealed = sealed();
        let mut ciphertext = sealed.ciphertext().to_vec();
        let last = ciphertext.len() - 1;
        ciphertext[last] ^= 0x80;
        let forged = Sealed::new(*sealed.nonce(), ciphertext);
        assert!(matches!(
            open(&key(1), &context(), &forged),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn a_flipped_nonce_bit_does_not_open() {
        let sealed = sealed();
        let mut nonce = *sealed.nonce();
        nonce[NONCE_LEN - 1] ^= 1;
        let forged = Sealed::new(nonce, sealed.ciphertext().to_vec());
        assert!(matches!(
            open(&key(1), &context(), &forged),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn a_truncated_ciphertext_does_not_open() {
        let forged = Sealed::new(*sealed().nonce(), vec![1, 2, 3]);
        assert!(matches!(
            open(&key(1), &context(), &forged),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn two_seals_of_one_secret_differ() {
        let first = sealed();
        let second = sealed();
        assert_ne!(first.nonce(), second.nonce());
        assert_ne!(first.ciphertext(), second.ciphertext());
    }

    #[test]
    fn secrets_are_one_to_the_cap_bytes() {
        let longest = vec![b'a'; MAX_PLAINTEXT_LEN];
        let sealed = seal(&key(1), &context(), &longest).unwrap();
        assert_eq!(
            open(&key(1), &context(), &sealed).unwrap().expose(),
            longest
        );
        let too_long = vec![b'a'; MAX_PLAINTEXT_LEN + 1];
        assert!(matches!(
            seal(&key(1), &context(), &too_long),
            Err(VaultError::PlaintextSize)
        ));
        assert!(matches!(
            seal(&key(1), &context(), b""),
            Err(VaultError::PlaintextSize)
        ));
    }

    #[test]
    fn the_associated_data_layout_is_stable() {
        let context = SecretContext {
            account: Id::from_uuid(Uuid::from_u128(0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10)),
            kind: AccountKind::Openrouter,
            purpose: SecretPurpose::OauthCredentials,
            key_version: KeyVersion::new(0x0A0B_0C0D).unwrap(),
        };
        let mut expected = b"nullradix.secret.v1\0".to_vec();
        expected.extend(1..=16_u8);
        expected.extend_from_slice(b"openrouter\0oauth-credentials\0");
        expected.extend_from_slice(&[0x0a, 0x0b, 0x0c, 0x0d]);
        assert_eq!(context.associated_data(), expected);
    }

    fn channel_context() -> ChannelSecretContext {
        ChannelSecretContext {
            channel: RemoteChannel::Telegram,
            key_version: KeyVersion::FIRST,
        }
    }

    fn channel_sealed() -> Sealed {
        seal_channel(&key(1), channel_context(), TOKEN).unwrap()
    }

    #[test]
    fn a_channel_secret_opens_only_as_its_channel() {
        let opened = open_channel(&key(1), channel_context(), &channel_sealed()).unwrap();
        assert_eq!(opened.expose(), TOKEN);
        let other = ChannelSecretContext {
            channel: RemoteChannel::Discord,
            ..channel_context()
        };
        assert!(matches!(
            open_channel(&key(1), other, &channel_sealed()),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn a_channel_secret_does_not_open_under_another_key_or_version() {
        let version = ChannelSecretContext {
            key_version: KeyVersion::new(2).unwrap(),
            ..channel_context()
        };
        assert!(matches!(
            open_channel(&key(1), version, &channel_sealed()),
            Err(VaultError::Unauthentic)
        ));
        assert!(matches!(
            open_channel(&key(2), channel_context(), &channel_sealed()),
            Err(VaultError::Unauthentic)
        ));
    }

    #[test]
    fn a_channel_secret_does_not_open_under_any_account_context() {
        let sealed = channel_sealed();
        for kind in [
            AccountKind::Claude,
            AccountKind::Codex,
            AccountKind::Openrouter,
        ] {
            for purpose in [
                SecretPurpose::RunToken,
                SecretPurpose::ApiKey,
                SecretPurpose::OauthCredentials,
            ] {
                let account = SecretContext {
                    kind,
                    purpose,
                    ..context()
                };
                assert!(matches!(
                    open(&key(1), &account, &sealed),
                    Err(VaultError::Unauthentic)
                ));
            }
        }
    }

    #[test]
    fn an_account_secret_does_not_open_as_a_channel_secret() {
        for channel in [
            RemoteChannel::Ntfy,
            RemoteChannel::Telegram,
            RemoteChannel::Discord,
        ] {
            let as_channel = ChannelSecretContext {
                channel,
                ..channel_context()
            };
            assert!(matches!(
                open_channel(&key(1), as_channel, &sealed()),
                Err(VaultError::Unauthentic)
            ));
        }
    }

    #[test]
    fn the_channel_associated_data_layout_is_stable() {
        let context = ChannelSecretContext {
            channel: RemoteChannel::Discord,
            key_version: KeyVersion::new(0x0A0B_0C0D).unwrap(),
        };
        let mut expected = b"nullradix.channel-secret.v1\0discord\0".to_vec();
        expected.extend_from_slice(&[0x0a, 0x0b, 0x0c, 0x0d]);
        assert_eq!(context.associated_data(), expected);
    }

    #[test]
    fn channel_secrets_are_one_to_the_cap_bytes() {
        let longest = vec![b'a'; MAX_PLAINTEXT_LEN];
        let sealed = seal_channel(&key(1), channel_context(), &longest).unwrap();
        assert_eq!(
            open_channel(&key(1), channel_context(), &sealed)
                .unwrap()
                .expose(),
            longest
        );
        for bad in [vec![], vec![b'a'; MAX_PLAINTEXT_LEN + 1]] {
            assert!(matches!(
                seal_channel(&key(1), channel_context(), &bad),
                Err(VaultError::PlaintextSize)
            ));
        }
    }

    #[test]
    fn kinds_and_purposes_use_their_kebab_case_names() {
        let names: Vec<&'static str> = [
            AccountKind::Claude.as_str(),
            AccountKind::Codex.as_str(),
            AccountKind::Openrouter.as_str(),
            SecretPurpose::RunToken.as_str(),
            SecretPurpose::ApiKey.as_str(),
            SecretPurpose::OauthCredentials.as_str(),
        ]
        .to_vec();
        assert_eq!(
            names,
            [
                "claude",
                "codex",
                "openrouter",
                "run-token",
                "api-key",
                "oauth-credentials"
            ]
        );
    }

    #[test]
    fn key_versions_start_at_one() {
        assert!(KeyVersion::new(0).is_none());
        assert_eq!(KeyVersion::new(7).unwrap().get(), 7);
        assert_eq!(KeyVersion::FIRST.get(), 1);
    }

    #[test]
    fn secret_holders_never_show_their_bytes() {
        let key = key(0xAB);
        let rendered = format!("{key:?}");
        assert_eq!(rendered, "DataKey(..)");
        let opened = open(&key, &context(), &seal(&key, &context(), TOKEN).unwrap()).unwrap();
        assert_eq!(format!("{opened:?}"), "Plaintext(..)");
    }

    #[test]
    fn generated_keys_and_vault_ids_differ() {
        let first = DataKey::generate().unwrap();
        let second = DataKey::generate().unwrap();
        let sealed = seal(&first, &context(), TOKEN).unwrap();
        assert!(open(&second, &context(), &sealed).is_err());
        assert_ne!(VaultId::generate().unwrap(), VaultId::generate().unwrap());
    }

    #[test]
    fn a_key_has_exactly_the_key_length() {
        assert!(matches!(
            DataKey::from_slice(&[0; KEY_LEN - 1]),
            Err(KeyError::WrongLength)
        ));
        assert!(matches!(
            DataKey::from_slice(&[0; KEY_LEN + 1]),
            Err(KeyError::WrongLength)
        ));
    }

    #[test]
    fn a_vault_id_shows_as_lowercase_hex() {
        let id = VaultId::new([
            0x00, 0x1f, 0xa0, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 255,
        ]);
        assert_eq!(id.to_string(), "001fa0030405060708090a0b0c0d0eff");
    }

    #[tokio::test]
    async fn a_stored_key_loads_and_opens_what_it_sealed() {
        let store = Arc::new(MemorySecretStore::new());
        let keys = keys_over(store.clone());
        let vault_id = VaultId::new([9; VAULT_ID_LEN]);
        let original = key(5);
        keys.create(&vault_id, &original).await.unwrap();
        let loaded = keys.load(&vault_id).await.unwrap();
        let sealed = seal(&original, &context(), TOKEN).unwrap();
        assert_eq!(open(&loaded, &context(), &sealed).unwrap().expose(), TOKEN);
        assert_eq!(store.keys(), vec![format!("data-key/{}", "09".repeat(16))]);
    }

    #[tokio::test]
    async fn the_key_is_stored_as_base64_of_its_bytes() {
        let store = Arc::new(MemorySecretStore::new());
        let keys = keys_over(store.clone());
        let vault_id = VaultId::new([9; VAULT_ID_LEN]);
        keys.create(&vault_id, &key(0xFF)).await.unwrap();
        let stored = store
            .get(&SecretStoreKeys::entry(&vault_id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.expose(), STANDARD.encode([0xFF_u8; KEY_LEN]));
    }

    #[tokio::test]
    async fn keys_are_kept_per_vault() {
        let keys = keys_over(Arc::new(MemorySecretStore::new()));
        let first = VaultId::new([1; VAULT_ID_LEN]);
        let second = VaultId::new([2; VAULT_ID_LEN]);
        keys.create(&first, &key(1)).await.unwrap();
        assert!(matches!(keys.load(&second).await, Err(KeyError::Missing)));
    }

    #[tokio::test]
    async fn a_missing_key_is_reported_and_no_key_is_made() {
        let store = Arc::new(MemorySecretStore::new());
        let keys = keys_over(store.clone());
        let result = keys.load(&VaultId::new([3; VAULT_ID_LEN])).await;
        assert!(matches!(result, Err(KeyError::Missing)));
        assert_eq!(store.keys(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_key_the_store_forgot_is_missing() {
        let keys = keys_over(Arc::new(ForgetfulStore));
        let vault_id = VaultId::new([4; VAULT_ID_LEN]);
        keys.create(&vault_id, &key(1)).await.unwrap();
        assert!(matches!(keys.load(&vault_id).await, Err(KeyError::Missing)));
    }

    #[tokio::test]
    async fn a_stored_value_that_is_not_base64_is_a_typed_error() {
        let store = Arc::new(MemorySecretStore::new());
        let vault_id = VaultId::new([5; VAULT_ID_LEN]);
        let garbage = "AAAA~AAA";
        store
            .put(
                &SecretStoreKeys::entry(&vault_id),
                &SecretValue::new(garbage),
            )
            .await
            .unwrap();
        let error = keys_over(store).load(&vault_id).await.unwrap_err();
        assert!(matches!(error, KeyError::NotBase64));
        // a wrapped decode error would name the offending symbol, `~` = 126
        assert!(!error.to_string().contains("126"));
        assert!(!format!("{error:?}").contains("126"));
    }

    #[tokio::test]
    async fn a_stored_value_of_the_wrong_length_is_a_typed_error() {
        let store = Arc::new(MemorySecretStore::new());
        let vault_id = VaultId::new([6; VAULT_ID_LEN]);
        let keys = keys_over(store.clone());
        for length in [KEY_LEN - 1, KEY_LEN + 1] {
            let value = SecretValue::new(STANDARD.encode(vec![7_u8; length]));
            store
                .put(&SecretStoreKeys::entry(&vault_id), &value)
                .await
                .unwrap();
            assert!(matches!(
                keys.load(&vault_id).await,
                Err(KeyError::WrongLength)
            ));
        }
    }

    #[tokio::test]
    async fn a_failing_secret_store_is_a_store_error_on_load_and_create() {
        let keys = keys_over(Arc::new(FailingSecretStore));
        let vault_id = VaultId::new([8; VAULT_ID_LEN]);
        let loaded = keys.load(&vault_id).await.unwrap_err();
        let created = keys.create(&vault_id, &key(1)).await.unwrap_err();
        for error in [loaded, created] {
            assert!(
                matches!(&error, KeyError::Store(inner) if inner.code() == "secret-store-failed")
            );
        }
    }

    #[test]
    fn a_canary_opens_only_under_its_key_and_vault() {
        let vault_id = VaultId::new([1; VAULT_ID_LEN]);
        let canary = seal_canary(&key(1), &vault_id).unwrap();
        assert_eq!(canary.ciphertext().len(), CANARY.len() + TAG_LEN);
        assert!(canary_opens(&key(1), &vault_id, &canary));
        assert!(!canary_opens(&key(2), &vault_id, &canary));
        assert!(!canary_opens(
            &key(1),
            &VaultId::new([2; VAULT_ID_LEN]),
            &canary
        ));
    }

    #[test]
    fn the_canary_aad_layout_is_stable() {
        let vault_id = VaultId::new([0xAB; VAULT_ID_LEN]);
        let mut expected = b"nullradix.canary.v1\0".to_vec();
        expected.extend_from_slice(&[0xAB; VAULT_ID_LEN]);
        assert_eq!(canary_aad(&vault_id), expected);
        let canary = seal_canary(&key(1), &vault_id).unwrap();
        let opened = open_bound(&key(1), &expected, &canary).unwrap();
        assert_eq!(opened.expose(), b"canary");
    }

    #[test]
    fn a_canary_is_not_bound_to_the_bare_vault_id() {
        let vault_id = VaultId::new([1; VAULT_ID_LEN]);
        let canary = seal_canary(&key(1), &vault_id).unwrap();
        assert!(open_bound(&key(1), vault_id.as_bytes(), &canary).is_err());
    }

    #[test]
    fn a_secret_sealed_under_the_vault_id_is_not_a_canary() {
        let vault_id = VaultId::new([1; VAULT_ID_LEN]);
        let other = seal_bound(&key(1), &canary_aad(&vault_id), b"not the canary").unwrap();
        assert!(!canary_opens(&key(1), &vault_id, &other));
    }

    #[tokio::test]
    async fn a_key_is_deleted_and_deleting_it_twice_is_fine() {
        let store = Arc::new(MemorySecretStore::new());
        let keys = keys_over(store.clone());
        let vault_id = VaultId::new([9; VAULT_ID_LEN]);
        keys.create(&vault_id, &key(1)).await.unwrap();
        keys.delete(&vault_id).await.unwrap();
        keys.delete(&vault_id).await.unwrap();
        assert_eq!(store.keys(), Vec::<String>::new());
        assert!(matches!(keys.load(&vault_id).await, Err(KeyError::Missing)));
    }

    #[tokio::test]
    async fn an_existing_key_is_never_overwritten() {
        let keys = keys_over(Arc::new(MemorySecretStore::new()));
        let vault_id = VaultId::new([7; VAULT_ID_LEN]);
        keys.create(&vault_id, &key(1)).await.unwrap();
        let result = keys.create(&vault_id, &key(2)).await;
        assert!(matches!(result, Err(KeyError::Exists)));
        let loaded = keys.load(&vault_id).await.unwrap();
        assert_eq!(
            open(&loaded, &context(), &sealed()).unwrap().expose(),
            TOKEN
        );
    }

    #[test]
    fn a_sealed_secret_shows_only_lengths_in_debug_output() {
        let rendered = format!("{:?}", sealed());
        assert_eq!(
            rendered,
            format!(
                "Sealed {{ nonce_len: {NONCE_LEN}, ciphertext_len: {} }}",
                TOKEN.len() + TAG_LEN
            )
        );
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    // draft-irtf-cfrg-xchacha-03, appendix A.3.1
    #[test]
    fn the_cipher_matches_the_xchacha_draft_vector() {
        let plaintext = hex_bytes(concat!(
            "4c616469657320616e642047656e746c656d656e206f662074686520636c6173",
            "73206f66202739393a204966204920636f756c64206f6666657220796f75206f",
            "6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73",
            "637265656e20776f756c642062652069742e",
        ));
        let aad = hex_bytes("50515253c0c1c2c3c4c5c6c7");
        let key = DataKey::from_slice(&hex_bytes(
            "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f",
        ))
        .unwrap();
        let nonce = XNonce::try_from(
            hex_bytes("404142434445464748494a4b4c4d4e4f5051525354555657").as_slice(),
        )
        .unwrap();
        let expected = hex_bytes(concat!(
            "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb",
            "731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452",
            "2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9",
            "21f9664c97637da9768812f615c68b13b52e",
            "c0875924c1c7987947deafd8780acf49",
        ));
        let mut buffer = plaintext.clone();
        key.cipher()
            .encrypt_in_place(&nonce, &aad, &mut buffer)
            .unwrap();
        assert_eq!(buffer, expected);
        key.cipher()
            .decrypt_in_place(&nonce, &aad, &mut buffer)
            .unwrap();
        assert_eq!(buffer, plaintext);
    }

    #[test]
    fn a_secret_sealed_by_this_format_still_opens() {
        let nonce: [u8; NONCE_LEN] = STANDARD
            .decode("dBdp4Ni+Nu571ZYNC2Hwo9REolG9Y23l")
            .unwrap()
            .try_into()
            .unwrap();
        let ciphertext = STANDARD
            .decode("npQockfymTDZCyipg25cIG2VyBCqPChwWeH72ujMXofMaWfG3IZcOg==")
            .unwrap();
        let stored = Sealed::new(nonce, ciphertext);
        assert_eq!(open(&key(1), &context(), &stored).unwrap().expose(), TOKEN);
    }
}

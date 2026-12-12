//! Envelope encryption for stored credentials.
//!
//! Each value is encrypted with its own random data key, and the data key is encrypted with a
//! master key from the [`Keyring`]. Both layers are bound to the [`Context`] the value was
//! stored under, so a row copied to another organization, connection, name or version does not
//! open.
//!
//! The master keys come from a file today. A key management service can replace the wrapping
//! step without changing what is stored.

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use uuid::Uuid;
use zeroize::Zeroizing;

const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 24;
const MAX_KEY_ID: usize = 64;

type Key = Zeroizing<[u8; KEY_BYTES]>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("the key file holds no key")]
    Empty,
    #[error("line {0} of the key file is not `id:base64` of 32 bytes")]
    Malformed(usize),
    #[error("the key file repeats a key id")]
    Duplicate,
    #[error("a key id is 1 to 64 letters, digits, hyphens or underscores")]
    BadId,
    #[error("no random bytes are available")]
    Random,
}

/// Deliberately one case: why a value does not open says nothing useful to a caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    #[error("the value could not be encrypted")]
    Seal,
    #[error("the value could not be decrypted")]
    Open,
}

/// Where a value belongs.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub organization: Uuid,
    /// The record that holds the secret, for example a connection.
    pub owner: Uuid,
    pub name: &'a str,
    pub version: i32,
}

impl Context<'_> {
    /// Unambiguous because every part but the last has a fixed length.
    fn associated_data(&self) -> Vec<u8> {
        let mut data = b"axtrelia.secret/1".to_vec();
        data.extend_from_slice(self.organization.as_bytes());
        data.extend_from_slice(self.owner.as_bytes());
        data.extend_from_slice(&self.version.to_be_bytes());
        data.extend_from_slice(self.name.as_bytes());
        data
    }
}

/// An encrypted value as it is stored. Nothing in it is secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    /// Which master key wraps the data key.
    pub key_id: String,
    /// Nonce followed by the encrypted data key.
    pub wrapped_key: Vec<u8>,
    /// Nonce followed by the encrypted value.
    pub ciphertext: Vec<u8>,
}

/// The master keys: the current one encrypts, older ones still decrypt. An old key may only
/// be removed once no stored value names it.
pub struct Keyring {
    current: String,
    keys: BTreeMap<String, Key>,
}

impl fmt::Debug for Keyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keyring")
            .field("current", &self.current)
            .field("keys", &self.keys.len())
            .finish()
    }
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

/// Filled in place, so no copy of the key is left behind on the stack.
fn random_key() -> Option<Key> {
    let mut key = Key::default();
    getrandom::fill(key.as_mut_slice()).ok()?;
    Some(key)
}

/// The same rule for reading and writing a line. A `#` would turn it into a comment.
fn is_key_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_KEY_ID
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Keyring {
    /// Reads `id:base64` lines; blank lines and lines starting with `#` are ignored. The first
    /// key is the current one.
    pub fn parse(text: &str) -> Result<Self, KeyError> {
        let mut current = None;
        let mut keys = BTreeMap::new();
        // Some Windows editors start a file with a byte order mark.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let malformed = || KeyError::Malformed(index + 1);
            let (id, encoded) = line.split_once(':').ok_or_else(malformed)?;
            let bytes = Zeroizing::new(STANDARD.decode(encoded).map_err(|_| malformed())?);
            if !is_key_id(id) || bytes.len() != KEY_BYTES {
                return Err(malformed());
            }
            let mut key = Key::default();
            key.copy_from_slice(&bytes);
            if keys.insert(id.to_string(), key).is_some() {
                return Err(KeyError::Duplicate);
            }
            current.get_or_insert_with(|| id.to_string());
        }
        Ok(Self {
            current: current.ok_or(KeyError::Empty)?,
            keys,
        })
    }

    /// A new line for a key file.
    pub fn generate_line(id: &str) -> Result<Zeroizing<String>, KeyError> {
        if !is_key_id(id) {
            return Err(KeyError::BadId);
        }
        let key = random_key().ok_or(KeyError::Random)?;
        let encoded = Zeroizing::new(STANDARD.encode(key.as_slice()));
        Ok(Zeroizing::new(format!("{id}:{}", *encoded)))
    }

    pub fn current_key_id(&self) -> &str {
        &self.current
    }

    pub fn seal(&self, plaintext: &[u8], context: Context<'_>) -> Result<Sealed, CryptoError> {
        let master = self.keys.get(&self.current).ok_or(CryptoError::Seal)?;
        let data_key = random_key().ok_or(CryptoError::Seal)?;
        let aad = context.associated_data();
        Ok(Sealed {
            key_id: self.current.clone(),
            wrapped_key: encrypt(master, data_key.as_slice(), &aad)?,
            ciphertext: encrypt(&data_key, plaintext, &aad)?,
        })
    }

    pub fn open(
        &self,
        sealed: &Sealed,
        context: Context<'_>,
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let master = self.keys.get(&sealed.key_id).ok_or(CryptoError::Open)?;
        let aad = context.associated_data();
        let unwrapped = decrypt(master, &sealed.wrapped_key, &aad)?;
        let data_key: Key = Zeroizing::new(
            unwrapped
                .as_slice()
                .try_into()
                .map_err(|_| CryptoError::Open)?,
        );
        decrypt(&data_key, &sealed.ciphertext, &aad)
    }
}

fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(&chacha20poly1305::Key::from(**key))
}

fn encrypt(key: &Key, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let nonce: [u8; NONCE_BYTES] = random().ok_or(CryptoError::Seal)?;
    let encrypted = cipher(key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CryptoError::Seal)?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&encrypted);
    Ok(out)
}

fn decrypt(key: &Key, data: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let (nonce, encrypted) = data
        .split_at_checked(NONCE_BYTES)
        .ok_or(CryptoError::Open)?;
    let nonce: [u8; NONCE_BYTES] = nonce.try_into().map_err(|_| CryptoError::Open)?;
    cipher(key)
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: encrypted,
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::Open)
}

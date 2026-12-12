//! The runtime's own key pair. It is made on the device the first time the runtime starts and
//! the private half never leaves it: the control plane only ever sees the public key.

use std::path::Path;

use edge_protocol::{KeyError, SigningKey};
use edge_protocol::{decode_signing_key, encode_key, generate_key};

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("the key file cannot be read or written: {0}")]
    Io(#[from] std::io::Error),
    #[error("the key file does not hold a key")]
    Unreadable,
    #[error("a key cannot be made: {0}")]
    Key(#[from] KeyError),
}

/// Reads the key at `path`, or makes one and saves it where only the owner can read it.
pub fn load_or_create(path: &Path) -> Result<SigningKey, IdentityError> {
    match std::fs::read_to_string(path) {
        Ok(text) => decode_signing_key(text.trim()).map_err(|_| IdentityError::Unreadable),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let key = generate_key()?;
            write_private(path, &encode_key(&key.to_bytes()))?;
            Ok(key)
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // `create_new`: a key that exists is never overwritten, even by a race.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())
}

#[cfg(not(unix))]
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(text.as_bytes())
}

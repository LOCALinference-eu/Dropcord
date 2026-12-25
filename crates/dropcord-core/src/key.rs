use std::{
    io::{Error as IoError, ErrorKind, Write},
    path::Path,
};

use iroh::SecretKey;

use crate::{Error, Result, file::create_private_dir};

/// Načte soukromý klíč zařízení. Když soubor neexistuje, vytvoří ho i se složkou.
///
/// Klíč určuje `EndpointId`, tedy identitu zařízení. Je uložený nešifrovaně.
pub fn load_or_create_key(path: &Path) -> Result<SecretKey> {
    read_or_create(path).map_err(|source| Error::Key { path: path.to_owned(), source })
}

fn read_or_create(path: &Path) -> std::io::Result<SecretKey> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
                IoError::new(ErrorKind::InvalidData, "the file is not 32 bytes long")
            })?;
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => create(path),
        Err(err) => Err(err),
    }
}

fn create(path: &Path) -> std::io::Result<SecretKey> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let key = SecretKey::generate();
    options.open(path)?.write_all(&key.to_bytes())?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_created_once_and_then_reused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data").join("host.key");
        let first = load_or_create_key(&path).unwrap();
        assert_eq!(load_or_create_key(&path).unwrap().public(), first.public());
    }

    #[test]
    fn damaged_key_is_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("host.key");
        std::fs::write(&path, b"kratky").unwrap();
        assert!(matches!(load_or_create_key(&path), Err(Error::Key { .. })));
        assert_eq!(std::fs::read(&path).unwrap(), b"kratky");
    }
}

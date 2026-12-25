//! Soubor JSON, který bezpečně mění víc programů najednou, například běžící hostitel
//! a příkaz, který mu právě přidává zařízení.

use std::{
    fs::{File, OpenOptions},
    io::{ErrorKind, Write},
    marker::PhantomData,
    path::{Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};

use crate::{Error, Result};

pub(crate) struct JsonFile<T> {
    path: PathBuf,
    content: PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned> JsonFile<T> {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, content: PhantomData }
    }

    /// `None`, když soubor ještě neexistuje.
    pub(crate) fn load(&self) -> Result<Option<T>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|err| self.error(&err)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(self.error(&err)),
        }
    }

    /// Načte, změní a uloží obsah tak, že se současné změny navzájem nepřepíšou. Když
    /// `change` skončí chybou, soubor zůstane beze změny.
    pub(crate) fn update<R>(&self, change: impl FnOnce(&mut Option<T>) -> Result<R>) -> Result<R> {
        if let Some(dir) = self.path.parent() {
            create_private_dir(dir).map_err(|err| self.error(&err))?;
        }
        let lock = open_private(&self.path.with_extension("lock")).map_err(|e| self.error(&e))?;
        lock.lock().map_err(|err| self.error(&err))?;
        let mut content = self.load()?;
        let result = change(&mut content)?;
        if let Some(content) = content {
            self.replace(&content).map_err(|err| self.error(&err))?;
        }
        Ok(result)
    }

    /// Přejmenování zaručí, že nikdo nepřečte napůl zapsaný soubor.
    fn replace(&self, content: &T) -> std::io::Result<()> {
        let new = self.path.with_extension("new");
        let mut file = open_private(&new)?;
        file.set_len(0)?;
        file.write_all(&serde_json::to_vec_pretty(content)?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(new, &self.path)
    }

    fn error(&self, reason: &dyn std::fmt::Display) -> Error {
        Error::Settings { path: self.path.clone(), reason: reason.to_string() }
    }
}

/// Vytvoří složku, na unixových systémech přístupnou jen vlastníkovi. Existující nemění, mohl
/// ji připravit uživatel a mít v ní i něco jiného.
pub(crate) fn create_private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Otevře soubor, na unixových systémech přístupný jen vlastníkovi. Ve Windows platí
/// oprávnění složky uživatele.
pub(crate) fn open_private(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &tempfile::TempDir) -> JsonFile<Vec<u32>> {
        JsonFile::new(dir.path().join("data").join("cisla.json"))
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_look_into_a_new_folder() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        file(&dir).update(|numbers| Ok(numbers.insert(vec![1]).len())).unwrap();
        assert_eq!(mode(&dir.path().join("data")), 0o700);
        assert_eq!(mode(&dir.path().join("data").join("cisla.json")), 0o600);
        let shared = dir.path().join("sdilena");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&shared).unwrap();
        assert_eq!(mode(&shared), 0o755);
    }

    #[test]
    fn concurrent_changes_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let file = file(&dir);
                scope.spawn(move || {
                    for i in 0..25 {
                        let add = |numbers: &mut Option<Vec<u32>>| {
                            numbers.get_or_insert_default().push(thread * 100 + i);
                            Ok(())
                        };
                        file.update(add).unwrap();
                        file.load().unwrap().unwrap();
                    }
                });
            }
        });
        assert_eq!(file(&dir).load().unwrap().unwrap().len(), 100);
    }

    #[test]
    fn damaged_file_is_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cisla.json");
        std::fs::write(&path, "[1, ").unwrap();
        let file = JsonFile::<Vec<u32>>::new(path.clone());
        assert!(matches!(file.load(), Err(Error::Settings { .. })));
        assert!(file.update(|_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "[1, ");
    }

    #[test]
    fn failed_change_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = file(&dir);
        file.update(|numbers| Ok(numbers.insert(vec![1]).len())).unwrap();
        let failed: Result<()> = file.update(|numbers| {
            *numbers = None;
            Err(Error::NotConfigured)
        });
        assert!(failed.is_err());
        assert_eq!(file.load().unwrap(), Some(vec![1]));
    }
}

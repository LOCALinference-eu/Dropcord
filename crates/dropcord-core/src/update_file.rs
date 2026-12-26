//! Stažení nové verze. Soubory jsou na GitHubu a jejich seznam na našem webu, důvěřuje se ale
//! jen podpisu seznamu. Kdo ovládne web nebo GitHub, tak může aktualizaci jen zdržet.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use iroh::{PublicKey, Signature};
use reqwest::{StatusCode, Url, redirect::Policy};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{
    Error, Result,
    updates::{numbers, web_client},
};

/// Veřejný klíč, kterým podepisujeme seznam souborů. Soukromý je jen u toho, kdo vydává.
const KEY: &str = "6150adebc6a3c91b94299b9d5596333ec7a327cdc4666b740afb499462505930";
const LIST: &str = "https://dropcord.localinference.eu/update.json";
const FILES: &str = "https://github.com/LOCALinference-eu/Dropcord/releases/download";

/// Začátek podepsaného textu, aby stejný klíč nešel použít na nic jiného.
const PURPOSE: &str = "dropcord update 1\n";
const MAX_LIST: usize = 64 << 10;
const MAX_FILE: u64 = 500 << 20;
/// Jak dlouho smí být ticho. Celé stahování omezené není, linka může být pomalá.
const SILENCE: Duration = Duration::from_secs(30);

/// Ověřený soubor nové verze na disku.
#[derive(Debug)]
pub struct DownloadedUpdate {
    pub path: PathBuf,
}

/// Seznam, jak je na webu. Podepsaný je přesně text v `signed`.
#[derive(Deserialize)]
struct SignedList {
    signed: String,
    signature: String,
}

#[derive(Debug, Deserialize)]
struct List {
    version: String,
    files: BTreeMap<String, File>,
}

#[derive(Debug, Deserialize)]
struct File {
    size: u64,
    sha256: String,
}

/// Zda tato verze zná klíč, kterým se aktualizace ověřují.
pub fn can_check_updates() -> bool {
    KEY.parse::<PublicKey>().is_ok()
}

/// Stáhne do složky `dir` soubor `name` verze `version` a ověří ho. `progress` dostává procenta.
/// Složka se předtím vyprázdní.
pub async fn download_update(
    version: &str,
    name: &str,
    dir: &Path,
    progress: impl Fn(u8),
) -> Result<DownloadedUpdate> {
    let source = Source { key: KEY, list: LIST, files: FILES };
    source.download(version, name, dir, progress).await
}

struct Source<'a> {
    key: &'a str,
    list: &'a str,
    files: &'a str,
}

impl Source<'_> {
    async fn download(
        &self,
        version: &str,
        name: &str,
        dir: &Path,
        progress: impl Fn(u8),
    ) -> Result<DownloadedUpdate> {
        let offline = |_| Error::Update("the server did not answer. Try again later");
        let mut list = Vec::new();
        let mut answer = get(self.list).await.map_err(offline)?;
        while let Some(part) = answer.chunk().await.map_err(|err| offline(err.into()))? {
            list.extend_from_slice(&part);
            if list.len() > MAX_LIST {
                return Err(Error::Update("the list of files is too long"));
            }
        }
        let file = verify(&list, self.key, version)?
            .files
            .remove(name)
            .ok_or(Error::Update("there is no file for this system"))?;
        if file.size == 0 || file.size > MAX_FILE {
            return Err(Error::Update("the size of the file is wrong"));
        }

        let disk = |_| Error::Update("the file could not be saved. Is there free space?");
        let _ = std::fs::remove_dir_all(dir);
        crate::file::create_private_dir(dir).map_err(disk)?;
        let path = dir.join(name);
        let mut answer =
            get(&format!("{}/v{version}/{name}", self.files)).await.map_err(offline)?;
        let mut saved = tokio::fs::File::create_new(&path).await.map_err(disk)?;
        let (mut hash, mut size) = (Sha256::new(), 0);
        while let Some(part) = answer.chunk().await.map_err(|err| offline(err.into()))? {
            size += part.len() as u64;
            if size > file.size {
                break;
            }
            hash.update(&part);
            saved.write_all(&part).await.map_err(disk)?;
            progress((size * 100 / file.size) as u8);
        }
        saved.sync_all().await.map_err(disk)?;
        drop(saved);
        let sha256 = data_encoding::HEXLOWER.encode(&hash.finalize());
        if size != file.size || sha256 != file.sha256 {
            let _ = std::fs::remove_file(&path);
            return Err(Error::Update("the file is damaged. Try again later"));
        }
        Ok(DownloadedUpdate { path })
    }
}

/// Seznam souborů, který jsme podepsali my a pro verzi, kterou uživatel potvrdil.
fn verify(list: &[u8], key: &str, version: &str) -> Result<List> {
    let wrong = Error::Update("its signature is not valid");
    let read = || {
        let SignedList { signed, signature } = serde_json::from_slice(list).ok()?;
        let signature = data_encoding::HEXLOWER.decode(signature.as_bytes()).ok()?;
        let signature = Signature::from_bytes(&signature.try_into().ok()?);
        let key: PublicKey = key.parse().ok()?;
        key.verify(format!("{PURPOSE}{signed}").as_bytes(), &signature).ok()?;
        serde_json::from_str::<List>(&signed).ok()
    };
    let list = read().ok_or(wrong)?;
    // Starší podepsaný seznam by vrátil chybu, která je v nové verzi opravená.
    if list.version != version || numbers(version) <= numbers(env!("CARGO_PKG_VERSION")) {
        return Err(Error::Update("the web offers a different version now. Try again later"));
    }
    Ok(list)
}

/// GitHub soubory předává přesměrováním. Na nešifrovanou adresu se nejde.
async fn get(address: &str) -> Result<reqwest::Response, Box<dyn std::error::Error + Send + Sync>> {
    let url = Url::parse(address)?;
    let secure = url.scheme() == "https";
    let redirect = Policy::custom(move |attempt| {
        if attempt.previous().len() > 5 || (secure && attempt.url().scheme() != "https") {
            return attempt.stop();
        }
        attempt.follow()
    });
    let client = web_client(&url, redirect)?.connect_timeout(SILENCE).read_timeout(SILENCE);
    let answer = client.build()?.get(url).send().await?;
    match answer.status() {
        StatusCode::OK => Ok(answer),
        status => Err(status.to_string().into()),
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;

    use super::*;
    use crate::SecretKey;

    const NEXT: &str = "999.0.0";

    fn list(key: &SecretKey, version: &str, content: &[u8]) -> String {
        let sha256 = data_encoding::HEXLOWER.encode(&Sha256::digest(content));
        let file = serde_json::json!({ "size": content.len(), "sha256": sha256 });
        let signed = serde_json::json!({ "version": version, "files": { "a.exe": file } });
        let signed = signed.to_string();
        let signature = key.sign(format!("{PURPOSE}{signed}").as_bytes()).to_bytes();
        let signature = data_encoding::HEXLOWER.encode(&signature);
        serde_json::json!({ "signed": signed, "signature": signature }).to_string()
    }

    /// Místní server, který na každou cestu odpoví zadaným obsahem.
    async fn server(pages: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0; 1024];
                let length = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..length]).into_owned();
                let path = request.split(' ').nth(1).unwrap();
                let page = pages.iter().find(|(known, _)| *known == path);
                let (status, body) = page.map_or(("404 No", &b""[..]), |(_, b)| ("200 OK", b));
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = stream.write_all(&[head.as_bytes(), body].concat()).await;
            }
        });
        address
    }

    async fn download(key: &str, list: String, content: &[u8]) -> Result<Vec<u8>> {
        let pages = vec![("/list", list.into_bytes()), ("/v999.0.0/a.exe", content.to_vec())];
        let address = server(pages).await;
        let dir = tempfile::tempdir().unwrap();
        let source = Source { key, list: &format!("{address}/list"), files: &address };
        let percent = std::cell::Cell::new(0);
        let folder = dir.path().join("update");
        let done = source.download(NEXT, "a.exe", &folder, |now| percent.set(now)).await;
        if done.is_err() {
            assert!(!folder.join("a.exe").exists(), "zůstal neověřený soubor");
        }
        let content = std::fs::read(done?.path).unwrap();
        assert_eq!(percent.get(), 100);
        Ok(content)
    }

    /// S neplatným klíčem by tlačítko **Update now** tiše zmizelo.
    #[test]
    fn our_key_is_valid() {
        assert!(can_check_updates());
    }

    #[tokio::test]
    async fn signed_file_is_downloaded() {
        let (key, content) = (SecretKey::generate(), vec![7; 300_000]);
        let public = key.public().to_string();
        let saved = download(&public, list(&key, NEXT, &content), &content).await.unwrap();
        assert_eq!(saved, content);
        // Jiný obsah, i kratší a delší, než jaký je podepsaný.
        for wrong in [vec![8; 300_000], vec![7; 299_999], vec![7; 300_001]] {
            let list = list(&key, NEXT, &content);
            assert!(download(&public, list, &wrong).await.is_err());
        }
    }

    #[test]
    fn only_our_signature_for_this_version_counts() {
        let key = SecretKey::generate();
        let public = key.public().to_string();
        let good = list(&key, NEXT, b"a");
        assert!(verify(good.as_bytes(), &public, NEXT).is_ok());
        assert!(
            verify(good.as_bytes(), &SecretKey::generate().public().to_string(), NEXT).is_err()
        );
        assert!(verify(good.as_bytes(), "", NEXT).is_err());
        assert!(verify(good.replace("999.0.0", "999.0.1").as_bytes(), &public, "999.0.1").is_err());
        assert!(verify(good.as_bytes(), &public, "999.0.1").is_err());
        assert!(verify(b"<html>", &public, NEXT).is_err());
        // Podepsaná, ale ne novější než tato.
        for old in ["0.0.1", env!("CARGO_PKG_VERSION")] {
            assert!(verify(list(&key, old, b"a").as_bytes(), &public, old).is_err());
        }
    }
}

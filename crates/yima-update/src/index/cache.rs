//! 只存已经验过签名的索引；读缓存时重新验证原始字节。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::fetch::{MAX_INDEX_BYTES, MAX_SIGNATURE_BYTES};
use super::{Index, signature};
use crate::UpdateError;

const MAX_CACHE_BYTES: usize = MAX_INDEX_BYTES + MAX_SIGNATURE_BYTES + 1;
static NONCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn load(path: &Path) -> Result<Index, UpdateError> {
    load_with(path, signature::verify)
}

fn load_with(
    path: &Path,
    verify: impl Fn(&[u8], &str) -> Result<(), UpdateError>,
) -> Result<Index, UpdateError> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take((MAX_CACHE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_CACHE_BYTES {
        return Err(UpdateError::TooLarge(MAX_CACHE_BYTES));
    }
    let split = bytes
        .iter()
        .position(|&byte| byte == b'\n')
        .filter(|&split| split <= MAX_SIGNATURE_BYTES)
        .ok_or(UpdateError::MalformedSignature)?;
    let signature =
        std::str::from_utf8(&bytes[..split]).map_err(|_| UpdateError::MalformedSignature)?;
    let index = &bytes[split + 1..];
    if index.len() > MAX_INDEX_BYTES {
        return Err(UpdateError::TooLarge(MAX_INDEX_BYTES));
    }
    verify(index, signature)?;
    Index::parse(index)
}

pub(crate) fn save(path: &Path, signed: &[u8]) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let (temp, mut file) = loop {
        let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_extension(format!("signed.{}.{}.tmp", std::process::id(), nonce));
        match OpenOptions::new().create_new(true).write(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = file.write_all(signed).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    #[test]
    fn cached_index_must_be_reverified_on_each_read() {
        let folder = std::env::temp_dir().join(format!(
            "yima-update-cache-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("test.index.signed");
        let key = SigningKey::from_bytes(&[19u8; 32]);
        let public = STANDARD.encode(key.verifying_key().to_bytes());
        let content = r#"{"schema_version":1,"releases":[]}"#;
        let sig = STANDARD.encode(key.sign(content.as_bytes()).to_bytes());
        let signed = format!("{sig}\n{content}");
        let verify =
            |bytes: &[u8], sig: &str| signature::verify_with(&[public.as_str()], bytes, sig);
        save(&path, signed.as_bytes()).unwrap();
        assert_eq!(load_with(&path, verify).unwrap().schema_version, 1);
        save(&path, format!("{signed} ").as_bytes()).unwrap();
        assert!(matches!(
            load_with(&path, verify),
            Err(UpdateError::UntrustedSignature)
        ));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }
}

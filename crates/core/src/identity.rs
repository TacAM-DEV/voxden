//! Who the user is: a key pair made on the first start, no account. The server only
//! sees the public half; the connection proves that the client has the private one.

use std::{fs, io::Write, path::Path, sync::Arc};

use anyhow::{Context, Result};
use rcgen::{CertificateParams, DistinguishedName, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use voxden_proto::{uid_of, Uid};

pub struct ClientIdentity {
    uid: Uid,
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
}

impl std::fmt::Debug for ClientIdentity {
    /// Without the key, so it cannot end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ClientIdentity({})", self.uid)
    }
}

impl ClientIdentity {
    pub fn generate() -> Result<Arc<Self>> {
        Self::from_key(KeyPair::generate()?)
    }

    pub fn from_pem(pem: &str) -> Result<Arc<Self>> {
        Self::from_key(KeyPair::from_pem(pem).context("this is not a VoxDen identity")?)
    }

    fn from_key(key: KeyPair) -> Result<Arc<Self>> {
        let mut params = CertificateParams::default();
        params.distinguished_name = DistinguishedName::new();
        let cert = params.self_signed(&key)?.der().clone();
        Ok(Arc::new(Self {
            uid: uid_of(&key.public_key_der()),
            cert,
            key: PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        }))
    }

    /// Never replaces a file it cannot read: all rights of the user hang on it.
    pub fn load_or_create(path: &Path) -> Result<Arc<Self>> {
        if path.exists() {
            let pem = fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?;
            return Self::from_pem(&pem).with_context(|| format!("error in {}", path.display()));
        }
        let key = KeyPair::generate()?;
        write_new(path, key.serialize_pem().as_bytes())
            .with_context(|| format!("cannot write {}", path.display()))?;
        Self::from_key(key)
    }

    /// Uses the identity in `from` from now on. The one used so far is kept next to it.
    pub fn replace(path: &Path, from: &Path) -> Result<Arc<Self>> {
        let pem =
            fs::read_to_string(from).with_context(|| format!("cannot read {}", from.display()))?;
        let identity = Self::from_pem(&pem)?;
        if path.exists() {
            let old = (1..)
                .map(|i| path.with_extension(format!("old{i}.key")))
                .find(|p| !p.exists())
                .expect("there is always a free number");
            fs::rename(path, &old)?;
            if let Err(e) = write_new(path, pem.as_bytes()) {
                let _ = fs::remove_file(path);
                fs::rename(old, path)?;
                return Err(e.into());
            }
        } else {
            write_new(path, pem.as_bytes())?;
        }
        Ok(identity)
    }

    pub fn uid(&self) -> &Uid {
        &self.uid
    }

    pub(crate) fn tls(&self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        (vec![self.cert.clone()], self.key.clone_key())
    }
}

/// Readable only for the user.
fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_and_can_be_replaced() {
        let dir = std::env::temp_dir().join(format!("voxden-identity-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (path, other) = (dir.join("identity.key"), dir.join("other.key"));
        let first = ClientIdentity::load_or_create(&path).unwrap();
        let again = ClientIdentity::load_or_create(&path).unwrap();
        assert_eq!(first.uid(), again.uid());
        assert!(!format!("{first:?}").contains("PRIVATE"));

        let second = ClientIdentity::load_or_create(&other).unwrap();
        assert_ne!(first.uid(), second.uid());
        let used = ClientIdentity::replace(&path, &other).unwrap();
        assert_eq!(used.uid(), second.uid());
        let kept = ClientIdentity::load_or_create(&dir.join("identity.old1.key")).unwrap();
        assert_eq!(kept.uid(), first.uid());

        fs::write(&other, "nonsense").unwrap();
        assert!(ClientIdentity::replace(&path, &other).is_err());
        assert!(ClientIdentity::load_or_create(&other).is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "nonsense");
        let still = ClientIdentity::load_or_create(&path).unwrap();
        assert_eq!(still.uid(), second.uid());
        fs::remove_dir_all(dir).unwrap();
    }
}

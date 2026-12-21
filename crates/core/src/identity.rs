//! Who the user is: a key pair made on the first start, no account. The server only
//! sees the public half; the connection proves that the client has the private one.

use std::{fs, io::Write, num::NonZeroU32, path::Path, sync::Arc};

use anyhow::{Context, Result};
use aws_lc_rs::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN},
    pbkdf2, rand,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rcgen::{CertificateParams, DistinguishedName, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use voxden_proto::{uid_of, Uid};

/// Starts the text form of an identity, so it can be told apart from anything else.
const TEXT_PREFIX: &str = "VOXDEN-IDENTITY-";
const PLAIN: u8 = 1;
const LOCKED: u8 = 2;
const SALT_LEN: usize = 16;
/// Slow on purpose: whoever finds a backup has to guess the password.
const ROUNDS: u32 = 600_000;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum IdentityError {
    #[error("this identity is protected by a password")]
    NeedsPassword,
    #[error("the password is wrong")]
    WrongPassword,
    #[error("this is not a VoxDen identity")]
    Invalid,
}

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

    /// The identity as one line of text, for a password manager or a file. With a password
    /// it is encrypted, so the text alone is worth nothing.
    pub fn to_text(&self, password: Option<&str>) -> Result<String> {
        let der = self.key.secret_der();
        let mut data = Vec::new();
        match password.filter(|p| !p.is_empty()) {
            None => {
                data.push(PLAIN);
                data.extend_from_slice(der);
            }
            Some(password) => {
                let mut salt = [0u8; SALT_LEN];
                let mut nonce = [0u8; NONCE_LEN];
                rand::fill(&mut salt).ok().context("no random numbers")?;
                rand::fill(&mut nonce).ok().context("no random numbers")?;
                let mut sealed = der.to_vec();
                cipher(password, &salt)?
                    .seal_in_place_append_tag(
                        Nonce::assume_unique_for_key(nonce),
                        Aad::from([LOCKED]),
                        &mut sealed,
                    )
                    .ok()
                    .context("cannot encrypt")?;
                data.push(LOCKED);
                data.extend_from_slice(&salt);
                data.extend_from_slice(&nonce);
                data.extend_from_slice(&sealed);
            }
        }
        Ok(format!("{TEXT_PREFIX}{}", URL_SAFE_NO_PAD.encode(data)))
    }

    /// Reads the text form, or an `identity.key` file.
    pub fn parse(text: &str, password: Option<&str>) -> Result<Arc<Self>, IdentityError> {
        let text = text.trim();
        if text.starts_with("-----BEGIN") {
            return Self::from_pem(text).map_err(|_| IdentityError::Invalid);
        }
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let data = compact
            .strip_prefix(TEXT_PREFIX)
            .and_then(|b| URL_SAFE_NO_PAD.decode(b).ok())
            .ok_or(IdentityError::Invalid)?;
        let der = match data.split_first() {
            Some((&PLAIN, der)) => der.to_vec(),
            Some((&LOCKED, rest)) if rest.len() > SALT_LEN + NONCE_LEN => {
                let password = password
                    .filter(|p| !p.is_empty())
                    .ok_or(IdentityError::NeedsPassword)?;
                let (salt, rest) = rest.split_at(SALT_LEN);
                let (nonce, sealed) = rest.split_at(NONCE_LEN);
                let nonce =
                    Nonce::try_assume_unique_for_key(nonce).map_err(|_| IdentityError::Invalid)?;
                let key = cipher(password, salt).map_err(|_| IdentityError::Invalid)?;
                let mut sealed = sealed.to_vec();
                key.open_in_place(nonce, Aad::from([LOCKED]), &mut sealed)
                    .map_err(|_| IdentityError::WrongPassword)?
                    .to_vec()
            }
            _ => return Err(IdentityError::Invalid),
        };
        let der = PrivatePkcs8KeyDer::from(der);
        let key = KeyPair::try_from(&der).map_err(|_| IdentityError::Invalid)?;
        Self::from_key(key).map_err(|_| IdentityError::Invalid)
    }

    /// Whether `parse` needs a password for this text.
    pub fn needs_password(text: &str) -> bool {
        matches!(Self::parse(text, None), Err(IdentityError::NeedsPassword))
    }

    /// As a key file, the form `identity.key` has.
    fn pem(&self) -> Result<String> {
        let der = PrivatePkcs8KeyDer::from(self.key.secret_der().to_vec());
        Ok(KeyPair::try_from(&der)?.serialize_pem())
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
        Self::write(path, &pem)?;
        Ok(identity)
    }

    /// Uses `identity` from now on. The one used so far is kept next to it.
    pub fn use_instead(path: &Path, identity: &Arc<Self>) -> Result<()> {
        Self::write(path, &identity.pem()?)
    }

    fn write(path: &Path, pem: &str) -> Result<()> {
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
        Ok(())
    }

    pub fn uid(&self) -> &Uid {
        &self.uid
    }

    pub(crate) fn tls(&self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        (vec![self.cert.clone()], self.key.clone_key())
    }
}

fn cipher(password: &str, salt: &[u8]) -> Result<LessSafeKey> {
    let mut key = [0u8; 32];
    let rounds = NonZeroU32::new(ROUNDS).expect("not zero");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        salt,
        password.as_bytes(),
        &mut key,
    );
    let key = UnboundKey::new(&AES_256_GCM, &key)
        .ok()
        .context("bad key")?;
    Ok(LessSafeKey::new(key))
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
    fn text_form_with_and_without_password() {
        let me = ClientIdentity::generate().unwrap();

        let plain = me.to_text(None).unwrap();
        assert!(plain.starts_with(TEXT_PREFIX));
        assert!(!ClientIdentity::needs_password(&plain));
        // Line breaks and spaces from copying do not matter.
        let broken = format!("  {}\n{}  ", &plain[..40], &plain[40..]);
        assert_eq!(
            ClientIdentity::parse(&broken, None).unwrap().uid(),
            me.uid()
        );

        let locked = me.to_text(Some("lange Passphrase")).unwrap();
        assert!(ClientIdentity::needs_password(&locked));
        assert_ne!(
            locked,
            me.to_text(Some("lange Passphrase")).unwrap(),
            "salted"
        );
        let parse = |p| ClientIdentity::parse(&locked, p).map(|i| i.uid().clone());
        assert_eq!(parse(None), Err(IdentityError::NeedsPassword));
        assert_eq!(parse(Some("falsch")), Err(IdentityError::WrongPassword));
        assert_eq!(parse(Some("lange Passphrase")).unwrap(), *me.uid());

        // An empty password is no password.
        assert!(!ClientIdentity::needs_password(
            &me.to_text(Some("")).unwrap()
        ));
        // The file form works as well.
        let pem = me.pem().unwrap();
        assert_eq!(ClientIdentity::parse(&pem, None).unwrap().uid(), me.uid());

        for bad in [
            "",
            "hello",
            "VOXDEN-IDENTITY-",
            "VOXDEN-IDENTITY-AAAA",
            &plain[..60],
        ] {
            assert_eq!(
                ClientIdentity::parse(bad, None).err(),
                Some(IdentityError::Invalid),
                "{bad}"
            );
        }
        let mut tampered = locked.clone().into_bytes();
        let last = tampered.len() - 3;
        tampered[last] = if tampered[last] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(tampered).unwrap();
        assert!(ClientIdentity::parse(&tampered, Some("lange Passphrase")).is_err());
    }

    #[test]
    fn a_restored_identity_is_kept_on_disk() {
        let dir = tempdir();
        let path = dir.join("identity.key");
        let first = ClientIdentity::load_or_create(&path).unwrap();
        let other = ClientIdentity::generate().unwrap();
        ClientIdentity::use_instead(&path, &other).unwrap();
        assert_eq!(
            ClientIdentity::load_or_create(&path).unwrap().uid(),
            other.uid()
        );
        let kept = ClientIdentity::load_or_create(&dir.join("identity.old1.key")).unwrap();
        assert_eq!(kept.uid(), first.uid());
        fs::remove_dir_all(dir).unwrap();
    }

    fn tempdir() -> std::path::PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("voxden-identity-{n}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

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

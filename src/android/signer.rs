//! The key that signs patched copies on a computer. Android only updates an app
//! if its key stays the same, so it is kept beside the saved tokens.
use super::patch::Signer;
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING as KIND, EcdsaKeyPair, KeyPair},
};
use std::{fs, io::Write, path::Path};

type Result<T> = std::result::Result<T, String>;

/// ecdsa-with-SHA256
const SIGNATURE: &[u8] = &[0x30, 0x0a, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2];
/// An elliptic curve key on P-256
const CURVE: &[u8] = &[
    0x30, 0x13, 6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1,
    7,
];

/// One element of DER, the format of certificates.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    let mut out = vec![tag];
    match content.len() {
        short @ ..=0x7f => out.push(short as u8),
        long => {
            let bytes = (long as u32).to_be_bytes();
            let bytes = &bytes[bytes.iter().position(|b| *b != 0).unwrap()..];
            out.push(0x80 | bytes.len() as u8);
            out.extend(bytes);
        }
    }
    out.extend(content);
    out
}

pub struct Key {
    pair: EcdsaKeyPair,
    certificate: Vec<u8>,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("Unsupported folder.")?;
    fs::create_dir_all(dir).map_err(text)?;
    // Only readable for this user, on systems that know such files.
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(text)?;
    file.write_all(bytes).map_err(text)?;
    file.persist(path).map(drop).map_err(text)
}

impl Key {
    /// The key in this folder, or a new one.
    pub fn load(dir: &Path) -> Result<Self> {
        let random = SystemRandom::new();
        let (key, certificate) = (dir.join("signing.pk8"), dir.join("signing.der"));
        let read = |path: &Path| match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            // A new key could not update the copies that are installed.
            Err(e) => Err(format!("Cannot read the signing key: {e}")),
        };
        let bytes = match read(&key)? {
            Some(bytes) => bytes,
            None => {
                let new = EcdsaKeyPair::generate_pkcs8(&KIND, &random);
                let new = new.map_err(text)?.as_ref().to_vec();
                save(&key, &new)?;
                let _ = fs::remove_file(&certificate);
                new
            }
        };
        let pair = EcdsaKeyPair::from_pkcs8(&KIND, &bytes, &random)
            .map_err(|e| format!("The signing key is damaged: {e}"))?;
        let certificate = match read(&certificate)? {
            Some(bytes) => bytes,
            None => {
                let new = create(&pair, &random)?;
                save(&certificate, &new)?;
                new
            }
        };
        Ok(Self { pair, certificate })
    }

    pub fn sign(&self, data: &[u8]) -> Result<Vec<u8>> {
        let signature = self.pair.sign(&SystemRandom::new(), data).map_err(text)?;
        Ok(signature.as_ref().to_vec())
    }

    /// Calls `work` with this key.
    pub fn with<T>(&self, work: impl FnOnce(&Signer) -> T) -> T {
        let sign = |data: &[u8]| self.sign(data);
        work(&Signer {
            certificate: self.certificate.clone(),
            public_key: public(&self.pair),
            sign: &sign,
        })
    }
}

fn public(pair: &EcdsaKeyPair) -> Vec<u8> {
    der(0x30, &[CURVE, &der(3, &[&[0], pair.public_key().as_ref()])])
}

/// A certificate that the key signs itself, as every Android developer has one.
fn create(pair: &EcdsaKeyPair, random: &SystemRandom) -> Result<Vec<u8>> {
    let mut serial = [0u8; 8];
    getrandom::fill(&mut serial).map_err(text)?;
    // Positive and without a leading zero
    serial[0] = serial[0] & 0x3f | 0x40;
    let common_name = der(
        0x30,
        &[&[6, 3, 0x55, 4, 3], &der(12, &[b"UniversalCheats"])],
    );
    let name = der(0x30, &[&der(0x31, &[&common_name])]);
    let content = der(
        0x30,
        &[
            &der(0xa0, &[&[2, 1, 2]]),
            &der(2, &[&serial]),
            SIGNATURE,
            &name,
            // Android does not look at these dates.
            &der(
                0x30,
                &[
                    &der(0x17, &[b"200101000000Z"]),
                    &der(0x18, &[b"20700101000000Z"]),
                ],
            ),
            &name,
            &public(pair),
        ],
    );
    let signature = pair.sign(random, &content).map_err(text)?;
    Ok(der(
        0x30,
        &[&content, SIGNATURE, &der(3, &[&[0], signature.as_ref()])],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_stays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("new");
        let first = Key::load(&folder).unwrap();
        let again = Key::load(&folder).unwrap();
        assert_eq!(first.certificate, again.certificate);
        assert_eq!(public(&first.pair), public(&again.pair));
        // The key inside of the certificate is the one that signs.
        let point = ring::signature::UnparsedPublicKey::new(
            &ring::signature::ECDSA_P256_SHA256_ASN1,
            again.pair.public_key().as_ref(),
        );
        point
            .verify(b"data", &first.sign(b"data").unwrap())
            .unwrap();
        let known = public(&first.pair);
        assert!(
            first
                .certificate
                .windows(known.len())
                .any(|part| part == known)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = folder
                .join("signing.pk8")
                .metadata()
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o77, 0);
        }
        // A damaged key is no reason to lose it.
        fs::write(folder.join("signing.pk8"), b"x").unwrap();
        assert!(Key::load(&folder).is_err());
        assert_eq!(fs::read(folder.join("signing.pk8")).unwrap(), b"x");
    }

    #[test]
    fn long_elements_have_a_long_size() {
        assert_eq!(der(4, &[&[1], &[2]]), [4, 2, 1, 2]);
        assert_eq!(der(4, &[&[0; 0x80]])[..3], [4, 0x81, 0x80]);
        assert_eq!(der(4, &[&[0; 300]])[..4], [4, 0x82, 1, 44]);
    }
}

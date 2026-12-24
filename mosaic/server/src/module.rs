//! Native modules: apps in C, as `./dev build` packs them (mosaic/docs/modules.md, ADR-0056). They can do anything the
//! device can, so there is nothing to check in them but who made them.
//!
//! `MAPP`, the length of the JSON (32 bits, little-endian), the JSON, zeros up to a multiple of 4 bytes, an ELF file,
//! and the signature of everything before it: RSA, PKCS #1 v1.5, SHA-256.

use rsa::{Pkcs1v15Sign, RsaPublicKey, pkcs8::DecodePublicKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    apps::{Build, Kind},
    config::AppLimits,
    package,
};

/// The public half of the key that signs modules and the system. Devices have it in their firmware.
pub const OUR_KEY: &[u8] = include_bytes!("../../device/signing-key.pub.der");
/// What comes before a SHA-256 hash in such a signature: its `DigestInfo` in DER (RFC 8017, 9.2).
const SHA256_PREFIX: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ModuleError {
    #[error("it has {size} bytes; at most {max} are allowed")]
    TooLarge { size: usize, max: usize },
    #[error("it is not an app: {0}")]
    NotAnApp(String),
    #[error("it is not signed with the key that devices know")]
    NotSigned,
}

/// The part of its JSON that the store needs.
#[derive(Debug, Deserialize)]
struct Manifest {
    id: String,
    name: String,
    summary: String,
    version: i32,
    /// `BOX_API` it was built with.
    api: i32,
}

/// Reads a `.app` file. `icon` is its picture as a PNG, `key` the public key in DER.
pub fn check(
    bytes: Vec<u8>,
    icon: Vec<u8>,
    key: &[u8],
    limits: &AppLimits,
) -> Result<Build, ModuleError> {
    let not = |why: &str| ModuleError::NotAnApp(why.to_owned());
    if bytes.len() > limits.module_bytes {
        return Err(ModuleError::TooLarge {
            size: bytes.len(),
            max: limits.module_bytes,
        });
    }
    let length = bytes
        .strip_prefix(b"MAPP")
        .and_then(|rest| rest.first_chunk::<4>())
        .and_then(|b| usize::try_from(u32::from_le_bytes(*b)).ok())
        .ok_or_else(|| not("no header"))?;
    let json = length
        .checked_add(8)
        .and_then(|end| bytes.get(8..end))
        .ok_or_else(|| not("it is cut off"))?;
    let m: Manifest = serde_json::from_slice(json).map_err(|e| not(&e.to_string()))?;

    let public = RsaPublicKey::from_public_key_der(key).map_err(|e| not(&e.to_string()))?;
    let signature = rsa::traits::PublicKeyParts::size(&public);
    let (signed, signature) = bytes
        .len()
        .checked_sub(signature)
        .map(|at| bytes.split_at(at))
        .ok_or(ModuleError::NotSigned)?;
    let scheme = Pkcs1v15Sign {
        hash_len: Some(32),
        prefix: Box::new(SHA256_PREFIX),
    };
    public
        .verify(scheme, &Sha256::digest(signed), signature)
        .map_err(|_| ModuleError::NotSigned)?;

    let mut problems = Vec::new();
    if !package::id_is_valid(&m.id) || crate::builtin::is_system(&m.id) {
        problems.push(format!("{:?} cannot be its id", m.id));
    }
    if m.name.is_empty() || m.name.len() > limits.name_bytes {
        problems.push("the name is missing or too long".into());
    }
    if m.summary.is_empty() || m.summary.len() > limits.summary_bytes {
        problems.push("the summary is missing or too long".into());
    }
    if m.version < 1 || m.api < 1 {
        problems.push("version and api are whole numbers from 1".into());
    }
    package::check_icon(&icon, limits, &mut problems);
    if !problems.is_empty() {
        return Err(ModuleError::NotAnApp(problems.join("; ")));
    }
    Ok(Build {
        id: m.id,
        version: m.version,
        kind: Kind::C,
        name: m.name,
        summary: m.summary,
        api: m.api,
        permissions: Vec::new(),
        package: bytes,
        icon,
    })
}

#[cfg(test)]
mod tests {
    use rsa::{RsaPrivateKey, pkcs8::EncodePublicKey};
    use serde_json::{Value, json};

    use super::*;
    use crate::{builtin, config::Config};

    /// A key made for each run: the real one is not in the repository.
    fn key() -> (RsaPrivateKey, Vec<u8>) {
        let mut rng = rsa::rand_core::OsRng;
        let private = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let public = private.to_public_key().to_public_key_der().unwrap();
        (private, public.into_vec())
    }

    fn sign(key: &RsaPrivateKey, manifest: &Value) -> Vec<u8> {
        let json = manifest.to_string();
        let mut app = b"MAPP".to_vec();
        app.extend(u32::try_from(json.len()).unwrap().to_le_bytes());
        app.extend(json.as_bytes());
        app.resize(app.len().next_multiple_of(4), 0);
        app.extend(b"\x7fELF and code");
        let scheme = Pkcs1v15Sign {
            hash_len: Some(32),
            prefix: Box::new(SHA256_PREFIX),
        };
        let signature = key.sign(scheme, &Sha256::digest(&app)).unwrap();
        app.extend(signature);
        app
    }

    #[test]
    fn only_what_we_signed_is_an_app() {
        let limits = Config::defaults().unwrap().limits.apps;
        let icon = || builtin::ALL[0].icon.to_vec();
        let (private, public) = key();
        let manifest =
            json!({ "id": "game", "name": "Game", "summary": "A game.", "version": 3, "api": 9 });
        let app = sign(&private, &manifest);

        let build = check(app.clone(), icon(), &public, &limits).unwrap();
        assert_eq!(
            (build.id.as_str(), build.version, build.api, build.kind),
            ("game", 3, 9, Kind::C)
        );
        assert_eq!(build.package, app);

        let error = |bytes: Vec<u8>, key: &[u8]| check(bytes, icon(), key, &limits).unwrap_err();
        assert_eq!(error(app.clone(), OUR_KEY), ModuleError::NotSigned);
        let mut changed = app.clone();
        let at = changed.len() - 256 - 2; // in the code, right before the signature
        changed[at] ^= 1;
        assert_eq!(error(changed, &public), ModuleError::NotSigned);
        for cut in [0, 6, 20, 90] {
            assert!(check(app[..cut].to_vec(), icon(), &public, &limits).is_err());
        }
        let mut endless = app.clone();
        endless[4..8].fill(0xff);
        assert!(matches!(error(endless, &public), ModuleError::NotAnApp(_)));
        assert!(matches!(
            error(vec![0; limits.module_bytes + 1], &public),
            ModuleError::TooLarge { .. }
        ));

        for (field, value) in [
            ("id", json!("store")),
            ("id", json!("../x")),
            ("name", json!("")),
            ("version", json!(0)),
        ] {
            let mut wrong = manifest.clone();
            wrong[field] = value;
            let e = error(sign(&private, &wrong), &public);
            assert!(matches!(e, ModuleError::NotAnApp(_)), "{field}: {e}");
        }
        assert!(check(app, b"no picture".to_vec(), &public, &limits).is_err());
    }
}

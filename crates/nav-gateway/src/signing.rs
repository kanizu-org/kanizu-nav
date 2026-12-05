//! Ed25519 signing of `catalog.json`.
//!
//! The catalog tells a client which package to trust for a station, so it is
//! the one artifact an attacker on the CDN path must not be able to forge.
//!
//! # What is signed
//!
//! ```json
//! { "catalog":   { …the catalog… },
//!   "signature": { "algorithm": "ed25519", "key_id": "…", "value": "<hex>" } }
//! ```
//!
//! The signature covers `"stanavi.catalog.v1\n"` followed by the canonical
//! form of the `catalog` member: object keys sorted, no insignificant
//! whitespace, strings escaped as JSON requires. That is RFC 8785 (JCS)
//! restricted to documents without fractional numbers — and the catalog has
//! none by construction (coordinates are integer `e7` degrees), so every
//! language reproduces the canonical bytes without a number-formatting
//! library. A CDN may re-indent the file; the signature still verifies.
//!
//! # What a verifier trusts
//!
//! Only keys it already holds. `key_id` selects among them; a key carried
//! inside the document is never consulted.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::{hex, sha256_hex, unhex};

const DOMAIN: &[u8] = b"stanavi.catalog.v1\n";
pub const ALGORITHM: &str = "ed25519";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SigningError {
    #[error("the signing key must be 64 hex digits (a 32-byte Ed25519 seed)")]
    BadSeed,
    #[error("a public key must be 64 hex digits")]
    BadPublicKey,
    #[error("the signed payload contains a fractional number at `{0}`")]
    FractionalNumber(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    #[error("not a signed catalog envelope")]
    Malformed,
    #[error("unsupported signature algorithm")]
    UnsupportedAlgorithm,
    #[error("signed by an unknown key")]
    UnknownKey,
    #[error("the signature does not match the catalog")]
    BadSignature,
}

/// Canonical bytes of `value`: sorted keys, compact, integers only.
pub fn canonical_json(value: &Value) -> Result<Vec<u8>, SigningError> {
    fn write(value: &Value, path: &str, out: &mut Vec<u8>) -> Result<(), SigningError> {
        match value {
            Value::Number(n) if !(n.is_i64() || n.is_u64()) => return Err(SigningError::FractionalNumber(path.to_owned())),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => out.extend(serde_json::to_vec(value).expect("scalars serialise")),
            Value::Array(items) => {
                out.push(b'[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    write(item, &format!("{path}[{index}]"), out)?;
                }
                out.push(b']');
            }
            Value::Object(map) => {
                // Sorted here rather than trusting the map's own order,
                // which depends on a `serde_json` feature flag.
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort_unstable();
                out.push(b'{');
                for (index, key) in keys.into_iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    out.extend(serde_json::to_vec(key).expect("strings serialise"));
                    out.push(b':');
                    write(&map[key], &format!("{path}.{key}"), out)?;
                }
                out.push(b'}');
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    write(value, "catalog", &mut out)?;
    Ok(out)
}

fn message(catalog: &Value) -> Result<Vec<u8>, SigningError> {
    let mut message = DOMAIN.to_vec();
    message.extend(canonical_json(catalog)?);
    Ok(message)
}

fn key_id_of(key: &VerifyingKey) -> String {
    sha256_hex(key.as_bytes())[..16].to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureBlock {
    pub algorithm: String,
    /// First 16 hex digits of the SHA-256 of the public key.
    pub key_id: String,
    /// The 64-byte signature, hex.
    pub value: String,
}

/// The gateway's public key, as handed to operators and pinned by clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublicKeyInfo {
    pub algorithm: &'static str,
    pub key_id: String,
    pub public_key: String,
}

pub struct CatalogSigner {
    key: SigningKey,
}

impl std::fmt::Debug for CatalogSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CatalogSigner(key_id {})", key_id_of(&self.key.verifying_key()))
    }
}

impl CatalogSigner {
    pub fn from_seed_hex(seed: &str) -> Result<Self, SigningError> {
        // Both copies of the decoded seed are wiped as soon as the key exists.
        let bytes = Zeroizing::new(unhex(seed.trim()).ok_or(SigningError::BadSeed)?);
        let seed = Zeroizing::new(<[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| SigningError::BadSeed)?);
        Ok(Self { key: SigningKey::from_bytes(&seed) })
    }

    /// A key that lives as long as the process. For demos: clients cannot
    /// pin a key that changes at every restart.
    pub fn ephemeral() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut_slice()).expect("operating-system randomness");
        Self { key: SigningKey::from_bytes(&seed) }
    }

    pub fn public_key(&self) -> PublicKeyInfo {
        let key = self.key.verifying_key();
        PublicKeyInfo { algorithm: ALGORITHM, key_id: key_id_of(&key), public_key: hex(key.as_bytes()) }
    }

    pub fn trusted_keys(&self) -> TrustedKeys {
        TrustedKeys(vec![self.key.verifying_key()])
    }

    /// Wraps `catalog` in a signed envelope and returns the bytes to publish.
    pub fn sign(&self, catalog: &Value) -> Result<Vec<u8>, SigningError> {
        let signature = self.key.sign(&message(catalog)?);
        let block = SignatureBlock { algorithm: ALGORITHM.to_owned(), key_id: key_id_of(&self.key.verifying_key()), value: hex(&signature.to_bytes()) };
        Ok(serde_json::to_vec_pretty(&serde_json::json!({ "catalog": catalog, "signature": block })).expect("envelope serialises"))
    }
}

/// The public keys a verifier accepts.
#[derive(Debug, Clone, Default)]
pub struct TrustedKeys(Vec<VerifyingKey>);

impl TrustedKeys {
    pub fn from_hex(keys: &[&str]) -> Result<Self, SigningError> {
        keys.iter()
            .map(|key| {
                let bytes: [u8; 32] = unhex(key.trim()).and_then(|bytes| bytes.try_into().ok()).ok_or(SigningError::BadPublicKey)?;
                VerifyingKey::from_bytes(&bytes).map_err(|_| SigningError::BadPublicKey)
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

/// Checks a published `catalog.json` against `trusted` and returns its
/// `catalog` member. Anything short of a valid signature by a trusted key is
/// an error; there is no "unsigned but otherwise fine" outcome.
pub fn verify_catalog(envelope: &[u8], trusted: &TrustedKeys) -> Result<Value, VerifyError> {
    let mut envelope: Value = serde_json::from_slice(envelope).map_err(|_| VerifyError::Malformed)?;
    let block: SignatureBlock = serde_json::from_value(envelope["signature"].take()).map_err(|_| VerifyError::Malformed)?;
    let catalog = match envelope["catalog"].take() {
        Value::Null => return Err(VerifyError::Malformed),
        catalog => catalog,
    };
    if block.algorithm != ALGORITHM {
        return Err(VerifyError::UnsupportedAlgorithm);
    }
    let key = trusted.0.iter().find(|key| key_id_of(key) == block.key_id).ok_or(VerifyError::UnknownKey)?;
    let signature: [u8; 64] = unhex(&block.value).and_then(|bytes| bytes.try_into().ok()).ok_or(VerifyError::Malformed)?;
    // A catalog with a fractional number was never signed by this gateway.
    let message = message(&catalog).map_err(|_| VerifyError::BadSignature)?;
    key.verify(&message, &Signature::from_bytes(&signature)).map_err(|_| VerifyError::BadSignature)?;
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn catalog() -> Value {
        json!({
            "schema_version": 1,
            "generated_at": "2030-01-01T00:00:00Z",
            "stations": [{ "station_id": "sakuramachi-central", "name": { "ja": "桜町中央", "en": "Sakuramachi Central" }, "package": { "sha256": "ab".repeat(32), "size_bytes": 20480 }, "bounds_e7": [100000000, 449996400, 100015200, 450003600] }],
        })
    }

    #[test]
    fn canonical_form_is_sorted_compact_and_integer_only() {
        let value = json!({ "b": [1, { "z": null, "a": "é\n\"" }], "a": -5, "c": true });
        assert_eq!(String::from_utf8(canonical_json(&value).unwrap()).unwrap(), "{\"a\":-5,\"b\":[1,{\"a\":\"é\\n\\\"\",\"z\":null}],\"c\":true}");
        assert_eq!(canonical_json(&json!({ "bounds": [10.5] })), Err(SigningError::FractionalNumber("catalog.bounds[0]".into())));
    }

    #[test]
    fn signs_and_verifies() {
        let signer = CatalogSigner::from_seed_hex(SEED).unwrap();
        let envelope = signer.sign(&catalog()).unwrap();
        assert_eq!(verify_catalog(&envelope, &signer.trusted_keys()).unwrap(), catalog());
        let pinned = TrustedKeys::from_hex(&[signer.public_key().public_key.as_str()]).unwrap();
        assert!(verify_catalog(&envelope, &pinned).is_ok());
        // RFC 8032 test vector 1 uses a different seed; this pins our key derivation instead.
        assert_eq!(signer.public_key().public_key, "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8");
        assert_eq!(signer.public_key().key_id.len(), 16);
    }

    #[test]
    fn reformatting_the_file_keeps_the_signature_valid() {
        let signer = CatalogSigner::from_seed_hex(SEED).unwrap();
        let envelope: Value = serde_json::from_slice(&signer.sign(&catalog()).unwrap()).unwrap();
        let compact = serde_json::to_vec(&envelope).unwrap();
        assert!(verify_catalog(&compact, &signer.trusted_keys()).is_ok());
    }

    #[test]
    fn any_tampering_is_rejected() {
        let signer = CatalogSigner::from_seed_hex(SEED).unwrap();
        let trusted = signer.trusted_keys();
        let envelope: Value = serde_json::from_slice(&signer.sign(&catalog()).unwrap()).unwrap();
        let verify = |doc: &Value| verify_catalog(&serde_json::to_vec(doc).unwrap(), &trusted);

        // Point a station at another package.
        let mut swapped = envelope.clone();
        swapped["catalog"]["stations"][0]["package"]["sha256"] = json!("cd".repeat(32));
        assert_eq!(verify(&swapped), Err(VerifyError::BadSignature));
        // One digit of one integer.
        let mut resized = envelope.clone();
        resized["catalog"]["stations"][0]["package"]["size_bytes"] = json!(20481);
        assert_eq!(verify(&resized), Err(VerifyError::BadSignature));
        // An extra station, an extra field, a removed field.
        let mut added = envelope.clone();
        added["catalog"]["stations"].as_array_mut().unwrap().push(json!({ "station_id": "rogue" }));
        assert_eq!(verify(&added), Err(VerifyError::BadSignature));
        let mut extended = envelope.clone();
        extended["catalog"]["note"] = json!("hello");
        assert_eq!(verify(&extended), Err(VerifyError::BadSignature));
        let mut stripped = envelope.clone();
        stripped["catalog"].as_object_mut().unwrap().remove("generated_at");
        assert_eq!(verify(&stripped), Err(VerifyError::BadSignature));
        // A flipped signature bit.
        let mut flipped = envelope.clone();
        let value = flipped["signature"]["value"].as_str().unwrap().to_owned();
        flipped["signature"]["value"] = json!(format!("{}{}", if value.starts_with('0') { "1" } else { "0" }, &value[1..]));
        assert_eq!(verify(&flipped), Err(VerifyError::BadSignature));
        // Smuggling in a float where the signer had an integer.
        let mut floated = envelope.clone();
        floated["catalog"]["schema_version"] = json!(1.0);
        assert_eq!(verify(&floated), Err(VerifyError::BadSignature));

        assert!(verify(&envelope).is_ok(), "the untouched envelope still verifies");
    }

    #[test]
    fn only_pinned_keys_are_trusted() {
        let signer = CatalogSigner::from_seed_hex(SEED).unwrap();
        let attacker = CatalogSigner::ephemeral();
        // A well-formed envelope signed by someone else.
        let forged = attacker.sign(&catalog()).unwrap();
        assert_eq!(verify_catalog(&forged, &signer.trusted_keys()), Err(VerifyError::UnknownKey));
        // The attacker claims the real key id over their own signature.
        let mut relabelled: Value = serde_json::from_slice(&forged).unwrap();
        relabelled["signature"]["key_id"] = json!(signer.public_key().key_id);
        assert_eq!(verify_catalog(&serde_json::to_vec(&relabelled).unwrap(), &signer.trusted_keys()), Err(VerifyError::BadSignature));
        // Unsigned, wrong algorithm, garbage.
        assert_eq!(verify_catalog(&serde_json::to_vec(&json!({ "catalog": catalog() })).unwrap(), &signer.trusted_keys()), Err(VerifyError::Malformed));
        let mut downgraded: Value = serde_json::from_slice(&signer.sign(&catalog()).unwrap()).unwrap();
        downgraded["signature"]["algorithm"] = json!("none");
        assert_eq!(verify_catalog(&serde_json::to_vec(&downgraded).unwrap(), &signer.trusted_keys()), Err(VerifyError::UnsupportedAlgorithm));
        assert_eq!(verify_catalog(b"not json", &signer.trusted_keys()), Err(VerifyError::Malformed));
        assert_eq!(verify_catalog(&signer.sign(&catalog()).unwrap(), &TrustedKeys::default()), Err(VerifyError::UnknownKey));
    }

    #[test]
    fn bad_key_material_is_refused() {
        assert_eq!(CatalogSigner::from_seed_hex("abc").unwrap_err(), SigningError::BadSeed);
        assert_eq!(CatalogSigner::from_seed_hex(&"zz".repeat(32)).unwrap_err(), SigningError::BadSeed);
        assert!(TrustedKeys::from_hex(&["1234"]).is_err());
        assert!(!format!("{:?}", CatalogSigner::from_seed_hex(SEED).unwrap()).contains(SEED));
    }
}

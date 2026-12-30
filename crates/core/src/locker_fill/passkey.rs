//! What a passkey says to a website (WebAuthn Level 3): the registration and the sign-in answer, ES256
//! only, attestation "none". It holds no vault and decides nothing about who may ask.
//!
//! The signature counter is always 0. The same key can answer from a restored phone, so any count it gave
//! would be wrong there, and 0 is how the standard says that none is kept. The key travels in the vault's
//! backup, so it is always eligible for backup. It is called backed up once a gateway holds it, and on the
//! iPhone always: see [`super::backup`].

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

pub(crate) const ES256: i32 = -7;
pub(crate) const ALGORITHM: &str = "ES256";
const CREDENTIAL_ID_BYTES: usize = 32;
const POINT_BYTES: usize = 65;

const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
const BACKUP_ELIGIBLE: u8 = 0x08;
const BACKED_UP: u8 = 0x10;
const HAS_CREDENTIAL: u8 = 0x40;

/// The DER around an uncompressed P-256 point in a SubjectPublicKeyInfo.
const PUBLIC_KEY_HEAD: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the passkey could not be made or used")]
pub(crate) struct Unusable;

pub(crate) struct Made {
    /// The private key as it is sealed: PKCS#8 in base64url.
    pub(crate) secret: Zeroizing<String>,
    pub(crate) credential_id: Vec<u8>,
    pub(crate) authenticator_data: Vec<u8>,
    pub(crate) attestation_object: Vec<u8>,
    pub(crate) public_key: Vec<u8>,
}

pub(crate) struct Signed {
    pub(crate) authenticator_data: Vec<u8>,
    pub(crate) signature: Vec<u8>,
}

pub(crate) fn make(site: &str, backed_up: bool) -> Result<Made, Unusable> {
    let random = SystemRandom::new();
    let mut credential_id = vec![0_u8; CREDENTIAL_ID_BYTES];
    aws_lc_rs::rand::fill(&mut credential_id).map_err(|_| Unusable)?;
    let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random)
        .map_err(|_| Unusable)?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key.as_ref())
        .map_err(|_| Unusable)?;
    let point = point_of(&pair)?;
    let authenticator_data =
        registration_data(site, flags_of(backed_up), &[0; 16], &credential_id, &point)?;
    let mut public_key = PUBLIC_KEY_HEAD.to_vec();
    public_key.extend_from_slice(&point);
    Ok(Made {
        secret: Zeroizing::new(URL_SAFE_NO_PAD.encode(key.as_ref())),
        credential_id,
        attestation_object: attestation_object(&authenticator_data)?,
        authenticator_data,
        public_key,
    })
}

pub(crate) fn sign(
    site: &str,
    secret: &str,
    backed_up: bool,
    client_data_hash: &[u8; 32],
) -> Result<Signed, Unusable> {
    let key = Zeroizing::new(URL_SAFE_NO_PAD.decode(secret).map_err(|_| Unusable)?);
    let pair =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &key).map_err(|_| Unusable)?;
    let authenticator_data = sign_in_data(site, flags_of(backed_up));
    let signature = pair
        .sign(
            &SystemRandom::new(),
            &signed_bytes(&authenticator_data, client_data_hash),
        )
        .map_err(|_| Unusable)?;
    Ok(Signed {
        authenticator_data,
        signature: signature.as_ref().to_vec(),
    })
}

const fn flags_of(backed_up: bool) -> u8 {
    let kept = if backed_up { BACKED_UP } else { 0 };
    PRESENT | VERIFIED | BACKUP_ELIGIBLE | kept
}

fn point_of(pair: &EcdsaKeyPair) -> Result<[u8; POINT_BYTES], Unusable> {
    <[u8; POINT_BYTES]>::try_from(pair.public_key().as_ref())
        .ok()
        .filter(|point| point[0] == 4)
        .ok_or(Unusable)
}

fn signed_bytes(authenticator_data: &[u8], client_data_hash: &[u8; 32]) -> Vec<u8> {
    let mut bytes = authenticator_data.to_vec();
    bytes.extend_from_slice(client_data_hash);
    bytes
}

fn sign_in_data(site: &str, flags: u8) -> Vec<u8> {
    let mut data = Sha256::digest(site.as_bytes()).to_vec();
    data.push(flags);
    data.extend_from_slice(&[0; 4]);
    data
}

fn registration_data(
    site: &str,
    flags: u8,
    authenticator: &[u8; 16],
    credential_id: &[u8],
    point: &[u8; POINT_BYTES],
) -> Result<Vec<u8>, Unusable> {
    let mut data = sign_in_data(site, flags | HAS_CREDENTIAL);
    data.extend_from_slice(authenticator);
    let length = u16::try_from(credential_id.len()).map_err(|_| Unusable)?;
    data.extend_from_slice(&length.to_be_bytes());
    data.extend_from_slice(credential_id);
    data.extend_from_slice(&cose_key(point));
    Ok(data)
}

/// `{1: 2, 3: -7, -1: 1, -2: x, -3: y}` in CBOR.
fn cose_key(point: &[u8; POINT_BYTES]) -> Vec<u8> {
    let mut key = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
    key.extend_from_slice(&point[1..33]);
    key.extend_from_slice(&[0x22, 0x58, 0x20]);
    key.extend_from_slice(&point[33..]);
    key
}

/// `{"fmt": "none", "attStmt": {}, "authData": …}` in CBOR.
fn attestation_object(authenticator_data: &[u8]) -> Result<Vec<u8>, Unusable> {
    let mut object = vec![0xa3, 0x63];
    object.extend_from_slice(b"fmt\x64none\x67attStmt\xa0\x68authData");
    let length = u16::try_from(authenticator_data.len()).map_err(|_| Unusable)?;
    match u8::try_from(length) {
        Ok(short) if short < 24 => object.push(0x40 | short),
        Ok(short) => object.extend_from_slice(&[0x58, short]),
        Err(_) => {
            object.push(0x59);
            object.extend_from_slice(&length.to_be_bytes());
        }
    }
    object.extend_from_slice(authenticator_data);
    Ok(object)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ceremony {
    Create,
    Get,
}

/// The client data as WebAuthn §5.8.1.1 writes it out.
pub(crate) fn client_data_json(ceremony: Ceremony, challenge: &[u8], origin: &str) -> Vec<u8> {
    let kind = match ceremony {
        Ceremony::Create => "webauthn.create",
        Ceremony::Get => "webauthn.get",
    };
    format!(
        r#"{{"type":"{kind}","challenge":"{}","origin":{},"crossOrigin":false}}"#,
        URL_SAFE_NO_PAD.encode(challenge),
        serde_json::Value::String(origin.to_owned()),
    )
    .into_bytes()
}

pub(crate) fn hash_of(client_data_json: &[u8]) -> [u8; 32] {
    Sha256::digest(client_data_json).into()
}

pub(crate) fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};

    fn verifies(
        point: &[u8],
        authenticator_data: &[u8],
        hash: &[u8; 32],
        signature: &[u8],
    ) -> bool {
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
            .verify(&signed_bytes(authenticator_data, hash), signature)
            .is_ok()
    }

    // W3C Web Authentication Level 3, "ES256 Credential with No Attestation".
    const CREDENTIAL: &str = "f91f391db4c9b2fde0ea70189cba3fb63f579ba6122b33ad94ff3ec330084be4";
    const AUTHENTICATOR: &str = "8446ccb9ab1db374750b2367ff6f3a1f";
    const POINT: &str = "04afefa16f97ca9b2d23eb86ccb64098d20db90856062eb249c33a9b672f26df61\
                         930a56b87a2fca66334b03458abf879717c12cc68ed73290af2e2664796b9220";
    const ATTESTATION: &str = "a363666d74646e6f6e656761747453746d74a068617574684461746158a4bfabc374\
        32958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b559000000008446ccb9ab1db374750b2367ff6f\
        3a1f0020f91f391db4c9b2fde0ea70189cba3fb63f579ba6122b33ad94ff3ec330084be4a5010203262001215820af\
        efa16f97ca9b2d23eb86ccb64098d20db90856062eb249c33a9b672f26df61225820930a56b87a2fca66334b03458a\
        bf879717c12cc68ed73290af2e2664796b9220";
    const SIGN_IN_CHALLENGE: &str =
        "39c0e7521417ba54d43e8dc95174f423dee9bf3cd804ff6d65c857c9abf4d408";
    const SIGN_IN_DATA: &str =
        "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b51900000000";
    const SIGN_IN_CLIENT: &str = r#"{"type":"webauthn.get","challenge":"OcDnUhQXulTUPo3JUXT0I97pvzzYBP9tZchXyav01Ag","origin":"https://example.org","crossOrigin":false}"#;
    const SIGNATURE: &str = "3046022100f50a4e2e4409249c4a853ba361282f09841df4dd4547a13a87780218deff\
        cd380221008480ac0f0b93538174f575bf11a1dd5d78c6e486013f937295ea13653e331e87";

    fn bytes(text: &str) -> Vec<u8> {
        hex::decode(text).expect("hex")
    }

    #[test]
    fn the_published_registration_is_written_byte_for_byte() {
        let data = registration_data(
            "example.org",
            PRESENT | BACKUP_ELIGIBLE | BACKED_UP,
            &bytes(AUTHENTICATOR).try_into().expect("16 bytes"),
            &bytes(CREDENTIAL),
            &bytes(POINT).try_into().expect("a point"),
        )
        .expect("data");
        assert_eq!(
            hex::encode(attestation_object(&data).expect("an object")),
            ATTESTATION
        );
    }

    #[test]
    fn the_published_sign_in_is_what_is_signed_here_and_its_signature_verifies() {
        let data = sign_in_data("example.org", PRESENT | BACKUP_ELIGIBLE | BACKED_UP);
        assert_eq!(hex::encode(&data), SIGN_IN_DATA);
        let client = client_data_json(
            Ceremony::Get,
            &bytes(SIGN_IN_CHALLENGE),
            "https://example.org",
        );
        assert_eq!(String::from_utf8_lossy(&client), SIGN_IN_CLIENT);
        assert!(verifies(
            &bytes(POINT),
            &data,
            &hash_of(&client),
            &bytes(SIGNATURE)
        ));
        assert!(!verifies(
            &bytes(POINT),
            &data,
            &hash_of(b"other"),
            &bytes(SIGNATURE)
        ));
    }

    #[test]
    fn a_passkey_made_here_signs_what_another_library_verifies() {
        let made = make("harbour-rail.example", false).expect("made");
        let kept = make("harbour-rail.example", true).expect("made");
        assert_eq!(kept.authenticator_data[32], 0x5d);
        let point = &made.public_key[PUBLIC_KEY_HEAD.len()..];
        assert_eq!(point.len(), POINT_BYTES);
        assert!(made.attestation_object.ends_with(&made.authenticator_data));
        assert!(
            made.authenticator_data
                .ends_with(&cose_key(point.try_into().expect("an uncompressed point")))
        );
        assert_eq!(made.authenticator_data[32], 0x4d);
        assert_eq!(made.authenticator_data[33..37], [0; 4]);
        assert_eq!(made.authenticator_data[37..53], [0; 16]);
        assert_eq!(made.authenticator_data[53..55], [0, 32]);
        assert_eq!(made.authenticator_data[55..87], made.credential_id[..]);

        let hash = hash_of(b"client data");
        for (backed_up, flags) in [(false, 0x0d), (true, 0x1d)] {
            let signed =
                sign("harbour-rail.example", &made.secret, backed_up, &hash).expect("signed");
            assert_eq!(signed.authenticator_data.len(), 37);
            assert_eq!(signed.authenticator_data[32], flags);
            assert_eq!(signed.authenticator_data[33..], [0; 4]);
            assert!(verifies(
                point,
                &signed.authenticator_data,
                &hash,
                &signed.signature
            ));
            let other = make("harbour-rail.example", false).expect("made");
            assert!(!verifies(
                &other.public_key[PUBLIC_KEY_HEAD.len()..],
                &signed.authenticator_data,
                &hash,
                &signed.signature
            ));
            let elsewhere = sign_in_data("evil.test", flags);
            assert!(!verifies(point, &elsewhere, &hash, &signed.signature));
        }
    }

    #[test]
    fn a_damaged_private_key_signs_nothing() {
        let made = make("harbour-rail.example", false).expect("made");
        let hash = [7; 32];
        for damaged in ["", "not a key", &made.secret[..made.secret.len() / 2]] {
            assert!(sign("harbour-rail.example", damaged, false, &hash).is_err());
        }
        let mut raw = decode(&made.secret).expect("base64url");
        let last = raw.len() - 1;
        raw[last] ^= 1;
        assert!(sign("harbour-rail.example", &encode(&raw), false, &hash).is_err());
    }

    #[test]
    fn an_origin_cannot_break_out_of_the_client_data() {
        let written = client_data_json(Ceremony::Create, b"x", "https://a.example\",\"type\":\"x");
        let read: serde_json::Value = serde_json::from_slice(&written).expect("JSON");
        assert_eq!(read["type"], "webauthn.create");
        assert_eq!(read["origin"], "https://a.example\",\"type\":\"x");
        assert_eq!(read["crossOrigin"], false);
    }
}

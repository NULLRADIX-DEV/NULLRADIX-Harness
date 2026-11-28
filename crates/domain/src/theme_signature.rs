//! Minisign signatures of catalog files: the key of a source and what a signature must say.

use std::fmt::Write as _;

use minisign_verify::{Error as MinisignError, PublicKey, Signature};
use sha2::{Digest, Sha256};

/// Largest `.minisig` file a source may serve.
pub const MAX_SIGNATURE_BYTES: u64 = 4096;
/// Longest key line accepted before it is parsed.
const MAX_KEY_CHARS: usize = 128;
/// The key of the official catalog; its address never takes another key.
pub const OFFICIAL_KEY: &str = "RWRrFYIGNQ1Y+v/sUvwHsMKR6MxtVZiBDS8+66dCgs1tIQ5BeO7kd9t5";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("the public key must be the base64 line of a minisign key, starting with RW")]
    Invalid,
    #[error("the official catalog always uses its own key")]
    Official,
}

/// A minisign public key, checked when it is read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CatalogKey(String);

impl CatalogKey {
    /// Takes the base64 line of a key such as `RWQ...`, not the whole `.pub` file.
    pub fn parse(raw: &str) -> Result<Self, KeyError> {
        let text = raw.trim();
        if text.is_empty()
            || text.chars().count() > MAX_KEY_CHARS
            || !text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
            || PublicKey::from_base64(text).is_err()
        {
            return Err(KeyError::Invalid);
        }
        Ok(Self(text.to_owned()))
    }

    /// The built-in key of the official catalog; a bad constant fails every check.
    #[must_use]
    pub fn official() -> Self {
        Self(OFFICIAL_KEY.to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a file does not match its signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("the signature file is not a minisign signature")]
    Malformed,
    #[error("the signature is a legacy one that is not accepted")]
    Legacy,
    #[error("the signature was made with another key")]
    WrongKey,
    #[error("the signature does not match the file")]
    Invalid,
    #[error("the signature has no trusted comment of the form file:<name> sha256:<hex>")]
    Comment,
    #[error("the signature is for another file name")]
    WrongFile,
    #[error("the address names no file that a signature could name")]
    NoFileName,
    #[error("the signature is for other content")]
    WrongDigest,
}

impl SignatureError {
    /// A mismatch can come from a file swapped in between two downloads.
    #[must_use]
    pub const fn is_mismatch(self) -> bool {
        matches!(self, Self::Invalid | Self::WrongFile | Self::WrongDigest)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The `file:` name and `sha256:` digest of a trusted comment.
fn claims(comment: &str) -> Option<(&str, &str)> {
    let (name, digest) = comment.strip_prefix("file:")?.rsplit_once(" sha256:")?;
    (!name.is_empty()).then_some((name, digest))
}

/// Checks a prehashed signature; `sha256` defaults to the digest of `bytes`.
pub fn verify_file(
    key: &CatalogKey,
    bytes: &[u8],
    signature: &[u8],
    file: &str,
    sha256: Option<&str>,
) -> Result<(), SignatureError> {
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(|text| Signature::decode(text).ok())
        .ok_or(SignatureError::Malformed)?;
    let public = PublicKey::from_base64(key.as_str()).map_err(|_| SignatureError::Malformed)?;
    public
        .verify(bytes, &signature, false)
        .map_err(|error| match error {
            MinisignError::UnexpectedAlgorithm => SignatureError::Legacy,
            MinisignError::UnexpectedKeyId => SignatureError::WrongKey,
            MinisignError::InvalidSignature => SignatureError::Invalid,
            _ => SignatureError::Malformed,
        })?;
    let (name, digest) = claims(signature.trusted_comment()).ok_or(SignatureError::Comment)?;
    if name != file {
        return Err(SignatureError::WrongFile);
    }
    let expected = sha256.map_or_else(|| hex(&Sha256::digest(bytes)), str::to_ascii_lowercase);
    if !digest.eq_ignore_ascii_case(&expected) {
        return Err(SignatureError::WrongDigest);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Throwaway key pairs made for these tests; the secret keys were never kept.
    const KEY: &str = "RWSbZumEsE5Wt2V7vh9CiH3DRp/bOQp8sIO/ExEj6/2PJQCw/qyKvdMc";
    const OTHER_KEY: &str = "RWTWLRGKLz1FstCxfoccJNrxwBs7x7MGGDNhtVds6e8fVgzc33DHrevg";
    const BYTES: &[u8] = b"night blue bytes";
    const DIGEST: &str = "41d61e298a808c36aa7cdec253efef75f79e7db8d1d6ee615adbcaae1633cd12";
    const GOOD: &str = "untrusted comment: signature from minisign secret key\nRUSbZumEsE5Wtxw5Ylip1rtVRPykUAWvL9eitHTVBC+/2PbrLzlerxX0aoGq/MWHt272OXc4na1EypI7UqB4VCSWNZiHBDUqUgQ=\ntrusted comment: file:f.bin sha256:41d61e298a808c36aa7cdec253efef75f79e7db8d1d6ee615adbcaae1633cd12\nNulOpsYlXWaTEz5a59aNTX0YhTPpNWfAvPLHiXTgaQdEbDOczeok6ckMCIl1jQeOUD7ZAYKzkNXf96Kb8InYBQ==\n";
    const OTHER_FILE: &str = "untrusted comment: signature from minisign secret key\nRUSbZumEsE5Wtxw5Ylip1rtVRPykUAWvL9eitHTVBC+/2PbrLzlerxX0aoGq/MWHt272OXc4na1EypI7UqB4VCSWNZiHBDUqUgQ=\ntrusted comment: file:g.bin sha256:41d61e298a808c36aa7cdec253efef75f79e7db8d1d6ee615adbcaae1633cd12\nenNFcOCimn/v4U2cW3yHuqJK9ytna46A3n8U1d5g/UCW+Jk5JANi9vVHRu6cidd1/YPn3iwuFg15SVdUIqmLAw==\n";
    const OTHER_DIGEST: &str = "untrusted comment: signature from minisign secret key\nRUSbZumEsE5Wtxw5Ylip1rtVRPykUAWvL9eitHTVBC+/2PbrLzlerxX0aoGq/MWHt272OXc4na1EypI7UqB4VCSWNZiHBDUqUgQ=\ntrusted comment: file:f.bin sha256:2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881\nNN9FuTP3acnUWC1thVNhQJaxAHeYy9VoRrXYv+MOUQ58cn2zkPvHOVRhtGuCJc30XyqrLnSTedqB2YhqYi51Bg==\n";
    const LEGACY: &str = "untrusted comment: signature from minisign secret key\nRWSbZumEsE5WtxjnPJsjz2i+g956/adpxkGc7yF4lYIbXpC772U4r7vrg4TPuLqqznsnxPla+rxmfZo2QfTBIXZ2dCK9l0R6pAg=\ntrusted comment: file:f.bin sha256:41d61e298a808c36aa7cdec253efef75f79e7db8d1d6ee615adbcaae1633cd12\n9GNV7eiH6YB7WXumg4Gb2eONd1bbScVWAZMD1eL65jhLJTZolu3272jwvc7FJq+jn5TragmXGKBnSey65h2sBg==\n";
    const WRONG_KEY: &str = "untrusted comment: signature from minisign secret key\nRUTWLRGKLz1FstCOy8t8FbRz1BhWNtd6omaTq3JxHVibProdeOnQvRfrixLeZbf1oGmPW9h/wjwYJJhxx/me/4tgfXO9fQS5WA4=\ntrusted comment: file:f.bin sha256:41d61e298a808c36aa7cdec253efef75f79e7db8d1d6ee615adbcaae1633cd12\n8QiKTzgm93hSaERmGGe463gSaizjkfpB5TmIEM5cuaYaOXRfByIKtSuJXpu54pRt3/tZsgW+cQ7y46GlLVceBQ==\n";
    const NO_CLAIMS: &str = "untrusted comment: signature from minisign secret key\nRUSbZumEsE5Wtxw5Ylip1rtVRPykUAWvL9eitHTVBC+/2PbrLzlerxX0aoGq/MWHt272OXc4na1EypI7UqB4VCSWNZiHBDUqUgQ=\ntrusted comment: just words\npoyK/KhF45HCRpmAvP0wbv7QlLARfUFlThnE+s6bOy/B1fb0ufQsGfBnJXfzKhAm5trkPdReaJZWBmjMZR1QCA==\n";
    // The real index and signature of the official catalog.
    const OFFICIAL_INDEX: &[u8] = include_bytes!("fixtures/official-index.json");
    const OFFICIAL_SIGNATURE: &[u8] = include_bytes!("fixtures/official-index.json.minisig");

    fn key(text: &str) -> CatalogKey {
        CatalogKey::parse(text).unwrap()
    }

    fn check(signature: &str) -> Result<(), SignatureError> {
        verify_file(&key(KEY), BYTES, signature.as_bytes(), "f.bin", None)
    }

    #[test]
    fn a_prehashed_signature_of_the_file_passes() {
        assert_eq!(check(GOOD), Ok(()));
        let named = verify_file(&key(KEY), BYTES, GOOD.as_bytes(), "f.bin", Some(DIGEST));
        assert_eq!(named, Ok(()));
    }

    #[test]
    fn another_key_is_refused() {
        assert_eq!(
            verify_file(&key(OTHER_KEY), BYTES, GOOD.as_bytes(), "f.bin", None),
            Err(SignatureError::WrongKey)
        );
        assert_eq!(check(WRONG_KEY), Err(SignatureError::WrongKey));
    }

    #[test]
    fn a_legacy_signature_is_refused() {
        assert_eq!(check(LEGACY), Err(SignatureError::Legacy));
    }

    #[test]
    fn changed_bytes_are_refused() {
        let tampered = verify_file(
            &key(KEY),
            b"night blue byteS",
            GOOD.as_bytes(),
            "f.bin",
            None,
        );
        assert_eq!(tampered, Err(SignatureError::Invalid));
    }

    #[test]
    fn a_trusted_comment_changed_after_signing_is_refused() {
        let edited = GOOD.replace("file:f.bin", "file:g.bin");
        assert_eq!(check(&edited), Err(SignatureError::Invalid));
    }

    #[test]
    fn the_trusted_comment_must_name_the_file() {
        assert_eq!(check(OTHER_FILE), Err(SignatureError::WrongFile));
    }

    #[test]
    fn the_digest_is_compared_without_regard_to_case() {
        let upper = DIGEST.to_uppercase();
        let named = verify_file(&key(KEY), BYTES, GOOD.as_bytes(), "f.bin", Some(&upper));
        assert_eq!(named, Ok(()));
    }

    #[test]
    fn the_trusted_comment_must_carry_the_digest() {
        assert_eq!(check(OTHER_DIGEST), Err(SignatureError::WrongDigest));
        let named = verify_file(
            &key(KEY),
            BYTES,
            GOOD.as_bytes(),
            "f.bin",
            Some(&"0".repeat(64)),
        );
        assert_eq!(named, Err(SignatureError::WrongDigest));
    }

    #[test]
    fn a_trusted_comment_without_claims_is_refused() {
        assert_eq!(check(NO_CLAIMS), Err(SignatureError::Comment));
    }

    #[test]
    fn something_that_is_no_signature_is_malformed() {
        assert_eq!(check(""), Err(SignatureError::Malformed));
        assert_eq!(check("not a signature"), Err(SignatureError::Malformed));
        let binary = verify_file(&key(KEY), BYTES, &[0xff, 0xfe, 0x00], "f.bin", None);
        assert_eq!(binary, Err(SignatureError::Malformed));
    }

    #[test]
    fn only_mismatches_are_worth_a_second_download() {
        assert!(SignatureError::Invalid.is_mismatch());
        assert!(SignatureError::WrongFile.is_mismatch());
        assert!(SignatureError::WrongDigest.is_mismatch());
        for other in [
            SignatureError::Malformed,
            SignatureError::Legacy,
            SignatureError::WrongKey,
            SignatureError::Comment,
            SignatureError::NoFileName,
        ] {
            assert!(!other.is_mismatch());
        }
    }

    #[test]
    fn keys_are_checked_when_read() {
        assert_eq!(key(&format!("  {KEY}\n")).as_str(), KEY);
        for bad in [
            "",
            "   ",
            "RW",
            "not a key",
            "untrusted comment: x\nRWSbZumEsE5Wt2V7vh9CiH3DRp/bOQp8sIO/ExEj6/2PJQCw/qyKvdMc",
            &KEY[..KEY.len() - 4],
            &format!("{KEY}{KEY}{KEY}"),
        ] {
            assert_eq!(CatalogKey::parse(bad), Err(KeyError::Invalid), "{bad}");
        }
    }

    #[test]
    fn the_official_key_is_the_one_that_signs_the_official_index() {
        assert_eq!(
            OFFICIAL_KEY,
            "RWRrFYIGNQ1Y+v/sUvwHsMKR6MxtVZiBDS8+66dCgs1tIQ5BeO7kd9t5"
        );
        let official = CatalogKey::official();
        assert_eq!(
            verify_file(
                &official,
                OFFICIAL_INDEX,
                OFFICIAL_SIGNATURE,
                "index.json",
                None
            ),
            Ok(())
        );
        assert_eq!(
            verify_file(
                &key(KEY),
                OFFICIAL_INDEX,
                OFFICIAL_SIGNATURE,
                "index.json",
                None
            ),
            Err(SignatureError::WrongKey)
        );
    }
}

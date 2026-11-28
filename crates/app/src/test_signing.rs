//! Minisign signing for tests; the key pairs are made up here and sign nothing real.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use blake2::{Blake2b512, Digest};
use ed25519_compact::{KeyPair, Seed};
use sha2::Sha256;

pub(crate) struct TestKey {
    pair: KeyPair,
    id: [u8; 8],
}

fn sha256_hex(bytes: &[u8]) -> String {
    crate::auth::hex(&Sha256::digest(bytes))
}

impl TestKey {
    pub(crate) fn new(seed: u8) -> Self {
        Self {
            pair: KeyPair::from_seed(Seed::new([seed; 32])),
            id: [seed; 8],
        }
    }

    /// The base64 line a person pastes.
    pub(crate) fn public(&self) -> String {
        let mut bytes = b"Ed".to_vec();
        bytes.extend_from_slice(&self.id);
        bytes.extend_from_slice(self.pair.pk.as_ref());
        STANDARD.encode(bytes)
    }

    /// A prehashed signature of `bytes` whose trusted comment is `comment`.
    pub(crate) fn sign_with_comment(&self, bytes: &[u8], comment: &str, legacy: bool) -> Vec<u8> {
        let message = if legacy {
            bytes.to_vec()
        } else {
            Blake2b512::digest(bytes).to_vec()
        };
        let signature = self.pair.sk.sign(&message, None);
        let mut head = if legacy {
            b"Ed".to_vec()
        } else {
            b"ED".to_vec()
        };
        head.extend_from_slice(&self.id);
        head.extend_from_slice(signature.as_ref());
        let mut covered = signature.as_ref().to_vec();
        covered.extend_from_slice(comment.as_bytes());
        let global = self.pair.sk.sign(&covered, None);
        format!(
            "untrusted comment: test\n{}\ntrusted comment: {comment}\n{}\n",
            STANDARD.encode(head),
            STANDARD.encode(global.as_ref())
        )
        .into_bytes()
    }

    /// The signature a publisher makes: the file name and the digest of the file.
    pub(crate) fn sign(&self, bytes: &[u8], file: &str) -> Vec<u8> {
        let comment = format!("file:{file} sha256:{}", sha256_hex(bytes));
        self.sign_with_comment(bytes, &comment, false)
    }
}

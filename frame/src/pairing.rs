//! Turns the code on the screen into proof that both sides know it, without
//! ever sending it. See "How the pairing code works" in SPEC.md.

use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};

/// The keys of one pairing attempt.
pub struct Keys {
    home_assistant: [u8; 32],
    frame: [u8; 32],
}

/// Answers Home Assistant's SPAKE2 message with the frame's own. `None` if the
/// message isn't valid.
pub fn answer(code: &str, message: &[u8]) -> Option<(Keys, Vec<u8>)> {
    let (state, answer) = Spake2::<Ed25519Group>::start_b(
        &Password::new(code.as_bytes()),
        &Identity::new(b"home-assistant"),
        &Identity::new(b"frame"),
    );
    let secret = state.finish(message).ok()?;
    Some((Keys::from_secret(&secret), answer))
}

impl Keys {
    fn from_secret(secret: &[u8]) -> Self {
        let kdf = Hkdf::<Sha256>::new(None, secret);
        let key = |label: &[u8]| {
            let mut key = [0; 32];
            kdf.expand(label, &mut key)
                .expect("32 bytes is a valid length");
            key
        };
        Self {
            home_assistant: key(b"ha confirm"),
            frame: key(b"frame confirm"),
        }
    }

    /// Whether Home Assistant knows the code and both sides saw the same
    /// certificates. Compares in constant time.
    pub fn check(&self, proof: &[u8], ha_cert: &[u8], frame_cert: &[u8]) -> bool {
        mac(&self.home_assistant, ha_cert, frame_cert)
            .verify_slice(proof)
            .is_ok()
    }

    pub fn proof(&self, ha_cert: &[u8], frame_cert: &[u8]) -> Vec<u8> {
        let mac = mac(&self.frame, ha_cert, frame_cert);
        mac.finalize().into_bytes().to_vec()
    }
}

fn mac(key: &[u8; 32], ha_cert: &[u8], frame_cert: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length is valid");
    for cert in [ha_cert, frame_cert] {
        mac.update(&(cert.len() as u32).to_be_bytes());
        mac.update(cert);
    }
    mac
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Home Assistant's side.
    fn pair(ha_code: &str, frame_code: &str) -> (Keys, Keys) {
        let (state, message) = Spake2::<Ed25519Group>::start_a(
            &Password::new(ha_code.as_bytes()),
            &Identity::new(b"home-assistant"),
            &Identity::new(b"frame"),
        );
        let (frame, reply) = answer(frame_code, &message).unwrap();
        (Keys::from_secret(&state.finish(&reply).unwrap()), frame)
    }

    #[test]
    fn only_the_right_code_and_certificates_pass() {
        let ha_proof = |keys: &Keys| {
            mac(&keys.home_assistant, b"ha", b"frame")
                .finalize()
                .into_bytes()
        };
        let (ha, frame) = pair("012345", "012345");
        assert!(frame.check(&ha_proof(&ha), b"ha", b"frame"));
        assert!(!frame.check(&ha_proof(&ha), b"other", b"frame"));
        assert!(!frame.check(&ha_proof(&ha), b"ha", b"other"));
        // The lengths keep bytes from moving between the certificates.
        assert!(!frame.check(&ha_proof(&ha), b"haf", b"rame"));
        assert!(!frame.check(b"", b"ha", b"frame"));
        assert_eq!(ha.proof(b"ha", b"frame"), frame.proof(b"ha", b"frame"));
        // Neither side's proof can be sent back as the other's.
        assert!(!frame.check(&frame.proof(b"ha", b"frame"), b"ha", b"frame"));

        let (ha, frame) = pair("012346", "012345");
        assert!(!frame.check(&ha_proof(&ha), b"ha", b"frame"));
    }

    #[test]
    fn invalid_messages_are_refused() {
        for message in [&b""[..], b"A", &[0; 33], &[0xFF; 33], &[b'A'; 200]] {
            assert!(answer("012345", message).is_none());
        }
    }
}

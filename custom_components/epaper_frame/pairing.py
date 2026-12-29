"""Home Assistant's half of pairing. See "How the pairing code works" in SPEC.md.

Everything here is slow enough to need a background thread.
"""

import hmac
from datetime import UTC, datetime
from hashlib import sha256

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.kdf.hkdf import HKDF
from cryptography.x509.oid import NameOID
from spake2 import SPAKE2_A


def create_certificate() -> tuple[bytes, str]:
    """Create a certificate for one frame. Returns it in DER form, and its key."""
    key = ec.generate_private_key(ec.SECP256R1())
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Home Assistant")])
    certificate = (
        x509.CertificateBuilder()
        .subject_name(name)
        .issuer_name(name)
        .public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        # Neither side trusts the clock, so this only has to be long.
        .not_valid_before(datetime(2000, 1, 1, tzinfo=UTC))
        .not_valid_after(datetime(2099, 12, 31, tzinfo=UTC))
        .sign(key, hashes.SHA256())
    )
    pem = key.private_bytes(
        serialization.Encoding.PEM,
        serialization.PrivateFormat.PKCS8,
        serialization.NoEncryption(),
    )
    return certificate.public_bytes(serialization.Encoding.DER), pem.decode()


class CodeExchange:
    """Proves to the frame that the user typed the code on its screen."""

    def __init__(self, code: str) -> None:
        """Prepare the first message."""
        self._spake = SPAKE2_A(code.encode(), idA=b"home-assistant", idB=b"frame")
        self.message: bytes = self._spake.start()
        self._secret = b""

    def finish(self, reply: bytes) -> None:
        """Use the frame's message. Raises ValueError if it isn't valid."""
        try:
            self._secret = self._spake.finish(reply)
        except Exception as err:  # The library has many kinds of error.
            raise ValueError("invalid pairing message") from err

    def proof(self, own: bytes, frame: bytes) -> bytes:
        """Home Assistant's proof, over both certificates in DER form."""
        return self._mac(b"ha confirm", own, frame)

    def check(self, proof: bytes, own: bytes, frame: bytes) -> bool:
        """Whether the frame's proof is right."""
        return hmac.compare_digest(proof, self._mac(b"frame confirm", own, frame))

    def _mac(self, label: bytes, own: bytes, frame: bytes) -> bytes:
        kdf = HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=label)
        message = b"".join(len(c).to_bytes(4, "big") + c for c in (own, frame))
        return hmac.digest(kdf.derive(self._secret), message, sha256)

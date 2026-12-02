"""Sign an ES256 JWT's signing input with KMS (message-type DIGEST), then verify it with PyJWT and `cryptography`,
neither of which talks to the emulator. Run from the prototype dir after probe-all.sh has made out/kms_key.txt and out/kms_pub.der."""
import base64, json, hashlib, subprocess
import jwt
from cryptography.hazmat.primitives.serialization import load_der_public_key
from cryptography.hazmat.primitives.asymmetric import ec, utils
from cryptography.hazmat.primitives import hashes
b64 = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=")
key = open("out/kms_key.txt").read().strip()
hdr = b64(json.dumps({"alg": "ES256", "typ": "JWT", "kid": "zt-1"}).encode())
pl = b64(json.dumps({"iss": "zt-broker", "sub": "t1", "scope": "connect", "exp": 4102444800}).encode())
signing_input = hdr + b"." + pl
digest = hashlib.sha256(signing_input).digest()
out = subprocess.check_output(["aws", "kms", "sign", "--key-id", key, "--message-type", "DIGEST", "--signing-algorithm", "ECDSA_SHA_256",
                               "--message", "fileb:///dev/stdin", "--query", "Signature", "--output", "text"], input=digest)
der_sig = base64.b64decode(out.strip())
r, s = utils.decode_dss_signature(der_sig)
token = (signing_input + b"." + b64(r.to_bytes(32, "big") + s.to_bytes(32, "big"))).decode()  # JWS wants raw r||s; KMS returns DER
pub = load_der_public_key(open("out/kms_pub.der", "rb").read())
print("PyJWT verify:", jwt.decode(token, pub, algorithms=["ES256"], options={"verify_exp": False}))
pub.verify(der_sig, digest, ec.ECDSA(utils.Prehashed(hashes.SHA256())))
print("cryptography verify of the DER signature over the digest: ok")
try:
    jwt.decode(token[:-4] + "AAAA", pub, algorithms=["ES256"], options={"verify_exp": False}); print("tampered token: ACCEPTED (bad)")
except Exception as e:
    print("tampered token rejected:", type(e).__name__)

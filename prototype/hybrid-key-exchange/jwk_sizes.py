# PROTOTYPE. What the larger keys cost where a 32-byte X25519 JWK is today, in bytes of
# compact JSON. "ML-KEM-768" as an `alg` is a placeholder: no JOSE algorithm of that name
# is registered. The claims' values are made up, at plausible lengths.
import base64, hashlib, json

def b64(b): return base64.urlsafe_b64encode(b).rstrip(b"=").decode()
def js(v): return json.dumps(v, separators=(",", ":"))

okp = {"kty": "OKP", "crv": "X25519", "x": b64(bytes(32))}
akp = {"kty": "AKP", "alg": "ML-KEM-768", "pub": b64(bytes(1184))}
tp = lambda k, names: b64(hashlib.sha256(js({n: k[n] for n in sorted(names)}).encode()).digest())
jkt = tp(akp, ["alg", "kty", "pub"])

print("raw public key bytes: X25519 32; ML-KEM-768 1184; a tunnel's or a client's pair 1216")
print(f"X25519 JWK (today): {len(js(okp))}")
print(f"ML-KEM-768 JWK (kty AKP): {len(js(akp))}")
print(f"both JWKs: {len(js(okp)) + len(js(akp))}")
print(f"RFC 7638 SHA-256 thumbprint of the ML-KEM JWK: {len(jkt)} characters")

claims = {"aud": "tunnel-0123456789abcdef", "service": "app", "sub": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
          "cnf": {"jwk": okp}, "protocol": "Noise_IK_25519_ChaChaPoly_SHA256", "exp": 1796800000}
header = {"alg": "ES256", "kid": "k" * 36, "typ": "JWT"}
def jwt(c): return len(b64(js(header).encode())) + 1 + len(b64(js(c).encode())) + 1 + len(b64(bytes(64)))
hybrid = dict(claims, protocol="Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256")
variants = [
    ("grant, today", claims),
    ("grant, hybrid protocol, cnf as today (X25519 alone)", hybrid),
    # RFC 7800 lets `cnf` name one key, and sends a further one to another claim.
    ("grant, hybrid, X25519 in cnf and the ML-KEM JWK beside it", dict(hybrid, cnf_kem={"jwk": akp})),
    ("grant, hybrid, X25519 in cnf and ML-KEM by thumbprint", dict(hybrid, cnf_kem={"jkt": jkt})),
]
print()
print(f"{'':58}{'JWT':>6}{'message 1':>11}")
for name, c in variants:
    # message 1: ekem ciphertext 1088, e 32+1184, s 48+1200, the payload and its tag.
    first = 96 + jwt(c) if c is claims else 1088 + 32 + 1184 + 48 + 1200 + jwt(c) + 16
    print(f"{name:58}{jwt(c):>6}{first:>11}")

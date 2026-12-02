"""Verify the emulator-issued Cognito tokens against the JWKS the emulator serves (PyJWT). Usage: verify_cognito.py <pool id>"""
import json, sys, ssl, os, jwt
ep = os.environ["AWS_ENDPOINT_URL"]; pool = sys.argv[1]
ctx = ssl.create_default_context(cafile=os.environ["AWS_CA_BUNDLE"])
client = jwt.PyJWKClient(f"{ep}/{pool}/.well-known/jwks.json", ssl_context=ctx)
def check(label, tok):
    h = jwt.get_unverified_header(tok)
    key = client.get_signing_key_from_jwt(tok)
    c = jwt.decode(tok, key.key, algorithms=["RS256"], issuer=f"{ep}/{pool}", options={"verify_aud": False})
    print(f"{label}: header alg={h['alg']} typ={h.get('typ')}; verifies against the served JWKS; claims:",
          {k: v for k, v in c.items() if k not in ("sub", "jti", "origin_jti", "client_id", "auth_time", "iat", "exp", "username", "iss")} | {"token_use": c["token_use"]})
check("client_credentials access token", json.load(open("out/m2m.json"))["access_token"])
check("AdminInitiateAuth access token", json.load(open("out/adminauth.json"))["AuthenticationResult"]["AccessToken"])

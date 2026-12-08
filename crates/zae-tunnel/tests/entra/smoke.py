#!/usr/bin/env python3
"""Linux: python3 smoke.py /path/to/zae-tunnel. Uses only loopback and synthetic credentials."""

import base64
import hashlib
import http.client
import http.server
import json
import os
from pathlib import Path
import socketserver
import ssl
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import parse_qsl, urlencode, urlsplit

GOOD = "tunnel.zeroae.com"
COPY = "copy.invalid"
MS = "login.microsoftonline.com"
TENANT = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
API = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"
CLIENT = "cccccccc-cccc-cccc-cccc-cccccccccccc"
AUTHORITY = f"https://{MS}/{TENANT}"
TOKEN = f"/{TENANT}/oauth2/v2.0/token"
KEYS = f"/{TENANT}/discovery/v2.0/keys"
SCRIPT = Path(__file__).resolve()


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def scope(host):
    return f"api://{API}/broker.{host}"


def browser(address):
    url = urlsplit(address)
    assert url.scheme == "https" and url.netloc == MS
    assert url.path == f"/{TENANT}/oauth2/v2.0/authorize"
    form = dict(parse_qsl(url.query))
    assert form["client_id"] == CLIENT and form["code_challenge_method"] == "S256"
    callback = urlsplit(form["redirect_uri"])
    assert (callback.scheme, callback.hostname, callback.path) == (
        "http",
        "localhost",
        "/entra/callback",
    )
    Path(os.environ["SMOKE_AUTHORIZATION"]).write_text(json.dumps(form))
    conn = http.client.HTTPConnection("127.0.0.1", callback.port, timeout=5)
    conn.request(
        "GET",
        callback.path
        + "?"
        + urlencode({"code": "fixture-code", "state": form["state"]}),
        headers={"Host": callback.netloc},
    )
    conn.getresponse().read()
    conn.close()


def smoke(binary, folder):
    def openssl(*args, data=None):
        return subprocess.run(
            ["openssl", *args], input=data, cwd=folder, capture_output=True, check=True
        ).stdout

    # Trust this CA only in the CLI subprocess. The proxy cannot connect upstream.
    openssl(
        "req",
        "-new",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        "1",
        "-subj",
        "/CN=CLI fixture CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
    )
    openssl(
        "req",
        "-new",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-subj",
        "/CN=CLI fixture",
        "-keyout",
        "leaf.key",
        "-out",
        "leaf.csr",
    )
    (folder / "ext").write_text(
        "subjectAltName=" + ",".join("DNS:" + h for h in [GOOD, COPY, MS])
    )
    openssl(
        "x509",
        "-req",
        "-in",
        "leaf.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "1",
        "-extfile",
        "ext",
        "-out",
        "leaf.pem",
    )
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(folder / "leaf.pem", folder / "leaf.key")

    openssl("genrsa", "-out", "signer.key", "2048")
    modulus = (
        openssl("rsa", "-in", "signer.key", "-noout", "-modulus")
        .decode()
        .strip()
        .split("=")[1]
    )
    key = {
        "kty": "RSA",
        "kid": "fixture",
        "alg": "RS256",
        "n": b64(bytes.fromhex(modulus)),
        "e": "AQAB",
    }
    authorization = folder / "authorization.json"
    bad_endpoint = None
    wrong_signature = False
    requested_host = GOOD
    advertised_host = GOOD
    signed_scope = "broker." + GOOD
    requests = []
    issued = set()
    errors = []

    def issue():
        claims = {
            "iss": AUTHORITY + "/v2.0",
            "tid": TENANT,
            "ver": "2.0",
            "aud": API,
            "azp": CLIENT,
            "scp": signed_scope,
            "exp": int(time.time()) + 3600,
            "oid": "dddddddd-dddd-dddd-dddd-dddddddddddd",
            "preferred_username": "fixture@example.invalid",
        }
        signed = ".".join(
            b64(json.dumps(v).encode())
            for v in [{"kid": "fixture", "alg": "RS256"}, claims]
        )
        to_sign = b"bad signature" if wrong_signature else signed.encode()
        jwt = (
            signed
            + "."
            + b64(openssl("dgst", "-sha256", "-sign", "signer.key", data=to_sign))
        )
        issued.add(jwt)
        return jwt

    def answer(host, path, headers, body):
        bearer = headers.get("Authorization")
        requests.append((host, path, bool(bearer)))
        if path == "/.well-known/zae-tunnel" and host in (GOOD, COPY):
            assert bearer is None
            doc = {
                "entra": {"tenant_id": TENANT, "api_id": API, "client_id": CLIENT},
                "scope": scope(advertised_host if host == COPY else GOOD),
                "client_id": CLIENT,
                "addresses": ["https://" + host],
                "authorization_server": {
                    "issuer": AUTHORITY + "/v2.0",
                    "jwks_uri": "https://" + MS + KEYS,
                    "authorization_endpoint": AUTHORITY + "/oauth2/v2.0/authorize",
                    "token_endpoint": "https://" + MS + TOKEN,
                    "response_types_supported": ["code"],
                    "token_endpoint_auth_methods_supported": ["none"],
                    "code_challenge_methods_supported": ["S256"],
                },
            }
            if bad_endpoint:
                doc["authorization_server"][bad_endpoint] = AUTHORITY + "/wrong"
            return doc
        if host == MS and path == KEYS:
            return {"keys": [key]}
        if host == MS and path == TOKEN:
            form = dict(parse_qsl(body.decode()))
            expected = {scope(requested_host), "openid", "profile", "offline_access"}
            assert form["client_id"] == CLIENT and "client_secret" not in form
            assert set(form["scope"].split()) == expected
            if form["grant_type"] == "authorization_code":
                opened = json.loads(authorization.read_text())
                assert set(opened["scope"].split()) == expected
                assert (
                    b64(hashlib.sha256(form["code_verifier"].encode()).digest())
                    == opened["code_challenge"]
                )
                assert (
                    form["code"] == "fixture-code"
                    and form["redirect_uri"] == opened["redirect_uri"]
                )
            else:
                assert (
                    form["grant_type"] == "refresh_token"
                    and form["refresh_token"] == "fixture-refresh"
                )
            return {
                "token_type": "Bearer",
                "access_token": issue(),
                "refresh_token": "fixture-refresh",
                "scope": form["scope"],
                "expires_in": 3600,
            }
        if host == GOOD and path == "/tunnels":
            assert bearer and bearer.removeprefix("Bearer ") in issued
            return {"tunnels": []}
        raise AssertionError(f"unexpected request to {host}{path}")

    class Endpoint(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            try:
                body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                result = answer(self.headers["Host"], self.path, self.headers, body)
                self.send_response(200)
            except Exception as error:
                errors.append(error)
                result = {}
                self.send_response(500)
            data = json.dumps(result).encode()
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(data)

        do_POST = do_GET

        def log_message(self, *args):
            pass

    class Loopback(socketserver.StreamRequestHandler):
        def handle(self):
            # Consume only the CONNECT headers. The TLS client waits for the 200.
            method, authority, _ = self.rfile.readline(8192).split()
            assert method == b"CONNECT" and authority.decode() in [
                h + ":443" for h in (GOOD, COPY, MS)
            ]
            while self.rfile.readline(8192).strip():
                pass
            self.wfile.write(b"HTTP/1.1 200 Connection established\r\n\r\n")
            with tls.wrap_socket(self.connection, server_side=True) as conn:
                Endpoint(conn, self.client_address, self.server)

    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Loopback) as proxy:
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        proxy_url = f"http://127.0.0.1:{proxy.server_address[1]}"
        env = {
            "PATH": os.environ["PATH"],
            "HOME": str(folder),
            "SSL_CERT_FILE": str(folder / "ca.pem"),
            "ZAE_TUNNEL_CONFIG_DIR": str(folder / "config"),
            "ZAE_TUNNEL_BROWSER": str(SCRIPT),
            "SMOKE_AUTHORIZATION": str(authorization),
            "HTTPS_PROXY": proxy_url,
            "HTTP_PROXY": proxy_url,
            "NO_PROXY": "127.0.0.1,localhost",
        }

        def cli(*args, success=True):
            process = subprocess.run(
                [binary, *args], env=env, capture_output=True, text=True, timeout=20
            )
            if errors:
                raise errors[0]
            assert (process.returncode == 0) == success, (
                args,
                process.stdout,
                process.stderr,
            )
            return process.stdout + process.stderr

        assert "Signed in" in cli("auth", "login", GOOD)
        assert "fixture@example.invalid" in cli("auth", "whoami")
        cli("list")
        assert (GOOD, "/tunnels", True) in requests
        calls = requests.count((GOOD, "/tunnels", True))
        wrong_signature = True
        cli("list", GOOD, success=False)
        wrong_signature = False
        signed_scope += " broker." + COPY
        cli("list", GOOD, success=False)
        assert requests.count((GOOD, "/tunnels", True)) == calls
        authorization.unlink()
        requested_host = COPY
        cli("auth", "login", COPY, success=False)
        assert not authorization.exists()  # Copied scope rejected before the browser.
        advertised_host = COPY
        for bad_endpoint in (
            "issuer",
            "authorization_endpoint",
            "token_endpoint",
            "jwks_uri",
            "revocation_endpoint",
            "logout_endpoint",
        ):
            cli("auth", "login", COPY, success=False)
            assert not authorization.exists()
        bad_endpoint = None
        signed_scope = "broker." + GOOD
        cli("auth", "login", COPY, success=False)
        # Correct hostile permission requested, but the signed grant was for GOOD.
        assert authorization.exists()
        assert not any(host == COPY and bearer for host, _, bearer in requests)
        requested_host = GOOD
        brokers = json.loads(cli("auth", "whoami", "--json"))["brokers"]
        assert [b["broker"] for b in brokers] == ["https://" + GOOD]
        before_logout = len(requests)
        assert "Signed out" in cli("auth", "logout")
        assert "no broker" in cli("auth", "whoami", success=False)
        assert len(requests) == before_logout
        assert not any(
            b"fixture-refresh" in f.read_bytes()
            for f in (folder / "config").rglob("*")
            if f.is_file()
        )
        proxy.shutdown()


if __name__ == "__main__":
    if "SMOKE_AUTHORIZATION" in os.environ and sys.argv[1].startswith("https://"):
        browser(sys.argv[1])
    else:
        with tempfile.TemporaryDirectory() as directory:
            smoke(str(Path(sys.argv[1]).resolve(strict=True)), Path(directory))
        print(
            "Entra bare-host login, whoami, list, scope isolation and local logout passed."
        )

"""Linux smoke test: python3 iam_login.py /path/to/zae-tunnel. Requires OpenSSL."""

import hashlib
import hmac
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

HOST = "tunnel.zeroae.com"
REGION = "eu-west-1"
OLD_HOST = f"abcde12345.execute-api.{REGION}.amazonaws.com"
ARN = "arn:aws:sts::111122223333:assumed-role/owners/alice"
DOCUMENT = "/.well-known/zae-tunnel"


def check_signature(headers, method, path, payload):
    algorithm, parameters = headers["Authorization"].split(" ", 1)
    assert algorithm == "AWS4-HMAC-SHA256"
    params = dict(part.split("=", 1) for part in parameters.split(", "))
    access_key, scope = params["Credential"].split("/", 1)
    date = headers["x-amz-date"]
    assert access_key == "fixture-id"
    assert scope == f"{date[:8]}/{REGION}/execute-api/aws4_request"
    assert headers["x-amz-security-token"] == "fixture-token"
    names = params["SignedHeaders"].split(";")
    assert {"host", "x-amz-date", "x-amz-security-token"}.issubset(names)
    assert "fixture-secret" not in str(headers)
    canonical = "\n".join([
        method, path, "", "".join(f"{k}:{headers[k]}\n" for k in names),
        ";".join(names), hashlib.sha256(payload).hexdigest(),
    ])
    key = b"AWS4fixture-secret"
    for part in scope.split("/"):
        key = hmac.digest(key, part.encode(), "sha256")
    to_sign = "\n".join([algorithm, date, scope, hashlib.sha256(canonical.encode()).hexdigest()])
    assert params["Signature"] == hmac.new(key, to_sign.encode(), hashlib.sha256).hexdigest()


class Broker(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, answer):
        data = json.dumps(answer).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def redirect(self):
        self.send_response(307)
        self.send_header("Location", "https://other.example/forwarded")
        self.end_headers()

    def do_GET(self):
        host = self.headers["Host"]
        assert host in (HOST, OLD_HOST)
        self.server.calls.append((host, self.path))
        if self.path == DOCUMENT:
            assert "Authorization" not in self.headers
            assert "x-amz-security-token" not in self.headers
            if self.server.mode == "metadata-redirect":
                return self.redirect()
            metadata = {"authentication": "aws_iam", "addresses": [f"https://{host}"]}
            if host == HOST:
                metadata["region"] = REGION
            if self.server.mode == "mixed-mode":
                metadata["oidc"] = {"issuer": "https://wrong.example"}
            if self.server.mode == "unknown-auth":
                metadata["authentication"] = "unknown"
            if self.server.mode == "invalid-region":
                metadata["region"] = "other.example/path"
            return self.reply(200, metadata)
        check_signature(self.headers, "GET", self.path, b"")
        if self.server.mode == "signed-redirect":
            return self.redirect()
        if self.path == "/whoami":
            return self.reply(200, {"arn": ARN})
        assert self.path == "/tunnels"
        self.reply(200, {"tunnels": []})

    def do_POST(self):
        assert self.headers["Host"] == HOST and self.path == "/tunnels"
        payload = self.rfile.read(int(self.headers["Content-Length"]))
        check_signature(self.headers, "POST", self.path, payload)
        assert json.loads(payload) == {"name": "desk"}
        self.server.calls.append((HOST, self.path))
        self.reply(201, {"name": "desk", "code": "zt1_fixture", "expires_in": 600})


class Proxy(socketserver.StreamRequestHandler):
    # Terminate CONNECT locally. Never resolve the hostname or open an outbound socket.
    def handle(self):
        method, address, _version = self.rfile.readline().decode().split()
        assert method == "CONNECT" and address in (HOST + ":443", OLD_HOST + ":443"), address
        while self.rfile.readline().strip():
            pass
        self.wfile.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        self.wfile.flush()
        with self.server.tls.wrap_socket(self.connection, server_side=True) as stream:
            Broker(stream, self.client_address, self.server)


class LocalApi(socketserver.ThreadingTCPServer):
    def handle_error(self, request, client_address):
        self.errors.append(repr(sys.exc_info()[1]))
        super().handle_error(request, client_address)


def certificates(folder):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=folder, capture_output=True, check=True)

    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=Fixture CA", "-keyout", "ca.key", "-out", "ca.pem",
            "-addext", "basicConstraints=critical,CA:TRUE")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=" + HOST,
            "-keyout", "server.key", "-out", "server.csr")
    (folder / "ext").write_text(
        f"basicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:{HOST},DNS:{OLD_HOST}\n"
    )
    openssl("x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "1", "-extfile", "ext", "-out", "server.pem")
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(folder / "server.pem", folder / "server.key")
    return tls


def exercise(binary, folder, api):
    profile = folder / "credentials"
    profile.write_text("[fixture]\naws_access_key_id=fixture-id\naws_secret_access_key=fixture-secret\naws_session_token=fixture-token\n")
    config = folder / "tunnel"
    env = {
        "HOME": str(folder), "PATH": os.environ["PATH"], "ZAE_TUNNEL_CONFIG_DIR": str(config),
        "AWS_PROFILE": "fixture", "AWS_REGION": "us-west-2", "AWS_SHARED_CREDENTIALS_FILE": str(profile),
        "AWS_EC2_METADATA_DISABLED": "true", "SSL_CERT_FILE": str(folder / "ca.pem"),
        "HTTPS_PROXY": f"http://127.0.0.1:{api.server_address[1]}",
        "ZAE_TUNNEL_BROWSER": str(folder / "no-browser"),
    }

    def run(*args, success=True):
        result = subprocess.run([binary, *args], env=env, capture_output=True, text=True, timeout=15)
        assert (result.returncode == 0) == success, (args, result.stdout, result.stderr)
        assert "fixture-secret" not in result.stdout + result.stderr
        return result.stdout

    # Each failure begins with an empty configuration and must leave it that way.
    for mode in ["metadata-redirect", "invalid-region", "unknown-auth", "mixed-mode", "signed-redirect"]:
        api.mode = mode
        api.calls.clear()
        run("auth", "login", HOST, success=False)
        assert not (config / "brokers.json").exists()
        if mode != "signed-redirect":
            assert api.calls == [(HOST, DOCUMENT)]
        else:
            assert (HOST, "/whoami") in api.calls

    # The hostname used to use browser login. A failed replacement keeps the
    # previous login intact; a successful IAM login removes the old local token.
    origin = f"https://{HOST}"
    tokens = config / "sign-in"
    tokens.mkdir(parents=True, exist_ok=True)
    old_token = tokens / f"https_{HOST}.json"
    saved = json.dumps({"issuer":"old", "token_endpoint":"old", "client_id":"old", "refresh_token":"old"})
    old_token.write_text(saved)
    registry = config / "brokers.json"
    before = json.dumps({"default":origin, "signed_in":[origin]})
    registry.write_text(before)
    api.mode = "signed-redirect"
    run("auth", "login", success=False)
    assert old_token.read_text() == saved and registry.read_text() == before

    api.mode = "iam"
    api.calls.clear()
    run("auth", "login", "tunnel.zeroae.com")
    assert api.calls == [(HOST, DOCUMENT), (HOST, "/whoami")]
    assert not old_token.exists() and json.loads(registry.read_text())["iam"] == [origin]
    run("auth", "login")
    assert ARN in run("auth", "whoami")
    run("list", "--json")
    assert "zt1_fixture" in run("create", "desk")
    run("auth", "logout")
    assert not (config / "brokers.json").exists()

    # State written by the original IAM CLI: the origin alone and no saved signing region.
    old = f"https://{OLD_HOST}"
    (config / "brokers.json").write_text(json.dumps({"default": old, "signed_in": [old], "iam": [old]}))
    assert ARN in run("auth", "whoami")
    run("auth", "login")
    run("auth", "logout")
    assert not api.errors, api.errors


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as home, LocalApi(("127.0.0.1", 0), Proxy) as api:
        folder = Path(home)
        api.tls = certificates(folder)
        api.calls, api.errors = [], []
        threading.Thread(target=api.serve_forever, daemon=True).start()
        try:
            exercise(Path(sys.argv[1]).resolve(), folder, api)
        finally:
            api.shutdown()
    print("IAM bare-host login, signed operations, re-login, logout and legacy state passed")

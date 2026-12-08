#!/usr/bin/env python3
"""Register the GitHub App for one deployed broker, on the owner's machine."""
import argparse
import hmac
import html
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import re
import secrets
import sys
import time
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import Request, urlopen
import webbrowser


def manifest(name, callback, local):
    return {
        "name": name,
        "url": "https://github.com/zeroae/zae-tunnel",
        "public": False,
        "redirect_url": local + "/registered",
        "callback_urls": [callback],
        "hook_attributes": {"url": "https://example.invalid/unused", "active": False},
        "default_permissions": {"members": "read"},
        "default_events": [],
        "request_oauth_on_install": False,
    }


def convert(code):
    if not re.fullmatch(r"[a-zA-Z0-9_-]{1,256}", code):
        raise ValueError("invalid conversion code")
    request = Request("https://api.github.com/app-manifests/" + code + "/conversions",
                      method="POST", headers={"Accept": "application/vnd.github+json",
                      "User-Agent": "zae-tunnel-setup", "X-GitHub-Api-Version": "2022-11-28"})
    with urlopen(request, timeout=15) as response:
        return json.load(response)


def registration(app, org, callback):
    if (app.get("permissions") not in ({"members": "read"}, {"members": "read", "metadata": "read"}) or
            app.get("events") != [] or app["owner"]["type"] != "Organization" or
            app["owner"]["login"].lower() != org.lower() or
            not re.fullmatch(r"[a-zA-Z0-9_-]+", app["slug"]) or
            not app["client_id"] or not app["client_secret"]):
        raise ValueError("unexpected App")
    return {"organization": org, "callback": callback, "slug": app["slug"],
            "client_id": app["client_id"], "client_secret": app["client_secret"]}


def install(record, org, callback):
    if (record.get("organization", "").lower() != org.lower() or
            record.get("callback") != callback or not record.get("client_id") or
            not record.get("client_secret") or not re.fullmatch(r"[a-zA-Z0-9_-]+", record.get("slug", ""))):
        raise ValueError("existing secret belongs to a different registration")
    return "https://github.com/apps/" + record["slug"] + "/installations/new"


def run(org, callback, name, read, create, exchange=convert, open_page=webbrowser.open):
    existing = read()
    if existing is not None:
        return install(existing, org, callback)

    state = secrets.token_urlsafe(32)
    start_path = "/" + secrets.token_urlsafe(24)
    deadline = time.monotonic() + 900
    stored = None
    pending = None

    class Browser(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass  # Request lines contain the manifest conversion code.

        def show(self, status, body):
            self.send_response(status)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("Content-Security-Policy", "default-src 'none'; form-action https://github.com; frame-ancestors 'none'")
            self.end_headers()
            self.wfile.write(body.encode())

        def do_GET(self):
            nonlocal stored, pending
            url = urlsplit(self.path)
            if self.headers.get("Host") != local.removeprefix("http://"):
                return self.show(403, "Invalid host.")
            if url.path == start_path:
                action = "https://github.com/organizations/" + org + "/settings/apps/new?" + urlencode({"state": state})
                form = html.escape(json.dumps(manifest(name, callback, local)), quote=True)
                return self.show(200, f'<form method="post" action="{action}"><input type="hidden" name="manifest" value="{form}"><button>Register the private GitHub App for {html.escape(org)}</button></form>')
            if url.path != "/registered":
                return self.show(404, "Unknown page.")
            q = parse_qs(url.query)
            if (time.monotonic() >= deadline or len(q.get("state", [])) != 1 or
                    not hmac.compare_digest(q["state"][0].encode(), state.encode()) or len(q.get("code", [])) != 1):
                return self.show(403, "Invalid or expired registration state.")
            try:
                if pending is None:
                    pending = registration(exchange(q["code"][0]), org, callback)
                create(pending)
                stored = pending
            except Exception as error:
                # Keep the converted credential in memory for a retry even though the
                # conversion code has been consumed. Exception text can contain secrets.
                print(f"Registration incomplete ({type(error).__name__}).", file=sys.stderr)
                return self.show(503, "Registration incomplete. Check the terminal and reload this page to retry while setup is running.")
            self.show(200, "App credentials stored. Return to the terminal to install the App.")

    with HTTPServer(("127.0.0.1", 0), Browser) as server:
        server.timeout = 1
        local = f"http://127.0.0.1:{server.server_port}"
        print("Open on this machine:", local + start_path, flush=True)
        open_page(local + start_path)
        while stored is None and time.monotonic() < deadline:
            server.handle_request()
    if stored is None:
        raise TimeoutError("registration timed out")
    return install(stored, org, callback)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deployment", required=True, help="construct ID in lowercase")
    parser.add_argument("--region", required=True)
    parser.add_argument("--profile")
    parser.add_argument("--app-name", required=True, help="globally unique GitHub App name")
    args = parser.parse_args()
    if not re.fullmatch("[a-z0-9]+(-[a-z0-9]+)*", args.deployment):
        parser.error("invalid deployment ID")
    import boto3
    aws = boto3.Session(profile_name=args.profile, region_name=args.region)
    functions = aws.client("lambda")
    secrets_manager = aws.client("secretsmanager")
    function_name = "zae-tunnel-" + args.deployment + "-github"
    callback = functions.get_function_url_config(FunctionName=function_name)["FunctionUrl"].rstrip("/") + "/github/callback"
    config = functions.get_function_configuration(FunctionName=function_name)
    env = config["Environment"]["Variables"]
    secret_name = env["SECRET_ID"]
    org = env["ORGANIZATION"]
    if secret_name != "zae-tunnel-" + args.deployment + "/github-app" or not re.fullmatch("[a-zA-Z0-9-]+", org):
        raise ValueError("unexpected deployment configuration")
    print(f"Organization {org}, Lambda {config['FunctionArn']}, secret {secret_name}, callback {callback}")

    def read():
        try:
            return json.loads(secrets_manager.get_secret_value(SecretId=secret_name)["SecretString"])
        except secrets_manager.exceptions.ResourceNotFoundException:
            return None

    def create(value):
        # Create-only also protects simultaneous runs. A lost success response can
        # be retried with the identical record without replacing another App.
        try:
            secrets_manager.create_secret(Name=secret_name, SecretString=json.dumps(value))
        except secrets_manager.exceptions.ResourceExistsException:
            if read() != value:
                raise

    install_url = run(org, callback, args.app_name, read, create)
    print(f"Install the App on {org} and approve Members (read): {install_url}")
    webbrowser.open(install_url)


if __name__ == "__main__":
    try:
        main()
    except Exception as failure:
        sys.exit(f"Setup stopped ({type(failure).__name__}). See the GitHub App setup instructions.")

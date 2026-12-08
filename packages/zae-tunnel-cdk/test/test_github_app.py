"""Owner bootstrap, with a loopback browser and in-memory provider and secret."""
import html
import json
from pathlib import Path
import queue
import re
import sys
import threading
import unittest
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import urlopen

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "setup"))
import github_app

ORG = "acme"
CALLBACK = "https://issuer.example/github/callback"
APP = {"owner": {"type": "Organization", "login": ORG}, "slug": "acme-tunnel",
       "client_id": "public-id", "client_secret": "private", "pem": "unused-key",
       "webhook_secret": "unused-hook", "permissions": {"metadata": "read", "members": "read"}, "events": []}
INSTALL = "https://github.com/apps/acme-tunnel/installations/new"


class Setup(unittest.TestCase):
    def test_owner_flow_rejects_forged_state_and_retries_storage_without_reconverting(self):
        opened, finished = queue.Queue(), queue.Queue()
        converted, written = [], []

        def exchange(code):
            converted.append(code)
            return APP

        def create(record):
            written.append(record)
            if len(written) == 1:
                raise OSError("storage unavailable")

        def start():
            finished.put(github_app.run(ORG, CALLBACK, "acme-tunnel", lambda: None,
                                        create, exchange, opened.put))

        thread = threading.Thread(target=start, daemon=True)
        thread.start()
        address = opened.get(timeout=5)
        local = "http://" + urlsplit(address).netloc
        with urlopen(address, timeout=5) as response:
            form = response.read().decode()
        action = html.unescape(re.search('action="([^"]+)"', form)[1])
        state = parse_qs(urlsplit(action).query)["state"][0]
        self.assertEqual(action.split("?")[0], "https://github.com/organizations/acme/settings/apps/new")
        manifest = json.loads(html.unescape(re.search('name="manifest" value="([^"]+)"', form)[1]))
        self.assertFalse(manifest["public"])
        self.assertEqual(manifest["callback_urls"], [CALLBACK])
        self.assertEqual(manifest["redirect_url"], local + "/registered")
        self.assertEqual(manifest["default_permissions"], {"members": "read"})
        self.assertFalse(manifest["hook_attributes"]["active"])
        url = local + "/registered?"
        with self.assertRaises(HTTPError) as denied:
            urlopen(url + "code=dummy&state=forged", timeout=5)
        self.assertEqual(denied.exception.code, 403)
        self.assertEqual(converted, [])
        honest = url + urlencode({"state": state, "code": "temporary"})
        with self.assertRaises(HTTPError) as unavailable:
            urlopen(honest, timeout=5)
        self.assertEqual(unavailable.exception.code, 503)
        with urlopen(honest, timeout=5) as response:
            self.assertNotIn(b"private", response.read())
        self.assertEqual(finished.get(timeout=5), INSTALL)
        self.assertEqual(converted, ["temporary"])
        self.assertEqual(written[0], written[1])
        self.assertEqual(set(written[1]), {"client_id", "client_secret", "slug", "organization", "callback"})

    def test_matching_registration_resumes_at_installation(self):
        saved = github_app.registration(APP, ORG, CALLBACK)
        def unexpected(*args):
            self.fail("existing registration opened another manifest or changed its secret")
        self.assertEqual(github_app.run(ORG, CALLBACK, "app", lambda: saved, unexpected, unexpected, unexpected), INSTALL)

    def test_different_owner_or_callback_cannot_activate(self):
        for org in ("another", ""):
            with self.assertRaises(ValueError):
                github_app.registration(APP, org, CALLBACK)
        with self.assertRaises(ValueError):
            github_app.registration({**APP, "permissions": {"members": "write"}}, ORG, CALLBACK)
        saved = github_app.registration(APP, ORG, CALLBACK)
        with self.assertRaises(ValueError):
            github_app.install(saved, ORG, "https://another.example/github/callback")


if __name__ == "__main__":
    unittest.main()

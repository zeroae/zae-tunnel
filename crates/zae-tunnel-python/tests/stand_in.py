"""The stand-in for a deployment and a device that the tests run against: the program of
``crates/zae-tunnel/examples/stand_in.rs``, at the path in ``ZAE_TUNNEL_STAND_IN``
(``scripts/test-python.sh`` builds it). Its tunnel is ``home``, with the services
``echo`` and ``http`` to the test app."""

from __future__ import annotations

import json
import os
import subprocess
from typing import Any


class StandIn:
    def __init__(self) -> None:
        program = os.environ.get("ZAE_TUNNEL_STAND_IN")
        if not program:
            raise RuntimeError("ZAE_TUNNEL_STAND_IN names no program: run scripts/test-python.sh")
        self._process = subprocess.Popen(
            [program],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        started = json.loads(self._line())
        self.broker: str = started["broker"]
        self.token: str = started["token"]
        self.nobody: str = started["nobody"]

    def _line(self) -> str:
        assert self._process.stdout is not None
        line = self._process.stdout.readline()
        if not line:
            raise RuntimeError("the stand-in ended")
        return line.strip()

    def ask(self, command: str) -> str:
        assert self._process.stdin is not None
        self._process.stdin.write(command + "\n")
        self._process.stdin.flush()
        answer = self._line()
        if answer.startswith("error: "):
            raise RuntimeError(answer)
        return answer

    def counts(self) -> dict[str, int]:
        return json.loads(self.ask("counts"))

    def drop_connections(self) -> None:
        self.ask("drop")

    def end_sessions(self) -> None:
        self.ask("end")

    def refuse(self, path: str, status: int, answer: dict[str, Any]) -> None:
        self.ask(f"refuse {path} {status} {json.dumps(answer, separators=(',', ':'))}")

    def protocols(self, *names: str) -> None:
        """The tunnel's agent reports these encryption protocols, the one it prefers first,
        and a session gets the first that its client offers."""
        self.ask("protocols " + " ".join(names))

    def require(self, encryption: str) -> None:
        """Requires ``hybrid`` or ``any`` of the tunnel's sessions, as ``zae-tunnel set
        --encryption`` does at its device: its agent reports and accepts those protocols."""
        self.ask(f"require {encryption}")

    def grants(self, protocol: str) -> None:
        """The broker grants this encryption protocol from now on, whatever the agent
        reported, as a broker that someone else controls may."""
        self.ask(f"grants {protocol}")

    def signed_in_outside(self, folder: str) -> str:
        """Another broker, at an issuer outside the deployment whose broker document names
        no client id, and a sign-in to it that the command line kept in its configuration
        folder ``folder``. Returns the broker's URL."""
        return json.loads(self.ask(f"outside {folder}"))["broker"]

    def renewed(self) -> dict[str, Any]:
        """What that broker's issuer was last asked for a token (``grant_type`` and
        ``client_id``), and the ``access_token`` it last gave."""
        return json.loads(self.ask("renewed"))

    def stop(self) -> None:
        assert self._process.stdin is not None
        self._process.stdin.close()
        try:
            self._process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self._process.kill()
            self._process.wait()
        assert self._process.stdout is not None
        self._process.stdout.close()

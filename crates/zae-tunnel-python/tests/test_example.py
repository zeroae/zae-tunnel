"""The Python example (``examples/python/example.py``), against the stand-in, with a
client of its person's in place of the command line's sign-in."""

from __future__ import annotations

import asyncio
import importlib.util
import pathlib
import unittest

import zae_tunnel

from stand_in import StandIn

EXAMPLE = pathlib.Path(__file__).parents[3] / "examples" / "python" / "example.py"


def example():
    spec = importlib.util.spec_from_file_location("example", EXAMPLE)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Example(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.stand_in = StandIn()
        self.addCleanup(self.stand_in.stop)

    async def test_it_echoes_through_connect_and_listen_over_one_session(self) -> None:
        token = self.stand_in.token
        async with zae_tunnel.Client(self.stand_in.broker, lambda: token) as client:
            lines = await asyncio.wait_for(example().run(client, "home", "echo"), 60)

        self.assertEqual(
            lines,
            [
                "connect: 65536 bytes sent and received back",
                "listen: 127.0.0.1 on a port the system picked",
                "listen: 65536 bytes sent and received back",
            ],
        )
        counts = self.stand_in.counts()
        self.assertEqual((counts["sessions"], counts["terminated"]), (1, 1))


if __name__ == "__main__":
    unittest.main()

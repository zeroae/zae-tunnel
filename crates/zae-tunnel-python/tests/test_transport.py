"""asyncio's reader and writer over a stream, with a stand-in for the native one."""

from __future__ import annotations

import asyncio
import unittest

import zae_tunnel
from zae_tunnel._transport import open_streams


class Native:
    """A stream whose read fails once it is told to, and whose close waits to be let
    go, as one waits for a read or a write that the native client is cancelling."""

    def __init__(self) -> None:
        self.failed: asyncio.Future[bytes] = asyncio.get_running_loop().create_future()
        self.let_go = asyncio.Event()
        self.written: list[bytes] = []

    async def read(self, most: int) -> bytes:
        return await self.failed

    async def write(self, data: bytes) -> None:
        self.written.append(data)

    async def shutdown(self) -> None:
        pass

    async def close(self) -> None:
        await self.let_go.wait()


class Transport(unittest.IsolatedAsyncioTestCase):
    async def test_once_the_stream_fails_drain_raises_its_error_at_once(self) -> None:
        native = Native()
        reader, writer = open_streams(native, {}, 2**16)

        native.failed.set_exception(zae_tunnel.SessionLost("gone"))
        for _ in range(5):
            await asyncio.sleep(0)
        writer.write(b"after")

        # The native stream is not let go yet.
        with self.assertRaises(zae_tunnel.SessionLost):
            await asyncio.wait_for(writer.drain(), 1)
        with self.assertRaises(zae_tunnel.SessionLost):
            await asyncio.wait_for(reader.read(), 1)
        self.assertEqual(native.written, [])
        native.let_go.set()

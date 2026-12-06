"""The Python example: listen and connect under asyncio, to the test app's ``echo``
through a service of a tunnel.

    python example.py <broker> <tunnel> <service>

It signs in as the command line left it (``zae-tunnel auth login <broker>``, in the folder
that ``ZAE_TUNNEL_CONFIG_DIR`` names when it is set). Over one session it has bytes
echoed through a stream that ``Client.connect`` opens, and then through a connection to
a port that ``Client.listen`` opens, and prints what came back. It exits with 1 when
what came back is not what it sent, and prints an error by its name.
"""

from __future__ import annotations

import asyncio
import hashlib
import sys

import zae_tunnel

# What it sends each way: more than one message of the session's.
PAYLOAD = bytes(range(256)) * 256


async def echoed(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> bool:
    """Whether what is sent comes back as it was sent, while it is sent."""

    async def send() -> None:
        writer.write(PAYLOAD)
        await writer.drain()

    _, received = await asyncio.gather(send(), reader.readexactly(len(PAYLOAD)))
    writer.close()
    await writer.wait_closed()
    return hashlib.sha256(received).digest() == hashlib.sha256(PAYLOAD).digest()


async def run(client: zae_tunnel.Client, tunnel: str, service: str) -> list[str]:
    """Has bytes echoed through a stream and then through a port, and says how each
    went. Raises when what came back is not what was sent."""
    lines = []

    reader, writer = await client.connect(tunnel, service)
    if not await echoed(reader, writer):
        raise RuntimeError("what came back through the stream is not what was sent")
    lines.append(f"connect: {len(PAYLOAD)} bytes sent and received back")

    async with await client.listen(tunnel, service) as listener:
        lines.append(f"listen: {listener.host} on a port the system picked")
        reader, writer = await asyncio.open_connection(*listener.address)
        if not await echoed(reader, writer):
            raise RuntimeError("what came back through the port is not what was sent")
    lines.append(f"listen: {len(PAYLOAD)} bytes sent and received back")
    return lines


async def main(broker: str, tunnel: str, service: str) -> int:
    sign_in = zae_tunnel.SignIn(broker)
    try:
        async with zae_tunnel.Client(broker, sign_in.access_token) as client:
            for line in await run(client, tunnel, service):
                print(line, flush=True)
    except (zae_tunnel.Error, RuntimeError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 4:
        print("usage: python example.py <broker> <tunnel> <service>", file=sys.stderr)
        sys.exit(2)
    sys.exit(asyncio.run(main(*sys.argv[1:])))

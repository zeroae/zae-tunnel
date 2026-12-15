"""zae-tunnel's client for Python, under asyncio: it reaches a local port on a device
through a tunnel in your own AWS account.

A :class:`Client` takes the broker's URL and a function that returns a current access
token. It **connects** to a service of a tunnel, which gives asyncio's own
``StreamReader`` and ``StreamWriter`` to the app on the device, and it **listens** on a port
of this machine that leads to a service, for software that knows nothing of any tunnel.
It lists its person's tunnels and their services. It is the Rust client, and does what
that does: one session for each tunnel, paid for once, kept through a network that
drops for a while, and a fresh one after a session that was lost.

Its errors are the exceptions of :mod:`zae_tunnel.errors`, under the same names as in
Rust. That module says how an app tells :class:`CapReached`, a limit of the deployment's,
from :class:`Busy`, AWS's own, and what it does with each.

::

    import asyncio, zae_tunnel

    async def main():
        sign_in = zae_tunnel.SignIn(BROKER)  # as `zae-tunnel auth login` left it
        async with zae_tunnel.Client(BROKER, sign_in.access_token) as client:
            reader, writer = await client.connect("home", "echo")
            writer.write(b"hello")
            print(await reader.readexactly(5))

    asyncio.run(main())
"""

from __future__ import annotations

import asyncio
import inspect
import json
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from typing import Union

from . import _native
from ._transport import open_streams
from .errors import (
    Error,
    SignInNeeded,
    BrokerUnreachable,
    SignOutIncomplete,
    NameTaken,
    InvalidName,
    CapReached,
    Busy,
    TunnelOffline,
    NoSuchService,
    Refused,
    PortUnavailable,
    TooManyStreams,
    SessionLost,
)

__all__ = [
    "Client",
    "Encryption",
    "Listener",
    "Tunnel",
    "Service",
    "SignIn",
    "AccessTokenFunction",
    "Error",
    "SignInNeeded",
    "BrokerUnreachable",
    "SignOutIncomplete",
    "NameTaken",
    "InvalidName",
    "CapReached",
    "Busy",
    "TunnelOffline",
    "NoSuchService",
    "Refused",
    "PortUnavailable",
    "TooManyStreams",
    "SessionLost",
]

#: A function that returns a current access token, as it is or as an awaitable.
AccessTokenFunction = Callable[[], Union[str, Awaitable[str]]]


@dataclass(frozen=True)
class Encryption:
    """How a session is encrypted between the client and the tunnel's agent: its encryption
    protocol, which the broker chose from what both ends have, the agent's preference
    first. A stream's writer gives it, as ``writer.get_extra_info("encryption")``.

    ``protocol`` is the protocol's name, as ``Noise_IK_25519_ChaChaPoly_SHA256``.
    ``hybrid`` says whether it has a hybrid key exchange, which keeps what the session
    carries unreadable to someone who records it and later breaks X25519, for as long as
    ML-KEM holds (ADR-0003-001, decision 2). A client has no setting that requires one: a
    program that needs it reads it before it sends anything, and sends nothing over a
    session without it. ``str()`` of one is the protocol's name, with ``(hybrid)`` after
    one that has a hybrid key exchange.
    """

    protocol: str
    hybrid: bool

    def __str__(self) -> str:
        return f"{self.protocol} (hybrid)" if self.hybrid else self.protocol


@dataclass(frozen=True)
class Service:
    """One named local target that a tunnel leads to: a host and port on the device."""

    name: str
    host: str
    port: int


@dataclass(frozen=True)
class Tunnel:
    """A tunnel of the person's, with its services as its device last reported them.
    ``code_expires_in`` is the seconds left to use its registration code while no device has
    registered it, and ``None`` once one has."""

    name: str
    services: tuple[Service, ...]
    code_expires_in: int | None = None


class Listener:
    """A port of this machine that leads to a service, until it is closed, or until the
    program keeps no reference to it. What was connected before goes on.

    **Any program on the machine can use the port**, whoever runs it, and reaches the
    app on the device as the client's person: see :meth:`Client.listen`.
    """

    def __init__(self, native: _native.Listener) -> None:
        self._native = native

    @property
    def host(self) -> str:
        """Where it listens: ``127.0.0.1``."""
        return self._native.host

    @property
    def port(self) -> int:
        return self._native.port

    @property
    def address(self) -> tuple[str, int]:
        """The host and the port, as ``asyncio.open_connection`` takes them."""
        return (self.host, self.port)

    def close(self) -> None:
        """Takes no more connections. What was connected goes on."""
        self._native.close()

    async def __aenter__(self) -> Listener:
        return self

    async def __aexit__(self, *_: object) -> None:
        self.close()

    def __repr__(self) -> str:
        return f"Listener({self.host}:{self.port})"


class Client:
    """A person's client of one broker. It holds no AWS credentials.

    ``broker`` is the broker's ``https`` URL, with no path. ``access_token`` is called,
    with nothing, each time a token is needed, so it returns the one it holds while that
    is current: a ``str``, or an awaitable of one, as an ``async def`` gives. What it
    raises is the error of the call that needed the token: one of
    :mod:`zae_tunnel.errors` as it is, and anything else as :class:`SignInNeeded`. It
    runs on the event loop of the client's last call. Nothing is sent before a call
    needs it.

    The client uses one session for each tunnel, however many streams to however many
    of its services it has. It starts the session for the first of them, and keeps it
    through a network that drops for a while or a machine that sleeps, until it is
    closed or the program ends. After a session that was lost the next stream gets a
    fresh one. Use it within ``async with``, or :meth:`close` it, so that its sessions
    end on purpose.
    """

    def __init__(self, broker: str, access_token: AccessTokenFunction) -> None:
        if not callable(access_token):
            raise TypeError("access_token is a function that returns a token")

        async def token() -> str:
            value = access_token()
            if inspect.isawaitable(value):
                value = await value
            if not isinstance(value, str):
                raise SignInNeeded("the access token function gave no text")
            return value

        self._native = _native.Client(broker, token)

    @property
    def broker(self) -> str:
        """The broker's URL."""
        return self._native.broker

    async def connect(
        self, tunnel: str, service: str, *, limit: int = 2**16
    ) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
        """Opens a stream to a service of a tunnel, by their names, in the client's
        session to the tunnel, which it starts if there is none.

        The stream is open once the agent has let the client in and has the broker's
        grant for the service. Whether the agent knows the service shows on the stream:
        a read raises :class:`Refused`. A read, and ``drain``, raise
        :class:`SessionLost` when the session is over. What was written still goes out
        once the writer is closed. ``limit`` is the reader's, as in
        ``asyncio.open_connection``. The writer's ``get_extra_info("encryption")`` is the
        session's :class:`Encryption`.
        """
        native = await self._native.connect(tunnel, service)
        protocol, hybrid = native.encryption
        extra = {"peername": (tunnel, service), "encryption": Encryption(protocol, hybrid)}
        return open_streams(native, extra, limit)

    async def listen(
        self,
        tunnel: str,
        service: str,
        *,
        port: int = 0,
        on_error: Callable[[Error], object] | None = None,
    ) -> Listener:
        """Opens a port of this machine, at ``127.0.0.1``, that leads to a service of a
        tunnel, by their names, for software that cannot open a stream itself. Each
        connection to the port gets a stream of its own, in the client's session to the
        tunnel. The port is one that the system picks, unless ``port`` names one.

        **Any program on the machine can use the port**, whoever runs it, and reaches
        the app on the device as this client's person. The port asks for no password: if
        the app is not for everybody on the machine, the app has to ask.

        The broker is asked whether the person has the service, and what they do not
        have fails at once. That starts no session, which the first connection does if
        there is none. On an error the connection is reset, and ``on_error`` is called
        with the exception, on the event loop. The listener goes on, for as long as the
        program keeps the :class:`Listener`.
        """
        if not 0 <= port <= 65535:
            raise PortUnavailable(f"{port} is no port")
        native = await self._native.listen(tunnel, service, port, on_error)
        return Listener(native)

    async def tunnels(self) -> list[Tunnel]:
        """The person's tunnels, each with its services as its device last reported them."""
        listed = json.loads(await self._native.tunnels())
        return [
            Tunnel(
                name=tunnel["name"],
                services=tuple(
                    Service(name=it["name"], host=it["host"], port=it["port"])
                    for it in tunnel["services"]
                ),
                code_expires_in=tunnel.get("code_expires_in"),
            )
            for tunnel in listed
        ]

    async def close(self) -> None:
        """Ends each session that this client has, with what its streams hold: the agent
        is told, and the broker ends it. It returns once that is done, within 10
        seconds, and nothing can be opened from then on."""
        await self._native.close()

    async def __aenter__(self) -> Client:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()

    def __repr__(self) -> str:
        return f"Client({self.broker!r})"


class SignIn:
    """Our own sign-in, as the command line keeps it: ``zae-tunnel auth login <broker>``
    signs a person in, and this gives a current access token of that sign-in, renewed as
    it needs to be. Its :meth:`access_token` is a token function for :class:`Client`.
    It renews as the command line does, as the command line's client document
    (``https://zeroae.github.io/zae-tunnel/oauth/cli.json``) where the broker publishes
    no client id of its own.

    ``folder`` is the command line's configuration folder; by default it is where
    ``zae-tunnel`` finds it, which ``ZAE_TUNNEL_CONFIG_DIR`` names when it is set.
    """

    def __init__(self, broker: str, folder: str | None = None) -> None:
        self._native = _native.SignIn(broker, folder)

    async def access_token(self) -> str:
        """A current access token. Nobody is asked anything: where nobody is signed in,
        it raises :class:`SignInNeeded`."""
        return await self._native.access_token()

"""What an app sees through the package, under asyncio: the Rust client's driver and
the agent's joined, with a broker that stands in for a deployment's (``stand_in``)."""

from __future__ import annotations

import asyncio
import socket
import tempfile
import unittest

import zae_tunnel
from zae_tunnel import errors

from stand_in import StandIn

# How long what is to happen may take.
PATIENCE = 20

# The encryption protocols, as a grant names them (ADR-0003-001, decision 6).
FIRST = "Noise_IK_25519_ChaChaPoly_SHA256"
HYBRID = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256"


class Joined(unittest.IsolatedAsyncioTestCase):
    """A stand-in, and a client of its person's."""

    def setUp(self) -> None:
        self.stand_in = StandIn()
        self.addCleanup(self.stand_in.stop)

    async def asyncSetUp(self) -> None:
        self.client = self.new_client()

    async def asyncTearDown(self) -> None:
        await asyncio.wait_for(self.client.close(), PATIENCE)

    def new_client(self, token: object = None) -> zae_tunnel.Client:
        given = self.stand_in.token
        return zae_tunnel.Client(self.stand_in.broker, token or (lambda: given))

    async def echo(
        self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter, data: bytes
    ) -> bytes:
        writer.write(data)
        await writer.drain()
        return await asyncio.wait_for(reader.readexactly(len(data)), PATIENCE)

    async def until(self, what: str, so) -> None:
        async def becomes() -> None:
            while not so(self.stand_in.counts()):
                await asyncio.sleep(0.02)

        try:
            await asyncio.wait_for(becomes(), PATIENCE)
        except asyncio.TimeoutError:
            self.fail(f"not {what}: {self.stand_in.counts()}")


class Connect(Joined):
    async def test_connect_returns_asyncios_reader_and_writer_to_the_app_on_the_device(self) -> None:
        reader, writer = await self.client.connect("home", "echo")

        self.assertIsInstance(reader, asyncio.StreamReader)
        self.assertIsInstance(writer, asyncio.StreamWriter)
        self.assertEqual(await self.echo(reader, writer, b"hello"), b"hello")
        # The other end of each way is its own.
        writer.write_eof()
        self.assertEqual(await asyncio.wait_for(reader.read(), PATIENCE), b"")
        writer.close()
        await writer.wait_closed()

    async def test_a_megabyte_crosses_both_ways_at_once(self) -> None:
        reader, writer = await self.client.connect("home", "echo")
        sent = bytes(range(251)) * 4200

        async def send() -> None:
            writer.write(sent)
            await writer.drain()

        _, received = await asyncio.wait_for(
            asyncio.gather(send(), reader.readexactly(len(sent))), PATIENCE
        )

        self.assertEqual(received, sent)
        writer.close()


class Encryption(Joined):
    async def test_a_stream_says_the_encryption_protocol_of_its_session(self) -> None:
        # An agent of this release, which lists the second protocol first; one that lists the
        # first first, as before the written review; and one whose tunnel requires the
        # hybrid key exchange.
        for reported, encryption, printed in [
            ((HYBRID, FIRST), zae_tunnel.Encryption(HYBRID, hybrid=True), f"{HYBRID} (hybrid)"),
            ((FIRST, HYBRID), zae_tunnel.Encryption(FIRST, hybrid=False), FIRST),
            ((HYBRID,), zae_tunnel.Encryption(HYBRID, hybrid=True), f"{HYBRID} (hybrid)"),
        ]:
            self.stand_in.protocols(*reported)
            client = self.new_client()

            reader, writer = await client.connect("home", "echo")

            self.assertEqual(await self.echo(reader, writer, b"hello"), b"hello")
            self.assertEqual(writer.get_extra_info("encryption"), encryption)
            self.assertEqual(str(encryption), printed)
            writer.close()
            await asyncio.wait_for(client.close(), PATIENCE)

    async def test_a_tunnel_that_requires_the_hybrid_key_exchange_takes_no_session_without_it(
        self,
    ) -> None:
        self.stand_in.require("hybrid")

        reader, writer = await self.client.connect("home", "echo")

        self.assertEqual(await self.echo(reader, writer, b"hello"), b"hello")
        self.assertEqual(writer.get_extra_info("encryption"), zae_tunnel.Encryption(HYBRID, hybrid=True))
        writer.close()

        # A broker that grants the first protocol all the same gets no session from the
        # tunnel's agent, which accepts the second alone.
        self.stand_in.grants(FIRST)
        with self.assertRaises(zae_tunnel.Error):
            await self.new_client().connect("home", "echo")

    async def test_a_tunnel_that_shares_no_encryption_protocol_is_refused_with_which_end_to_update(
        self,
    ) -> None:
        # One of a later release's, which this client does not have.
        self.stand_in.protocols("Noise_XXhfs_25519+MLKEM1024_ChaChaPoly_SHA256")

        with self.assertRaises(zae_tunnel.Refused) as raised:
            await self.client.connect("home", "echo")

        self.assertEqual(
            str(raised.exception),
            "refused: protocol unsupported: the tunnel requires an encryption protocol that "
            "this client does not have: update this client",
        )
        # A program tells the refusals apart by their names alone.
        self.assertEqual(raised.exception.refusal, "protocol unsupported")

        # Raised again by a token function, it keeps its name and its words.
        refused = raised.exception

        def again() -> str:
            raise refused

        with self.assertRaises(zae_tunnel.Refused) as raised_again:
            await self.new_client(again).connect("home", "echo")
        self.assertEqual(str(raised_again.exception), str(refused))


class Listen(Joined):
    async def test_listen_opens_a_port_of_this_machine_and_starts_no_session_until_a_connection(
        self,
    ) -> None:
        async with await self.client.listen("home", "echo") as listener:
            self.assertEqual(listener.host, "127.0.0.1")
            self.assertNotEqual(listener.port, 0)
            counts = self.stand_in.counts()
            self.assertEqual((counts["checked"], counts["sessions"]), (1, 0))

            reader, writer = await asyncio.open_connection(*listener.address)
            self.assertEqual(await self.echo(reader, writer, b"through a port"), b"through a port")
            writer.close()

        self.assertEqual(self.stand_in.counts()["sessions"], 1)

    async def test_a_closed_listener_takes_no_more_connections(self) -> None:
        listener = await self.client.listen("home", "echo")
        listener.close()

        # The port is let go once the runtime has ended what accepted on it.
        async def refused() -> None:
            while True:
                try:
                    _, writer = await asyncio.open_connection(*listener.address)
                except OSError:
                    return
                writer.close()
                await asyncio.sleep(0.01)

        await asyncio.wait_for(refused(), PATIENCE)

    async def test_listen_takes_the_port_the_app_names_and_says_when_it_is_taken(self) -> None:
        taken = socket.socket()
        taken.bind(("127.0.0.1", 0))
        taken.listen()
        port = taken.getsockname()[1]

        with self.assertRaises(zae_tunnel.PortUnavailable) as raised:
            await self.client.listen("home", "echo", port=port)
        self.assertIn(f"127.0.0.1:{port}", str(raised.exception))

        taken.close()
        async with await self.client.listen("home", "echo", port=port) as listener:
            self.assertEqual(listener.port, port)

    async def test_a_connection_the_device_refuses_is_reported_to_on_error(self) -> None:
        reported: asyncio.Queue[zae_tunnel.Error] = asyncio.Queue()
        listener = await self.client.listen("home", "ghost", on_error=reported.put_nowait)

        reader, writer = await asyncio.open_connection(*listener.address)
        writer.write(b"anyone?")
        try:
            await asyncio.wait_for(reader.read(), PATIENCE)
        except ConnectionError:
            pass
        error = await asyncio.wait_for(reported.get(), PATIENCE)

        self.assertIsInstance(error, zae_tunnel.Refused)
        self.assertEqual(error.reason, "service unknown")
        writer.close()
        listener.close()


class Sessions(Joined):
    async def test_one_session_carries_every_stream_to_the_tunnel(self) -> None:
        listener = await self.client.listen("home", "echo")
        streams = [await self.client.connect("home", "echo") for _ in range(2)]
        streams.append(await asyncio.open_connection(*listener.address))
        streams.append(await self.client.connect("home", "http"))

        for number, (reader, writer) in enumerate(streams[:3]):
            data = f"stream {number}".encode()
            self.assertEqual(await self.echo(reader, writer, data), data)

        self.assertEqual(self.stand_in.counts()["sessions"], 1)
        for _, writer in streams:
            writer.close()
        listener.close()

    async def test_a_dropped_connection_resumes_and_the_stream_goes_on(self) -> None:
        reader, writer = await self.client.connect("home", "echo")
        self.assertEqual(await self.echo(reader, writer, b"before"), b"before")

        self.stand_in.drop_connections()
        await self.until("resumed", lambda counts: counts["resumed"] >= 1)

        self.assertEqual(await self.echo(reader, writer, b"after"), b"after")
        self.assertEqual(self.stand_in.counts()["sessions"], 1)
        writer.close()

    async def test_a_lost_session_is_session_lost_and_the_next_stream_has_a_fresh_one(
        self,
    ) -> None:
        reader, writer = await self.client.connect("home", "echo")
        self.assertEqual(await self.echo(reader, writer, b"before"), b"before")

        self.stand_in.end_sessions()

        with self.assertRaises(zae_tunnel.SessionLost) as raised:
            await asyncio.wait_for(reader.read(), PATIENCE)
        self.assertEqual(raised.exception.name, "session lost")
        with self.assertRaises(zae_tunnel.SessionLost):
            writer.write(b"more")
            await writer.drain()
        writer.close()

        reader, writer = await self.client.connect("home", "echo")
        self.assertEqual(await self.echo(reader, writer, b"fresh"), b"fresh")
        self.assertEqual(self.stand_in.counts()["sessions"], 2)
        writer.close()

    async def test_closing_the_client_ends_its_session(self) -> None:
        async with self.new_client() as client:
            reader, writer = await client.connect("home", "echo")
            self.assertEqual(await self.echo(reader, writer, b"hello"), b"hello")

        self.assertEqual(self.stand_in.counts()["terminated"], 1)
        with self.assertRaises(zae_tunnel.Error):
            await client.connect("home", "echo")


class Tokens(Joined):
    async def test_the_token_function_is_plain_or_async_and_called_when_a_token_is_needed(
        self,
    ) -> None:
        calls = []
        token = self.stand_in.token

        def plain() -> str:
            calls.append("plain")
            return token

        async def awaited() -> str:
            await asyncio.sleep(0)
            calls.append("async")
            return token

        for function in (plain, awaited):
            client = self.new_client(function)
            self.assertEqual(calls.count(function is plain and "plain" or "async"), 0)
            reader, writer = await client.connect("home", "echo")
            self.assertEqual(await self.echo(reader, writer, b"hello"), b"hello")
            writer.close()
            await client.close()

        self.assertIn("plain", calls)
        self.assertIn("async", calls)

    async def test_what_the_token_function_raises_is_the_error_of_the_call(self) -> None:
        def nobody_signed_in() -> str:
            raise zae_tunnel.SignInNeeded("the app's session ended")

        def broken() -> str:
            raise ValueError("no token here")

        async def no_text() -> object:
            return 42

        client = self.new_client(nobody_signed_in)
        with self.assertRaises(zae_tunnel.SignInNeeded) as raised:
            await client.connect("home", "echo")
        self.assertEqual(raised.exception.reason, "the app's session ended")

        for function, words in [(broken, "ValueError: no token here"), (no_text, "no text")]:
            client = self.new_client(function)
            with self.assertRaises(zae_tunnel.SignInNeeded) as raised:
                await client.listen("home", "echo")
            self.assertIn(words, raised.exception.reason)

        # A token the broker does not take.
        nobody = self.stand_in.nobody
        client = self.new_client(lambda: nobody)
        with self.assertRaises(zae_tunnel.SignInNeeded):
            await client.connect("home", "echo")
        self.assertEqual(self.stand_in.counts()["sessions"], 0)


class Errors(Joined):
    async def test_the_errors_are_exceptions_under_the_names_they_have_in_rust(self) -> None:
        # Each class, as `Error::name` gives its name in the Rust client.
        names = {
            "SignInNeeded": "sign-in needed",
            "BrokerUnreachable": "broker unreachable",
            "SignOutIncomplete": "sign-out incomplete",
            "NameTaken": "name taken",
            "InvalidName": "invalid name",
            "CapReached": "cap reached",
            "Busy": "busy",
            "TunnelOffline": "tunnel offline",
            "NoSuchService": "no such service",
            "Refused": "refused",
            "PortUnavailable": "port unavailable",
            "TooManyStreams": "too many streams",
            "SessionLost": "session lost",
        }
        self.assertEqual(set(errors.__all__) - {"Error"}, set(names))
        for class_name, name in names.items():
            error = getattr(zae_tunnel, class_name)
            self.assertTrue(issubclass(error, zae_tunnel.Error), class_name)
            self.assertEqual(error.name, name)

    async def test_what_the_broker_answers_is_raised_by_its_name(self) -> None:
        cases = [
            (503, {"error": "tunnel_offline", "message": "the device is off"}, zae_tunnel.TunnelOffline),
            (503, {"error": "busy", "message": "AWS says no"}, zae_tunnel.Busy),
            (404, {"error": "no_such_service", "message": "none"}, zae_tunnel.NoSuchService),
        ]
        for status, answer, error in cases:
            self.stand_in.refuse("/sessions", status, answer)
            with self.assertRaises(error) as raised:
                await self.client.connect("home", "echo")
            self.assertEqual(raised.exception.reason, answer["message"])
            self.assertEqual(str(raised.exception), f"{error.name}: {answer['message']}")

        answer = {"error": "cap_reached", "message": "ten at once", "retry_after": 7}
        self.stand_in.refuse("/sessions", 429, answer)
        with self.assertRaises(zae_tunnel.CapReached) as raised:
            await self.client.connect("home", "echo")
        self.assertEqual(raised.exception.retry_after, 7.0)

        self.stand_in.refuse("/check", 404, {"error": "no_such_service", "message": "none"})
        with self.assertRaises(zae_tunnel.NoSuchService):
            await self.client.listen("home", "echo")

    async def test_a_service_the_device_does_not_know_is_refused_on_the_stream(self) -> None:
        reader, writer = await self.client.connect("home", "ghost")

        with self.assertRaises(zae_tunnel.Refused) as raised:
            await asyncio.wait_for(reader.read(), PATIENCE)
        self.assertEqual(raised.exception.reason, "service unknown")
        self.assertEqual(str(raised.exception), "refused: service unknown")
        writer.close()

    async def test_names_that_are_none_and_brokers_that_are_not_there(self) -> None:
        for tunnel, service in [("", "echo"), ("My Home", "echo"), ("home", "a/b")]:
            with self.assertRaises(zae_tunnel.InvalidName):
                await self.client.connect(tunnel, service)
        self.assertEqual(self.stand_in.counts()["sessions"], 0)

        with self.assertRaises(zae_tunnel.BrokerUnreachable):
            zae_tunnel.Client("ftp://broker.example", lambda: "token")
        nothing_there = socket.socket()
        nothing_there.bind(("127.0.0.1", 0))
        port = nothing_there.getsockname()[1]
        client = zae_tunnel.Client(f"http://127.0.0.1:{port}", lambda: "token")
        with self.assertRaises(zae_tunnel.BrokerUnreachable):
            await client.listen("home", "echo")
        nothing_there.close()


class Management(Joined):
    async def test_it_lists_the_tunnels_and_their_services(self) -> None:
        tunnels = await self.client.tunnels()

        self.assertEqual([tunnel.name for tunnel in tunnels], ["home"])
        (home,) = tunnels
        self.assertEqual([service.name for service in home.services], ["echo", "http"])
        for service in home.services:
            self.assertEqual(service.host, "127.0.0.1")
            self.assertIsInstance(service.port, int)
        self.assertIsNone(home.code_expires_in)
        self.assertEqual(self.stand_in.counts()["sessions"], 0)

    async def test_it_offers_no_other_management_call(self) -> None:
        offered = {name for name in dir(zae_tunnel.Client) if not name.startswith("_")}

        self.assertEqual(offered, {"broker", "connect", "listen", "tunnels", "close"})


class SignIn(unittest.IsolatedAsyncioTestCase):
    async def test_a_sign_in_that_nobody_made_asks_for_one(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            sign_in = zae_tunnel.SignIn("https://broker.example", folder)
            with self.assertRaises(zae_tunnel.SignInNeeded):
                await sign_in.access_token()

    async def test_it_renews_a_sign_in_the_command_line_kept_at_an_issuer_outside_the_deployment(
        self,
    ) -> None:
        """The broker's document names no client id, and the issuer takes client documents:
        the sign-in renews as the command line's own client document, as the command line
        signed in (spec #360, decisions 49, 51, 54 and 56, and user story 50)."""
        stand_in = StandIn()
        self.addCleanup(stand_in.stop)
        with tempfile.TemporaryDirectory() as folder:
            broker = stand_in.signed_in_outside(folder)
            sign_in = zae_tunnel.SignIn(broker, folder)

            token = await asyncio.wait_for(sign_in.access_token(), PATIENCE)

        renewed = stand_in.renewed()
        self.assertEqual(renewed["grant_type"], "refresh_token")
        self.assertEqual(renewed["client_id"], "https://zeroae.github.io/zae-tunnel/oauth/cli.json")
        self.assertEqual(token, renewed["access_token"])


if __name__ == "__main__":
    unittest.main()

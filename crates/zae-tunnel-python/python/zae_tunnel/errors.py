"""The errors of every client, under the same names in every language.

Each is an exception whose class is the Rust client's name for it, as
``SessionLost`` is ``Error::SessionLost``, and whose ``name`` is the name it has in
words, as ``"session lost"``. Each holds its ``reason``, in words for a person; none
holds a token. ``str()`` of one is its name and its reason: ``session lost: ...``.

Two of the broker's refusals to start a session are for a limit, and an app tells them
apart: :class:`CapReached`, a limit the deployment's owner set, with the seconds to wait
before asking again, and :class:`Busy`, AWS's own published quota on how many sessions
start each second, which passes in seconds. :class:`BrokerUnreachable` is neither: the
broker could not be asked, or answered something else.
"""

from __future__ import annotations

__all__ = [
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


class Error(Exception):
    """An error of the client's. Each of the classes below is one."""

    name = "error"

    def __init__(self, reason: str) -> None:
        super().__init__(reason)
        self.reason = reason

    def __str__(self) -> str:
        return f"{self.name}: {self.reason}"


class SignInNeeded(Error):
    """Nobody is signed in, or the sign-in no longer holds."""

    name = "sign-in needed"


class BrokerUnreachable(Error):
    """The broker, or the authorization server it names, cannot be reached or answers
    something else than it should."""

    name = "broker unreachable"


class SignOutIncomplete(Error):
    """The sign-out on this machine is not all of it."""

    name = "sign-out incomplete"


class NameTaken(Error):
    """The person already uses the name for a tunnel."""

    name = "name taken"


class InvalidName(Error):
    """The name is not one a tunnel, or a service, can have."""

    name = "invalid name"


class CapReached(Error):
    """The deployment gives the person no more of something for now. ``retry_after``
    is how many seconds to wait before asking again, as the broker said it.

    The person, or the deployment, has had as much as the deployment's owner allows:
    as many live sessions as a person may have at once, or as many starts as a person
    or the whole deployment may make in a day. The reason says which. No session was
    started, so none is paid for. Until ``retry_after`` has passed, asking again gets
    the same answer, unless the cap is on live sessions and one of the person's sessions
    ended meanwhile. An app waits that long, or tells its person, who can end a session
    elsewhere when the cap is on live sessions. It is a
    limit that the deployment's owner set and can raise; AWS's own is :class:`Busy`."""

    name = "cap reached"

    def __init__(self, reason: str, retry_after: float) -> None:
        super().__init__(reason)
        self.retry_after = retry_after


class Busy(Error):
    """AWS starts no more sessions in the account for now. It is not the deployment's
    cap.

    AWS's published quota allows only a few sessions to start each second in an account
    and region, whoever asks, and this passes in seconds. No session was started, so
    none is paid for. An app asks
    again: the client waits before its next start to the tunnel, a second at first and
    longer each time up to a minute, so asking again at once does not loop."""

    name = "busy"


class TunnelOffline(Error):
    """The tunnel's agent is not running, or does not answer."""

    name = "tunnel offline"


class NoSuchService(Error):
    """The person has no such service of such a tunnel, or no such tunnel, as far as the
    broker knows."""

    name = "no such service"


class Refused(Error):
    """The tunnel's agent refuses the client, or a stream of its. ``reason`` is one of
    "grant expired", "service unknown", "service not allowed" and "protocol
    unsupported". "protocol unsupported", where the client and the tunnel share no
    encryption protocol, is followed by which end to update; ``refusal`` is the reason's
    name alone, by which a program tells the refusals apart."""

    name = "refused"

    @property
    def refusal(self) -> str:
        """The refusal's name, without the words that may follow it."""
        return self.reason.split(": ", 1)[0]


class PortUnavailable(Error):
    """This machine does not give a listener the port it is to have."""

    name = "port unavailable"


class TooManyStreams(Error):
    """The session has as many streams open as it can."""

    name = "too many streams"


class SessionLost(Error):
    """The session that carried the stream is over, or was before there was one."""

    name = "session lost"

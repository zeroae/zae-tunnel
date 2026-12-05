"""The errors of every client, under the same names in every language.

Each is an exception whose class is the Rust client's name for it, as
``SessionLost`` is ``Error::SessionLost``, and whose ``name`` is the name it has in
words, as ``"session lost"``. Each holds its ``reason``, in words for a person; none
holds a token. ``str()`` of one is its name and its reason: ``session lost: ...``.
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
    "NoSuchMapping",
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
    """The name is not one a tunnel, or a mapping, can have."""

    name = "invalid name"


class CapReached(Error):
    """The deployment gives the person no more of something for now. ``retry_after``
    is how many seconds to wait before asking again, as the broker said it."""

    name = "cap reached"

    def __init__(self, reason: str, retry_after: float) -> None:
        super().__init__(reason)
        self.retry_after = retry_after


class Busy(Error):
    """AWS starts no more sessions in the account for now. It is not the deployment's
    cap."""

    name = "busy"


class TunnelOffline(Error):
    """The tunnel's agent is not running, or does not answer."""

    name = "tunnel offline"


class NoSuchMapping(Error):
    """The person has no such mapping of such a tunnel, or no such tunnel, as far as the
    broker knows."""

    name = "no such mapping"


class Refused(Error):
    """The tunnel's agent refuses the client, or a stream of its. ``reason`` is one of
    "grant expired", "mapping unknown", "mapping not allowed" and "protocol
    unsupported"."""

    name = "refused"


class PortUnavailable(Error):
    """This machine does not give a listener the port it is to have."""

    name = "port unavailable"


class TooManyStreams(Error):
    """The session has as many streams open as it can."""

    name = "too many streams"


class SessionLost(Error):
    """The session that carried the stream is over, or was before there was one."""

    name = "session lost"

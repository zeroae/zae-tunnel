"""An asyncio transport over a stream of the native client's, so that a stream is
asyncio's own ``StreamReader`` and ``StreamWriter``."""

from __future__ import annotations

import asyncio
import collections
from typing import Any

# What one read asks for.
_CHUNK = 64 * 1024
# What may wait to be written before ``drain`` waits, and how far it goes down before it
# no longer does: asyncio's own defaults.
_HIGH = 64 * 1024


def open_streams(
    stream: Any, extra: dict[str, Any], limit: int
) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
    """asyncio's reader and writer of a stream of the native client's."""
    loop = asyncio.get_running_loop()
    reader = asyncio.StreamReader(limit=limit, loop=loop)
    protocol = asyncio.StreamReaderProtocol(reader, loop=loop)
    transport = StreamTransport(stream, protocol, loop, extra)
    return reader, asyncio.StreamWriter(transport, protocol, reader, loop)


class StreamTransport(asyncio.Transport):
    """Reads the stream into the protocol, and writes what it is given to the stream, in
    order. An error of the stream's ends the transport with it, so that a read of the
    ``StreamReader``, and ``drain``, raise it."""

    def __init__(
        self,
        stream: Any,
        protocol: asyncio.BaseProtocol,
        loop: asyncio.AbstractEventLoop,
        extra: dict[str, Any],
    ) -> None:
        super().__init__(extra)
        self._stream = stream
        self._protocol = protocol
        self._loop = loop
        self._closing = False
        self._lost = False
        self._eof = False
        self._reading = asyncio.Event()
        self._reading.set()
        self._pending: collections.deque[bytes] = collections.deque()
        self._buffered = 0
        self._high = _HIGH
        self._low = _HIGH // 4
        self._paused = False
        self._writing: asyncio.Task[None] | None = None
        self._ending: set[asyncio.Task[None]] = set()
        protocol.connection_made(self)
        self._reader = loop.create_task(self._read())

    # Reading.

    async def _read(self) -> None:
        try:
            while True:
                await self._reading.wait()
                data = await self._stream.read(_CHUNK)
                if not data:
                    break
                self._protocol.data_received(data)  # type: ignore[attr-defined]
        except asyncio.CancelledError:
            raise
        except Exception as error:  # noqa: BLE001 - whatever ends it is told
            self._fail(error)
            return
        # The other end is done. What is written still goes, unless the protocol says
        # that the transport is done too.
        if not self._protocol.eof_received():  # type: ignore[attr-defined]
            self.close()

    def pause_reading(self) -> None:
        self._reading.clear()

    def resume_reading(self) -> None:
        self._reading.set()

    def is_reading(self) -> bool:
        return self._reading.is_set() and not self._closing

    # Writing.

    def write(self, data: bytes | bytearray | memoryview) -> None:
        if self._eof:
            raise RuntimeError("cannot write after write_eof()")
        if self._closing or not data:
            return
        data = bytes(data)
        self._pending.append(data)
        self._buffered += len(data)
        self._start_writing()
        if self._buffered > self._high and not self._paused:
            self._paused = True
            self._protocol.pause_writing()

    def writelines(self, list_of_data: Any) -> None:
        for data in list_of_data:
            self.write(data)

    def write_eof(self) -> None:
        if self._eof or self._closing:
            return
        self._eof = True
        self._start_writing()

    def can_write_eof(self) -> bool:
        return True

    def get_write_buffer_size(self) -> int:
        return self._buffered

    def get_write_buffer_limits(self) -> tuple[int, int]:
        return (self._low, self._high)

    def set_write_buffer_limits(self, high: int | None = None, low: int | None = None) -> None:
        if high is None:
            high = _HIGH if low is None else 4 * low
        if low is None:
            low = high // 4
        if not high >= low >= 0:
            raise ValueError(f"high ({high!r}) must be >= low ({low!r}) must be >= 0")
        self._high, self._low = high, low

    def _start_writing(self) -> None:
        if self._writing is None or self._writing.done():
            self._writing = self._loop.create_task(self._write())

    async def _write(self) -> None:
        try:
            while self._pending:
                data = self._pending[0]
                await self._stream.write(data)
                self._pending.popleft()
                self._buffered -= len(data)
                if self._paused and self._buffered <= self._low:
                    self._paused = False
                    self._protocol.resume_writing()
            if self._eof:
                await self._stream.shutdown()
        except asyncio.CancelledError:
            raise
        except Exception as error:  # noqa: BLE001 - whatever ends it is told
            self._fail(error)
            return
        if self._closing:
            await self._finish()

    # Closing.

    def is_closing(self) -> bool:
        return self._closing

    def close(self) -> None:
        """Reads no more, and lets the stream go once what was written is sent."""
        if self._closing:
            return
        self._closing = True
        self._reader.cancel()
        if self._writing is None or self._writing.done():
            self._end(self._finish())

    def abort(self) -> None:
        """Lets the stream go at once, with what was not sent yet."""
        self._closing = True
        self._reader.cancel()
        if self._writing is not None:
            self._writing.cancel()
        self._pending.clear()
        self._buffered = 0
        self._end(self._finish())

    def _fail(self, error: Exception) -> None:
        """Ends the transport with the stream's error. The protocol is told at once, so
        that a read and ``drain`` raise it from now on, and the native stream is let go
        once its cancelled read and write have stopped."""
        if self._lost:
            return
        self._closing = True
        self._lost = True
        self._reader.cancel()
        if self._writing is not None:
            self._writing.cancel()
        self._pending.clear()
        self._buffered = 0
        self._protocol.connection_lost(error)
        self._end(self._stream.close())

    def _end(self, ending: Any) -> None:
        """Runs what lets the stream go, and keeps it until it is done. What it raises
        has nobody to tell: the app was told how the stream ended, or closed it."""
        task = self._loop.create_task(ending)
        self._ending.add(task)

        def done(task: asyncio.Task[None]) -> None:
            self._ending.discard(task)
            if not task.cancelled():
                task.exception()

        task.add_done_callback(done)

    async def _finish(self) -> None:
        if self._lost:
            return
        self._lost = True
        try:
            await self._stream.close()
        finally:
            self._protocol.connection_lost(None)

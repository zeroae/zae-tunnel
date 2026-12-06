---

status: accepted
date: 2026-12-02
supersedes: none
---

# The core is a protocol library with no I/O, and a session carries streams to several services

Every client of zae-tunnel (a page in a browser, a native program, the npm and Python packages) and the agent speak the same two layers: the **session layer**, which is AWS's protocol, and the **tunnel layer**, which is ours (ADR 0001). We write both once, in a Rust library called the **core**, and every client and the agent are built on it. The program around a core is its **driver**. The owner decided the core's shape on 2026-12-02, after the prototypes below.

What the prototypes showed:

- One Rust core with no I/O, compiled to WebAssembly, carried a session from a page in a browser. A single way in and out was safer than separate calls the caller must make in the right order.
- The same core failed natively when it was passed a clock of zero: its messages were dated 1970 and the service closed the session.
- The Noise channel of ADR 0003 ran in the browser build when the caller supplied randomness and the real time. A reused seed would break the encryption.
- AWS's client recovers badly from a dropped connection: it takes about 148 seconds to notice a dead one, gives up resuming after 5 seconds, and wedges on duplicate messages. The service does not get in the way of recovering well.
- With our code at both ends and 16 KiB messages a session carried 40 to 100 MB/s.

## Decision

1. **The core does no I/O.** It has no sockets, no async runtime and no threads. The driver feeds it bytes and the time, and takes out three things: bytes to send, events, and the time at which the core next wants to be called. The model is the QUIC library `quinn-proto`.
2. **One clock, passed in.** The driver passes Unix time in milliseconds with every call. The core never reads a clock and never arms a timer. It refuses a time of zero, and treats a step backwards as no time passed.
3. **A random source, given once.** The driver gives the core a source of randomness when it creates it, not a seed with each call. Our bindings connect it to the operating system or to the browser's `crypto.getRandomValues`; an app's author never supplies it.
4. **Two stacked state machines, both roles.** The session layer is usable without the tunnel layer. The core holds the client's role and the agent's role. smux version 1, which AWS's client and agent use, stays in the session layer and serves only plain sessions.
5. **The tunnel layer multiplexes inside the encrypted channel, in yamux's published format.** A **stream** is one app connection. Each stream has its own flow-control window, so a large transfer does not stall the others.
6. **A session carries streams to several services of its tunnel.** Each stream names its service. Each service needs its own grant, bound to the session's client key: the first goes in the handshake, and further ones are sent inside the encrypted channel.
7. **The tunnel layer's own messages travel on a reserved first stream.** Each carries a type and a length. An end ignores a type it does not know, and each end says what it supports when the channel opens. A further grant and a refusal are such messages today.
8. **A refusal carries a reason only to a client the broker vouched for.** The reasons are a fixed list: grant expired, service unknown, service not allowed, protocol unsupported. The agent gives one only when the grant carries the broker's valid signature and matches the client's key. Anyone else gets a silent close.
9. **The core owns everything that is protocol; the driver owns everything that touches the outside.**
   - Core: AWS's framing, acknowledgements and resends; AWS's handshake; the encrypted channel; checking a grant, in the agent's role; multiplexing; keep-alive and noticing a dead connection; the rate cap; the state that survives a reconnect.
   - Driver: sockets and TLS; calls to the broker and sign-in; AWS API calls and their signing, for the agent; key files; local listeners and connections to the app.
10. **The core decides when to reconnect, and the driver does it.** The core declares a connection dead, asks the driver for a new stream address and token, and sets the schedule of retries. The driver calls the broker and opens the socket. The encrypted channel and its streams continue across a resume. If the session itself is lost, every stream ends with an error event.
11. **Buffers are bounded.** The core never drops data and never grows without limit. A write accepts what fits and reports how much, and an event says when a stream can take more. The driver stops reading from the app while a stream is full.
12. **The core's top surface is streams.** Open a stream to a service, read, write, close. The core knows nothing of HTTP. A local listener, a `fetch` or a `WebSocket` stand-in is built above it, in each binding.
13. **Three settings.**
    - Message size: 16 KiB by default in a session with the tunnel layer, and 1,024 bytes in a plain session, as AWS's code sends.
    - Keep-alive: the core pings when a session is quiet and declares it dead when no answer comes in time. The intervals are settings.
    - Rate cap: one number for a session, in bytes per second, on what that end sends, changeable while the session runs. There is no cap by default.

## Considered options

- **A core that does its own I/O on an async runtime.** Rejected: the browser gives it no sockets, and each binding would have to wrap or replace the runtime.
- **Separate calls for input, timers and output, which the driver orders.** Rejected: the prototype found one way in and out safer.
- **A seed passed with each call.** Rejected: nothing stops a driver passing the same seed twice.
- **Two clocks, one for timers and one for the date.** Rejected: one clock serves both the timers and the check of a grant's expiry, and a second is one more thing to pass wrongly.
- **smux version 1 in the tunnel layer too.** Rejected: it has no flow-control window per stream, so one large transfer could stall every other stream in the session.
- **Multiplexing outside the encrypted channel.** Rejected: AWS's service would then see how many connections a session carries and when each opens.
- **A multiplexing format of our own.** Rejected: a published one does the job.
- **An existing yamux crate.** Rejected on 2026-12-02: none of the established ones works without doing its own I/O, and the one that does is too young to sit inside the encrypted channel.
- **One session for each service.** Rejected: each session to a device is billed, so a client using three services would pay three times. cloudflared also serves all of a tunnel's rules over one connection.
- **The policy for reconnecting in each driver.** Rejected: it is the part AWS's client gets wrong, so it lives once, in the core.
- **Messages at AWS's limit of 65,000 bytes.** Not the default: we do not sit at the limit of AWS's service, which we do not want to push.

## Consequences

- We write yamux ourselves, in the core, as a state machine with no I/O, to the published format, and test it against libp2p's `yamux` crate as the reference. A check of crates.io on 2026-12-02 found no established Rust crate that fits a core with no I/O: libp2p's is built on async reads and writes, `tokio-yamux` is tied to tokio, and `minip2p-yamux` has the right shape but was four months old with one author. The multiplexer sits inside the encrypted channel that guards every tunnel, so the owner chose to own it. smux version 1 is implemented as well, for plain sessions.
- The broker gains a call that issues a further grant for a live session and starts nothing. ADR 0002's decisions 4 and 5 were corrected to say so.
- The S3 path of a later release becomes one more message type on the reserved stream, which an older end ignores.
- Every binding must supply good randomness and a real clock. That wiring guards the encryption, and it is part of the security review ADR 0003 asks for.
- A handshake message can be split across the session layer's messages, which the prototype did not test. At 1,024-byte messages the first one always is.
- The defaults of the keep-alive intervals, and whether an idle session is kept alive past AWS's 20-minute timeout, wait for billing data.
- Whether a client opens a fresh session after one is lost, and what each binding offers above streams, are decisions of the client library, not of the core.

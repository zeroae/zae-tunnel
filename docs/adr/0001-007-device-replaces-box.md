# A device is the machine a tunnel is registered on, and the word replaces "box"

Status: Accepted

Date: 2026-12-05

From the first design thread the project called the machine behind NAT a "box". The owner found the word undescriptive when the command line was designed (ADR-0001-006), and asked for it to be reconsidered with the whole tree in view. ADR-0001-006 also made the question sharper: one agent now runs on a machine that only connects, so "the machine that runs the agent" no longer says which end is meant.

The owner decided what follows on 2026-12-05.

## Decision

1. **A device is a machine, as the place a tunnel is registered on.** It is the tunnel's device. The word names an end of a tunnel and not a kind of computer: one machine may be the device of several tunnels and run clients of others, and a device needs no sign-in.

2. **A machine is any computer that runs zae-tunnel's program, at either end.** The two words are not used for each other. What a person reads says "this machine" for where a command runs, and "the tunnel's device" or "its device" for where a tunnel is registered, as in: "plain access is changed on the tunnel's device alone, and `laptop` is not registered on this machine".

3. **"Device" replaces "box" everywhere that is open.** The glossary changes with this ADR. The code, the earlier ADRs, spec #51 and the open spec and tickets of the command line follow in their own change. Closed issues, merged pull requests and dated research notes stay as they were written.

4. **A device does not sign in.** This changes the wording of ADR-0001-002's decision 7: where it says "A device signs in with the authorization code grant and PKCE when it has a browser, and with the device authorization grant (RFC 8628) when it does not", read that a person signs in so, on the machine they are at. Where it goes on to say that this covers "an agent registering a tunnel on a machine reached only over SSH", read that it covers a person who signs in on such a machine, as they would to make a tunnel and register it there at once (ADR-0001-006, decision 5); registering a tunnel with a registration code needs no sign-in. "Device authorization grant" stays, as the name RFC 8628 gives it. The rest of that decision stands. As ADR-0001-002, ADR 0005 and ADR-0001-006 did, this ADR says how to read an earlier decision's words and replaces no ADR, so it supersedes none.

5. **A registration code is not a device code.** It keeps its name. It registers one tunnel on a device and signs nobody in, where RFC 8628's device code signs a person in.

## Considered options

- **Keep "box".** Rejected by the owner: the word says nothing of what the machine is for.
- **"Host".** What SSH's users would expect. Rejected: the tree already uses it throughout for a network host, and ADR-0001-006 leans on that sense, in "a broker is its host" and in a service's target. A tunnel's host would read three ways.
- **"Node".** Rejected: it is AWS's managed node, of which a device has one for each tunnel.
- **"Origin"**, as `cloudflared` says. Rejected: it is the web's origin in the sign-in and in the browser client.
- **"Server".** Rejected: it reads as the app behind a service, or as the broker.
- **"Machine" for both, with no noun for the tunnel's end.** Rejected: a sentence that speaks of both places would use one noun for two things.
- **"Device" for any machine at either end.** Rejected for the same reason, and it would rename "machine" through the tree for no change of meaning.

## Consequences

- The tree says "box" until the change that renames it (#168), which comes after the change that carries "service" through (#149). Both come before the command line's tickets, so those are built against the final words.
- "Device" had one earlier sense in the tree, the machine a person signs in on (ADR-0001-002, decision 7, and the glossary's Sign-in). Decision 4 and the glossary's own change end it.
- A reader who knows OAuth may still take "the tunnel's device" with "a code" for RFC 8628. The glossary's Registration code says it is not one.
- The first epic's title changes with the word, from "…a local port on a box…" to "…a local port on a device…".

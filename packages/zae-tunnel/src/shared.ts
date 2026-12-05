// The sessions that the clients which a person has in this process share
// (crates/zae-tunnel-client/src/shared.rs).
//
// Whose a client is, its token says, and nobody here has verified that: a program may
// act for people who bring it tokens of their own making. So it only says which session
// to ask the broker about, and the broker, which verifies the token, says whether the
// session is the client's. Nor is a client told what came of a start that is another's.

import { Backoff } from "./core.js";
import type { Session } from "./session.js";

/**
 * A session that is shared, or its start. It holds the session for those who wait for
 * it, until each has kept it or turned away.
 */
export interface Shared {
  /** The session, once it is there; nothing where its start failed. */
  readonly start: Promise<Session | undefined>;
  /** Whether the start is over. */
  settled: boolean;
  session: Session | undefined;
  /** How many wait for it, its starter with them. */
  waiting: number;
  /** Lets go of the hold on the session, while there is one. */
  release: (() => void) | undefined;
}

/** What a session is shared by: the broker, the person and the tunnel's name. */
export const whose = (broker: string, person: string, tunnel: string) =>
  JSON.stringify([broker, person, tunnel]);

/** The sessions. Each is known while it goes on. */
const SESSIONS = new Map<string, Shared>();

/** The session that clients of a person's share to a tunnel, or its start. */
export function sharedSession(key: string): Shared | undefined {
  const known = SESSIONS.get(key);
  if (known === undefined || !known.settled || known.session?.isShared) {
    return known;
  }
  return undefined;
}

/** Makes a start that is under way the one that the person's other clients wait for. */
export function share(key: string, started: Promise<Session>): Shared {
  const shared: Shared = {
    start: started.then(
      (session) => {
        shared.settled = true;
        shared.session = session;
        shared.release = session.hold();
        session.over.then(() => forget(key, shared));
        return session;
      },
      () => {
        shared.settled = true;
        forget(key, shared);
        return undefined;
      },
    ),
    settled: false,
    session: undefined,
    waiting: 1,
    release: undefined,
  };
  SESSIONS.set(key, shared);
  return shared;
}

/** Another waits for it. */
export function waitFor(shared: Shared): void {
  shared.waiting += 1;
}

/**
 * One who waited has kept it, held it of their own or turned away. Once none waits, it
 * ends if nobody else holds it.
 */
export function done(shared: Shared): void {
  shared.waiting -= 1;
  if (shared.waiting > 0) return;
  const release = shared.release;
  shared.release = undefined;
  release?.();
}

function forget(key: string, shared: Shared): void {
  if (SESSIONS.get(key) === shared) SESSIONS.delete(key);
}

/** How many turns there are before those that nobody waits for make room. */
const MANY = 1024;

/** A person's turn at a tunnel, and how many starts and sessions hold it. */
interface Turn {
  readonly backoff: Promise<Backoff>;
  /** The back-off, once it is made. */
  made: Backoff | undefined;
  held: number;
}

/** The turns of each person, whichever of the process's clients starts the session. */
const TURNS = new Map<string, Turn>();

/**
 * The wait before a person's next session to a tunnel, which outlives the sessions. It
 * is held, by a start and then its session, until what this gives is released.
 */
export function turnOf(key: string): {
  backoff: Promise<Backoff>;
  release: () => void;
} {
  if (TURNS.size >= MANY) {
    for (const [known, turn] of TURNS) {
      const made = turn.made;
      if (turn.held > 0 || made === undefined || made.next() !== undefined) {
        continue;
      }
      TURNS.delete(known);
      made.free();
    }
  }
  let turn = TURNS.get(key);
  if (turn === undefined) {
    const made: Turn = {
      backoff: Backoff.make().then((backoff) => (made.made = backoff)),
      made: undefined,
      held: 0,
    };
    turn = made;
    TURNS.set(key, turn);
  }
  const it = turn;
  it.held += 1;
  let held = true;
  return {
    backoff: it.backoff,
    release: () => {
      if (!held) return;
      held = false;
      it.held -= 1;
    },
  };
}

/** Whose a token says that it is: the `sub` of a JWT's claims, where it has one. */
export function personOf(token: string): string | undefined {
  const parts = token.split(".");
  if (parts.length !== 3) return undefined;
  const claims = parts[1] ?? "";
  if (!/^[A-Za-z0-9_-]*$/.test(claims) || claims.length % 4 === 1) {
    return undefined;
  }
  let sub: unknown;
  try {
    const binary = atob(claims.replace(/-/g, "+").replace(/_/g, "/"));
    const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
    const read: unknown = JSON.parse(
      new TextDecoder("utf-8", { fatal: true }).decode(bytes),
    );
    sub = (read as { sub?: unknown } | null)?.sub;
  } catch {
    return undefined;
  }
  return typeof sub === "string" && sub !== "" ? sub : undefined;
}

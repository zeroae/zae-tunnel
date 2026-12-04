// A person's client of one broker (crates/zae-tunnel-client/src/lib.rs).

import { type AccessToken, Caller } from "./broker.js";
import { Backoff, badName, now, readTunnels } from "./core.js";
import { isTunnelError, TunnelError, words } from "./errors.js";
import { type Listener, type ListenOptions, listen } from "./listen.js";
import { Session } from "./session.js";
import { TunnelStream } from "./stream.js";

/** A mapping of a tunnel, by their names. */
export interface Target {
  tunnel: string;
  mapping: string;
}

/** A tunnel of the person's, as the broker lists it. */
export interface Tunnel {
  name: string;
  /** The seconds left to use its registration code, while no box has. */
  codeExpiresIn?: number;
  /** Its mappings, as its box last reported them. */
  mappings: { name: string; host: string; port: number }[];
}

/** A mapping, by its tunnel's name and its own, as names that can be. */
export async function target(tunnel: string, mapping: string): Promise<Target> {
  const why = await badName(tunnel, mapping);
  if (why !== undefined) throw new TunnelError("invalid name", why);
  return { tunnel, mapping };
}

/**
 * A person's client of one broker. It holds no AWS credentials, and takes nothing else
 * from a deployment than the broker's URL.
 */
export class Client {
  readonly #caller: Caller;
  #listeners = new Set<Listener>();
  /** The session to each tunnel, or its start, and the mapping it was started for. */
  #sessions = new Map<string, { mapping: string; session: Promise<Session> }>();
  #closed = false;
  /** Resolves once it is closed. */
  #closing: Promise<void>;
  #close!: () => void;
  /** How long to wait before the next session to each tunnel, which outlives them. */
  #backoffs = new Map<string, Promise<Backoff>>();

  /**
   * A client of the broker at `broker`, an `https` URL with no path. `accessToken` is
   * called each time a token is needed, so it returns the one it holds while that is
   * current. An error it throws is the error of the call that needed the token, under
   * its name if it is a {@link TunnelError}, and as `sign-in needed` if not. Nothing is
   * sent before a call needs it.
   */
  constructor(broker: string, accessToken: AccessToken) {
    this.#caller = new Caller(broker, accessToken);
    this.#closing = new Promise((resolve) => {
      this.#close = resolve;
    });
  }

  /** The broker's URL. */
  get broker(): string {
    return this.#caller.origin;
  }

  /**
   * The person's tunnels, by name, each with its mappings as its box last reported them.
   * A mapping that this release cannot read is left out, and hides nothing beside it.
   */
  async tunnels(): Promise<Tunnel[]> {
    const listed = await this.#caller.call<unknown>("GET", "/tunnels");
    const read = await readTunnels(
      new TextEncoder().encode(JSON.stringify(listed)),
    );
    if (typeof read === "string") {
      throw new TunnelError(
        "broker unreachable",
        `${this.broker}/tunnels: ${words(read)}`,
      );
    }
    return read.map(({ name, code_expires_in, mappings }) => ({
      name,
      ...(code_expires_in === undefined
        ? {}
        : { codeExpiresIn: code_expires_in }),
      mappings: mappings.map(({ name, host, port }) => ({ name, host, port })),
    }));
  }

  /**
   * Opens a port of this machine that leads to a mapping of a tunnel, by their names,
   * for software that cannot open a stream itself. By default it is at `127.0.0.1`, on
   * a port that the system picks.
   *
   * **Any program on the machine can use the port**, whoever runs it, and reaches the
   * app on the box as this client's person.
   *
   * The broker is asked whether the person has the mapping, and what they do not have
   * fails at once. That starts no session.
   */
  async listen(
    tunnel: string,
    mapping: string,
    options: ListenOptions = {},
  ): Promise<Listener> {
    const named = await target(tunnel, mapping);
    await this.#check(named);
    const listener = await listen(named, options, (it) => this.#open(it));
    this.#listeners.add(listener);
    return listener;
  }

  /**
   * Opens a stream to a mapping of a tunnel, by their names, in the client's session to
   * the tunnel. If there is none, one is started, and none before this is called.
   *
   * The stream is open once the agent has let the client in, and has the broker's grant
   * for the mapping. Whether the agent knows the mapping shows on the stream, which can
   * be written to at once.
   */
  async connect(tunnel: string, mapping: string): Promise<TunnelStream> {
    return this.#open(await target(tunnel, mapping));
  }

  /** Opens a stream to a mapping. */
  async #open(named: Target): Promise<TunnelStream> {
    const session = await this.#session(named);
    await session.granted(named.mapping);
    return new TunnelStream(session.open(named.mapping));
  }

  /** The session to a mapping's tunnel, which is started if there is none. */
  async #session(named: Target): Promise<Session> {
    for (;;) {
      this.#isClosed();
      const known = this.#sessions.get(named.tunnel);
      if (known === undefined) break;
      try {
        const session = await known.session;
        if (!session.isOver) return session;
        if (this.#sessions.get(named.tunnel) === known) {
          this.#sessions.delete(named.tunnel);
        }
      } catch (error) {
        // It is true of the mapping that somebody else wanted.
        const another =
          isTunnelError(error, "no such mapping") &&
          known.mapping !== named.mapping;
        if (!another) throw error;
      }
    }
    const started = {
      mapping: named.mapping,
      session: this.#start(named).then(async (session) => {
        // It was closed meanwhile.
        if (this.#closed) {
          await session.close();
          this.#isClosed();
        }
        return session;
      }),
    };
    this.#sessions.set(named.tunnel, started);
    // The next starts anew.
    started.session.catch(() => {
      if (this.#sessions.get(named.tunnel) === started) {
        this.#sessions.delete(named.tunnel);
      }
    });
    return started.session;
  }

  /**
   * Starts a session when its turn has come. After one that could not start, or a
   * session that was short-lived, the next waits, longer each time up to a minute.
   */
  async #start(named: Target): Promise<Session> {
    let backoff = this.#backoffs.get(named.tunnel);
    if (backoff === undefined) {
      backoff = Backoff.make();
      this.#backoffs.set(named.tunnel, backoff);
    }
    const turn = await backoff;
    for (let next = turn.next(); next !== undefined; next = turn.next()) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const waited = new Promise<void>((resolve) => {
        timer = setTimeout(resolve, Math.max(0, next - now()));
      });
      await Promise.race([waited, this.#closing]);
      clearTimeout(timer);
      this.#isClosed();
    }
    try {
      const session = await Session.start(this.#caller, named);
      turn.opened();
      session.over.then(() => turn.ended());
      return session;
    } catch (error) {
      // Nothing was started, for a reason that is not the tunnel's.
      const notTheTunnels =
        isTunnelError(error, "sign-in needed") ||
        isTunnelError(error, "no such mapping");
      if (!notTheTunnels) turn.ended();
      throw error;
    }
  }

  /** Asks whether the person has a mapping, which starts no session. */
  async #check(named: Target): Promise<void> {
    await this.#caller.call("POST", "/check", named);
  }

  /**
   * Closes the client: its listeners take no more connections, and its sessions end,
   * with their streams. Each agent is told, and the broker asked to end the session.
   */
  async close(): Promise<void> {
    this.#closed = true;
    this.#close();
    const listeners = [...this.#listeners];
    this.#listeners.clear();
    const sessions = [...this.#sessions.values()];
    this.#sessions.clear();
    await Promise.all([
      ...listeners.map((listener) => listener.close()),
      ...sessions.map(async ({ session }) => {
        const started = await session.catch(() => undefined);
        await started?.close();
      }),
    ]);
  }

  #isClosed(): void {
    if (this.#closed) {
      throw new TunnelError("session lost", "the client is closed");
    }
  }
}

// The session to a tunnel, which all streams to its mappings share
// (crates/zae-tunnel-client/src/session.rs).

import { type Caller, isThisMachine } from "./broker.js";
import type { Target } from "./client.js";
import { CallError, Core, type CoreEvent, protocols } from "./core.js";
import {
  Driver,
  type DriverStream,
  type FrameSocket,
  type Happened,
} from "./driver.js";
import { isTunnelError, refusal, TunnelError, words } from "./errors.js";

/** What the broker answers a call for a session. */
interface Started {
  session: string;
  stream_url: string;
  token: string;
  grant: string;
  tunnel_key: unknown;
}

/** One session, which is open. */
export class Session {
  readonly id: string;
  readonly #caller: Caller;
  readonly #driver: Driver;
  /** It is over. */
  #over: Promise<void>;
  #ended!: () => void;
  #closing: Promise<void> | undefined;
  /** The broker says that the person does not have it. */
  #gone = false;
  /** The mappings whose fresh grants are asked for. */
  #renewing = new Set<string>();
  /** The further grants under way, by mapping. */
  #granting = new Map<string, Promise<void>>();

  private constructor(caller: Caller, id: string, driver: Driver) {
    this.#caller = caller;
    this.id = id;
    this.#driver = driver;
    this.#over = new Promise((resolve) => {
      this.#ended = resolve;
    });
  }

  /**
   * Starts a session, with a grant for a mapping. It is there once the agent has let
   * the client in.
   */
  static async start(
    caller: Caller,
    target: Target,
    idleLimit: number | null = null,
    rateCap: number | null = null,
  ): Promise<Session> {
    const token = await caller.accessToken();
    const core = await Core.client();
    if (rateCap !== null) core.rateCap(rateCap);
    let started: Started;
    try {
      started = await caller.callWith<Started>(token, "POST", "/sessions", {
        tunnel: target.tunnel,
        mapping: target.mapping,
        client_key: core.clientKey(),
        protocols: await protocols(),
      });
      if (!isStarted(started)) {
        throw new TunnelError(
          "broker unreachable",
          `${caller.origin} answered no session`,
        );
      }
      core.grant(started.grant, started.tunnel_key);
    } catch (error) {
      core.free();
      if (error instanceof TunnelError) throw error;
      throw unusable();
    }
    let session: Session | undefined;
    let letIn!: { resolve(): void; reject(error: Error): void };
    const opened = new Promise<void>((resolve, reject) => {
      letIn = { resolve, reject };
    });
    let open = false;
    /** What happened once the agent let the client in, before there was a session. */
    const early: Happened[] = [];
    const driver = new Driver(core, (happened) => {
      if (session !== undefined) return session.#happened(happened);
      if (open) return early.push(happened);
      // Before the agent let the client in.
      switch (happened.type) {
        case "event":
          if (happened.event.type === "open") {
            open = true;
            letIn.resolve();
          }
          return;
        case "reconnect":
          return letIn.reject(
            new TunnelError(
              "session lost",
              "the connection closed before the agent answered",
            ),
          );
        case "ended":
          return letIn.reject(ended(happened.event));
        case "opened":
          return happened.stream.reset();
      }
    });
    try {
      const socket = await openStream(caller, started.stream_url);
      driver.connect(socket, started.token);
      await opened;
    } catch (error) {
      driver.free();
      await terminate(caller, started.session);
      throw error;
    }
    const it = new Session(caller, started.session, driver);
    session = it;
    for (const happened of early) it.#happened(happened);
    if (idleLimit !== null) it.#idle(idleLimit);
    return it;
  }

  /** Ends it once it has held no stream for so many milliseconds. */
  #idle(limit: number): void {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const streams = (count: number) => {
      clearTimeout(timer);
      if (count > 0) return;
      timer = setTimeout(() => this.close(), limit);
      timer.unref?.();
    };
    this.#driver.onStreams = streams;
    this.#over.then(() => clearTimeout(timer));
    streams(0);
  }

  /** Whether it has ended. */
  get isOver(): boolean {
    return this.#driver.ended !== undefined;
  }

  /** Resolves once it is over. */
  get over(): Promise<void> {
    return this.#over;
  }

  #happened(happened: Happened): void {
    switch (happened.type) {
      case "ended":
        this.#driver.letGo();
        this.#ended();
        return;
      case "opened":
        // Only an agent's driver is opened a stream.
        happened.stream.reset();
        return;
      case "reconnect":
        this.#resume();
        return;
      case "event":
        if (happened.event.type === "grant_needed") {
          this.#renew(happened.event.mapping);
        }
        return;
    }
  }

  /**
   * Gives the agent a fresh grant for a mapping that a stream is open to. Where the
   * broker gives none, the core asks again, and the box closes the stream once the
   * grant ran out.
   */
  async #renew(mapping: string): Promise<void> {
    if (this.#renewing.has(mapping)) return;
    this.#renewing.add(mapping);
    try {
      const grant = await this.#fetch(mapping);
      // Its answer is the core's to act on.
      await this.#driver.furtherGrant(grant).catch(() => {});
    } catch {
      // The core asks again.
    } finally {
      this.#renewing.delete(mapping);
    }
  }

  /**
   * Opens another connection of the session. Where there is none now, the core says
   * when to ask again; where the session is gone, its streams end.
   */
  async #resume(): Promise<void> {
    const driver = this.#driver;
    if (driver.core.unheard() >= AWAY) return driver.lost();
    let resumed: { stream_url?: unknown; token?: unknown };
    try {
      resumed = await this.#caller.call("POST", "/resume", {
        session: this.id,
      });
    } catch (error) {
      if (isTunnelError(error, "session lost")) {
        this.#gone = true;
        return driver.lost();
      }
      // A token that does not hold now may hold later; the agent keeps the session.
      return driver.disconnected();
    }
    if (driver.freed) return;
    const { stream_url, token } = resumed;
    if (typeof stream_url !== "string" || typeof token !== "string") {
      return driver.disconnected();
    }
    try {
      const socket = await openStream(this.#caller, stream_url);
      if (driver.freed) return socket.close();
      driver.connect(socket, token);
    } catch {
      driver.disconnected();
    }
  }

  /**
   * Ends it on purpose: tells the agent, waits a little for it to know, and has the
   * broker end it.
   */
  async close(): Promise<void> {
    if (this.#closing === undefined) {
      this.#driver.close();
      this.#closing = (async () => {
        await Promise.race([this.#over, sleep(GOODBYE)]);
        this.#driver.free();
        this.#ended();
        if (!this.#gone) await terminate(this.#caller, this.id);
      })();
    }
    return this.#closing;
  }

  /** Has the agent hold a grant for a mapping. */
  async granted(mapping: string): Promise<void> {
    if (this.#driver.ended !== undefined) {
      throw new TunnelError("session lost", words(this.#driver.ended));
    }
    if (this.#driver.core.holdsGrant(mapping)) return;
    let granting = this.#granting.get(mapping);
    if (granting === undefined) {
      granting = this.#ask(mapping).finally(() =>
        this.#granting.delete(mapping),
      );
      this.#granting.set(mapping, granting);
    }
    return granting;
  }

  /** Asks the broker for a further grant, and gives it to the agent. */
  async #ask(mapping: string): Promise<void> {
    const grant = await this.#fetch(mapping);
    if (this.#driver.ended !== undefined) {
      throw new TunnelError("session lost", words(this.#driver.ended));
    }
    if (this.#driver.core.holdsGrant(mapping)) return;
    try {
      await this.#driver.furtherGrant(grant);
    } catch (error) {
      throw notTaken(error);
    }
  }

  async #fetch(mapping: string): Promise<string> {
    const { grant } = await this.#caller.call<{ grant: unknown }>(
      "POST",
      "/grants",
      { session: this.id, mapping },
    );
    if (typeof grant !== "string") throw unusable();
    return grant;
  }

  /** Sends no more than this many bytes a second from now on, or as many as it can. */
  rateCap(bytesPerSecond: number | null): void {
    this.#driver.rateCap(bytesPerSecond);
  }

  /** Opens a stream to a mapping that the agent holds a grant for. */
  open(mapping: string): DriverStream {
    try {
      return this.#driver.open(mapping);
    } catch (error) {
      throw notTaken(error);
    }
  }
}

function isStarted(started: unknown): started is Started {
  const it = started as Partial<Started> | null;
  return (
    typeof it === "object" &&
    it !== null &&
    typeof it.session === "string" &&
    typeof it.stream_url === "string" &&
    typeof it.token === "string" &&
    typeof it.grant === "string" &&
    typeof it.tunnel_key === "object" &&
    it.tunnel_key !== null
  );
}

/**
 * How long the agent may not be heard before its session is lost. AWS ends one that
 * nothing crosses after 20 minutes.
 */
const AWAY = 25 * 60_000;

/** How long a WebSocket to a session may take to open. */
const OPENING = 15_000;

/** How long a client that ends its session waits, at most, for the agent to know. */
const GOODBYE = 2_000;

const sleep = (millis: number) =>
  new Promise<void>((resolve) => setTimeout(resolve, millis).unref?.());

/** How long the broker may take to end a session. */
const TERMINATING = 5_000;

/** Opens the WebSocket at a session's stream address. */
async function openStream(
  caller: Caller,
  address: string,
): Promise<FrameSocket> {
  const wrong = (why: string) =>
    new TunnelError("broker unreachable", `${caller.origin} answered ${why}`);
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    throw wrong("no address of a session's stream");
  }
  // It is reached with TLS, unless it is on this machine, as its broker is.
  const here =
    url.protocol === "ws:" &&
    isThisMachine(caller.broker) &&
    isThisMachine(new URL(`http://${url.host}`));
  if (url.protocol !== "wss:" && !here) {
    throw wrong(
      url.protocol === "ws:"
        ? "an address of a session's stream that has no TLS"
        : "no address of a session's stream",
    );
  }
  const socket = new WebSocket(url);
  socket.binaryType = "arraybuffer";
  await new Promise<void>((resolve, reject) => {
    const failed = (why: string) => {
      clearTimeout(timer);
      try {
        socket.close();
      } catch {}
      reject(new TunnelError("session lost", `its stream ${why}`));
    };
    const timer = setTimeout(() => failed("did not open in time"), OPENING);
    socket.addEventListener("open", () => {
      clearTimeout(timer);
      resolve();
    });
    socket.addEventListener("error", () => failed("cannot be reached"));
  });
  return socket as unknown as FrameSocket;
}

/** Has the broker end a session, as far as that can be done. */
export async function terminate(
  caller: Caller,
  session: string,
): Promise<void> {
  try {
    await Promise.race([
      caller.call("POST", "/terminate", { session }),
      sleep(TERMINATING),
    ]);
  } catch {
    // AWS ends one that nothing crosses.
  }
}

/** Why the agent did not let the client in. */
function ended(event: Extract<CoreEvent, { type: "ended" }>): TunnelError {
  switch (event.name) {
    case "refused":
      return TunnelError.refused(refusal(event.reason ?? "mapping_unknown"));
    case "tunnel offline":
      return new TunnelError("tunnel offline", "its agent does not answer");
    case "broker unreachable":
      return unusable();
    default:
      return new TunnelError("session lost", words(event.why));
  }
}

/** Why the core did not take a call. */
function notTaken(error: unknown): Error {
  if (!(error instanceof CallError)) return error as Error;
  switch (error.kind) {
    // As the agent would say of a grant.
    case "unsupported":
      return TunnelError.refused("protocol unsupported");
    case "unusable_grant":
      return unusable();
    case "too_many_streams":
      return new TunnelError(
        "too many streams",
        "the session to the tunnel can have no more at once",
      );
    default:
      return new TunnelError("session lost", error.message);
  }
}

function unusable(): TunnelError {
  return new TunnelError(
    "broker unreachable",
    "the broker gave a grant that cannot be used",
  );
}

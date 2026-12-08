// The broker's calls, as a person's (crates/zae-tunnel-client/src/caller.rs).

import { TunnelError, words } from "./errors.js";

/** How long one call to the broker may take, from the time it has its token. */
const PATIENCE = 30_000;

/** A function that returns a current access token for the broker. */
export type AccessToken = () => string | Promise<string>;

/** PageSignIn's bound callbacks can only supply their own broker. */
export const pageTokenBrokers = new WeakMap<AccessToken, string>();

/** Whether a URL is plain `http` to an address of this machine, not a name. */
export function isThisMachine(url: URL): boolean {
  if (url.protocol !== "http:") return false;
  const host = url.hostname;
  return /^127\.\d+\.\d+\.\d+$/.test(host) || host === "[::1]";
}

/**
 * The broker's URL, as every form of it is written: an origin, over TLS unless the
 * broker is on this machine.
 */
export function brokerUrl(text: string): URL {
  const wrong = (why: string) =>
    new TunnelError(
      "broker unreachable",
      `${JSON.stringify(text)} is not a broker's URL: ${why}`,
    );
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    throw wrong("it cannot be read");
  }
  if (url.protocol !== "https:" && !isThisMachine(url)) {
    throw wrong("it does not start with https://");
  }
  // What is left out is a path, a query, a fragment and a person's name.
  if (`${url.origin}/` !== url.href) {
    throw wrong("it has more than a host and a port");
  }
  return url;
}

/** What calls a broker, as whoever the app's access token is of. */
export class Caller {
  readonly broker: URL;
  readonly #accessToken: AccessToken;

  constructor(broker: string, accessToken: AccessToken) {
    this.broker = brokerUrl(broker);
    const bound = pageTokenBrokers.get(accessToken);
    if (bound !== undefined && bound !== this.broker.origin) {
      throw new TunnelError(
        "sign-in needed",
        "the page signed in to a different broker",
      );
    }
    this.#accessToken = accessToken;
  }

  /** The broker's URL, with no slash at its end. */
  get origin(): string {
    return this.broker.origin;
  }

  /** A token from the app's function. Its error keeps its name, if it has one. */
  async accessToken(): Promise<string> {
    let token: unknown;
    try {
      token = await this.#accessToken();
    } catch (error) {
      if (error instanceof TunnelError) throw error;
      throw new TunnelError(
        "sign-in needed",
        error instanceof Error ? error.message : String(error),
      );
    }
    // A header carries it, as it is.
    if (typeof token !== "string" || !/^[\x21-\x7e]+$/.test(token)) {
      throw new TunnelError(
        "sign-in needed",
        "what the app gave is no access token",
      );
    }
    return token;
  }

  /** Calls the broker as the person, with a token that the app's function gives. */
  async call<A>(method: string, path: string, body?: unknown): Promise<A> {
    return this.callWith(await this.accessToken(), method, path, body);
  }

  /** Calls the broker as the person of a token. */
  async callWith<A>(
    token: string,
    method: string,
    path: string,
    body?: unknown,
  ): Promise<A> {
    const url = `${this.origin}${path}`;
    const wrong = (why: string) =>
      new TunnelError("broker unreachable", `${url}: ${why}`);
    const headers: Record<string, string> = {
      authorization: `Bearer ${token}`,
    };
    if (body !== undefined) headers["content-type"] = "application/json";
    let status: number;
    let text: string;
    try {
      const answer = await fetch(url, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        redirect: "error",
        signal: AbortSignal.timeout(PATIENCE),
      });
      status = answer.status;
      text = await answer.text();
    } catch (error) {
      const cause = (error as { cause?: { code?: string; message?: string } })
        .cause;
      throw wrong(
        words(cause?.code ?? cause?.message ?? (error as Error).message),
      );
    }
    if (status >= 200 && status < 300) {
      try {
        return JSON.parse(text) as A;
      } catch (error) {
        throw wrong(words((error as Error).message));
      }
    }
    // API Gateway's own has no `error`.
    let refusal: { error?: unknown; message?: unknown; retry_after?: unknown } =
      {};
    try {
      const read = JSON.parse(text);
      if (read !== null && typeof read === "object") refusal = read;
    } catch {}
    const error = typeof refusal.error === "string" ? refusal.error : "";
    const message = words(
      typeof refusal.message === "string" ? refusal.message : "",
    );
    // The token does not hold, or does not carry the broker's scope.
    if (status === 401 || status === 403) {
      throw new TunnelError(
        "sign-in needed",
        `${this.origin} does not take the access token`,
      );
    }
    switch (error) {
      case "name_taken":
        throw new TunnelError("name taken", message);
      case "invalid_name":
        throw new TunnelError("invalid name", message);
      case "cap_reached":
        if (typeof refusal.retry_after === "number") {
          throw new TunnelError("cap reached", message, {
            retryAfter: refusal.retry_after,
          });
        }
        break;
      case "busy":
        throw new TunnelError("busy", message);
      case "tunnel_offline":
        throw new TunnelError("tunnel offline", message);
      // One of the tunnel, as one of its services is.
      case "no_such_service":
      case "no_such_tunnel":
        throw new TunnelError("no such service", message);
      // It is gone, and its record with it.
      case "no_such_session":
        throw new TunnelError("session lost", message);
      // The agent would say the same.
      case "protocol_unsupported":
        throw TunnelError.refused("protocol unsupported");
    }
    const why = error === "" ? message : words(error, message);
    throw wrong(`answered ${status} ${why}`);
  }
}

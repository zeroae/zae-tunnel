/**
 * The zae-tunnel client for Node: a person's {@link Client} of one broker, which listens
 * on a port of this machine that leads to a service of a tunnel, connects a stream to
 * one, reaches one through `fetch` and `WebSocket` stand-ins, and lists the person's
 * tunnels. Its errors are {@link TunnelError}s, under the same names as in every
 * client; {@link TunnelError} says how an app tells `cap reached`, a limit of the
 * deployment's, from `busy`, AWS's own, and what it does with each. A page has the
 * package's browser build, which does all but listen and connect.
 */

export type { AccessToken } from "./broker.js";
export {
  Client,
  type ClientOptions,
  type Service,
  type Target,
  type Tunnel,
} from "./client.js";
export type { Encryption } from "./core.js";
export {
  ERROR_NAMES,
  type ErrorName,
  type Refusal,
  TunnelError,
} from "./errors.js";
export type { Listener, ListenOptions } from "./listen.js";
export { TunnelStream } from "./stream.js";
export type { TunnelWebSocket } from "./websocket.js";

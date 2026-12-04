/**
 * The zae-tunnel client for Node: a person's {@link Client} of one broker, which listens
 * on a port of this machine that leads to a mapping of a tunnel, connects a stream to
 * one, and lists the person's tunnels. Its errors are {@link TunnelError}s, under the
 * same names as in every client.
 */

export type { AccessToken } from "./broker.js";
export {
  Client,
  type Target,
  type Tunnel,
} from "./client.js";
export {
  ERROR_NAMES,
  type ErrorName,
  type Refusal,
  TunnelError,
} from "./errors.js";
export type { Listener, ListenOptions } from "./listen.js";
export { TunnelStream } from "./stream.js";

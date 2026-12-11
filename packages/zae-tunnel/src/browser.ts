/**
 * The zae-tunnel client for a page: a person's {@link Client} of one broker, whose
 * services a page reaches through `fetch` and `WebSocket` stand-ins, and which lists the
 * person's tunnels. Each tab has a session of its own to a tunnel, ended 30 minutes
 * after its last stream by default. Its errors are {@link TunnelError}s, under the same
 * names as in every client; {@link TunnelError} says how an app tells `cap reached`, a
 * limit of the deployment's, from `busy`, AWS's own, and what it does with each.
 *
 * {@link PageSignIn} signs the page's person in, with PKCE and an ordinary redirect;
 * it is optional. Listening on a port and connecting a stream are Node's: a page has
 * neither.
 */

export type { AccessToken } from "./broker.js";
export {
  Client,
  type ClientOptions,
  type Service,
  type Tunnel,
} from "./client.js";
export type { Encryption } from "./core.js";
export {
  ERROR_NAMES,
  type ErrorName,
  type Refusal,
  TunnelError,
} from "./errors.js";
export {
  PageSignIn,
  type PageSignInOptions,
  type Person,
} from "./sign-in.js";
export type { TunnelWebSocket } from "./websocket.js";

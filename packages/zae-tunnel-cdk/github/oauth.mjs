// The GitHub App user token stays with the issuer. The native client speaks
// the broker's resource-bound authorization code flow (ADR 0005).
import {
  createHash,
  createHmac,
  randomBytes,
  timingSafeEqual,
} from "node:crypto";

export const ACCESS_LIFE = 180;
export const HANDOFF_LIFE = 60;
const LOGIN_LIFE = 600;
const COOKIE = "__Host-zae-flow";
const random = () => randomBytes(32).toString("base64url");
const hash = (s) => createHash("sha256").update(s).digest("base64url");
const pack = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");

class Refusal extends Error {}
function requireThat(condition) {
  if (!condition) throw new Refusal();
}
function same(a, b) {
  return (
    typeof a === "string" &&
    typeof b === "string" &&
    timingSafeEqual(Buffer.from(hash(a)), Buffer.from(hash(b)))
  );
}
function reply(statusCode, data, extra = {}) {
  return {
    statusCode,
    headers: {
      "content-type": "application/json",
      "cache-control": "no-store",
      "referrer-policy": "no-referrer",
      ...extra,
    },
    body: JSON.stringify(data),
  };
}
function redirect(url) {
  return reply(302, {}, { location: url.toString() });
}
function setCookie(response, value, age) {
  response.cookies = [
    `${COOKIE}=${value}; Max-Age=${age}; Secure; HttpOnly; SameSite=Lax; Path=/`,
  ];
  return response;
}
function mac(key, payload) {
  return createHmac("sha256", key)
    .update("zae-tunnel:flow:")
    .update(payload)
    .digest("base64url");
}
function params(text) {
  requireThat(text.length <= 8192);
  const result = {};
  for (const [k, v] of new URLSearchParams(text)) {
    requireThat(!Object.hasOwn(result, k) && !(k in Object.prototype));
    result[k] = v;
  }
  return result;
}

export function createHandler({
  env,
  store,
  appSecret,
  publicKey,
  sign,
  fetch,
  now = () => Math.floor(Date.now() / 1000),
}) {
  const addresses = env.ADDRESSES.split(" ");
  const teams = env.TEAMS.split(" ");
  const origins = new Set(JSON.parse(env.PAGE_ORIGINS ?? "[]"));
  const redirects = new Set(JSON.parse(env.PAGE_REDIRECTS ?? "[]"));
  function pageRedirect(back) {
    if (!redirects.has(back)) return false;
    const url = new URL(back);
    return (
      url.href === back &&
      !url.username &&
      !url.password &&
      !back.includes("#") &&
      !back.includes("*") &&
      !back.endsWith("?") &&
      origins.has(url.origin) &&
      (url.protocol === "https:" ||
        (url.protocol === "http:" &&
          ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))) &&
      !["state", "iss", "code", "error", "error_description"].some((name) =>
        url.searchParams.has(name),
      )
    );
  }
  const client = env.CLIENT_ID;
  const keyId = env.SIGNING_KEY;

  async function github(url, options) {
    const answer = await fetch(url, {
      ...options,
      redirect: "error",
      signal: AbortSignal.timeout(5000),
      headers: {
        accept: "application/json",
        "user-agent": "zae-tunnel",
        ...options.headers,
      },
    });
    if (answer.status === 404) return null;
    if (
      answer.status === 429 ||
      answer.status >= 500 ||
      (answer.status === 403 &&
        (answer.headers.has("retry-after") ||
          answer.headers.get("x-ratelimit-remaining") === "0"))
    ) {
      throw new Error("GitHub temporarily unavailable");
    }
    requireThat(answer.status === 200);
    return answer.json();
  }

  async function member(access) {
    const options = {
      headers: {
        authorization: `Bearer ${access}`,
        "x-github-api-version": "2022-11-28",
      },
    };
    const user = await github("https://api.github.com/user", options);
    requireThat(
      user?.type === "User" &&
        Number.isSafeInteger(user.id) &&
        user.id > 0 &&
        typeof user.login === "string" &&
        /^[a-z\d_-]+$/i.test(user.login),
    );
    for (const team of teams) {
      const membership = await github(
        `https://api.github.com/orgs/${env.ORGANIZATION}/teams/${team}/memberships/${user.login}`,
        options,
      );
      if (membership?.state === "active") {
        // The membership endpoint names a login, while tunnel ownership uses
        // the immutable ID. Discard a lookup that raced an account rename.
        const current = await github("https://api.github.com/user", options);
        requireThat(current?.id === user.id && current.login === user.login);
        return { sub: `github:${user.id}`, username: user.login };
      }
      requireThat(membership === null || membership.state === "pending");
    }
    throw new Refusal();
  }

  async function issue(issuer, session, refresh) {
    requireThat(addresses.includes(session.aud) && session.expires > now());
    const person = await member(session.access);
    requireThat(!session.subject || session.subject === person.sub);
    const iat = now();
    const exp = Math.min(session.expires, iat + ACCESS_LIFE);
    requireThat(exp > iat);
    const scope = `${session.aud}/broker`;
    const claims = {
      ...person,
      aud: session.aud,
      iss: issuer,
      scope,
      client_id: client,
      token_use: "access",
      iat,
      exp,
    };
    const unsigned = `${pack({ alg: "RS256", kid: keyId, typ: "JWT" })}.${pack(claims)}`;
    const signature = await sign(Buffer.from(unsigned));
    if (refresh)
      await store.put(`refresh:${hash(refresh)}`, {
        ...session,
        subject: person.sub,
      });
    return reply(200, {
      access_token: `${unsigned}.${Buffer.from(signature).toString("base64url")}`,
      token_type: "Bearer",
      scope,
      expires_in: exp - iat,
      ...(refresh ? { refresh_token: refresh } : {}),
    });
  }

  async function credentials(issuer) {
    const app = await appSecret();
    requireThat(
      app.organization?.toLowerCase() === env.ORGANIZATION.toLowerCase() &&
        app.callback === `${issuer}/github/callback` &&
        app.client_id &&
        app.client_secret,
    );
    return app;
  }

  async function authorize(issuer, p) {
    const aud = p.resource;
    requireThat(
      addresses.includes(aud) &&
        p.scope === `${aud}/broker` &&
        p.client_id === client &&
        p.response_type === "code" &&
        p.code_challenge_method === "S256" &&
        /^[\w-]{43}$/.test(p.code_challenge ?? ""),
    );
    const prefix = `${Buffer.from(aud).toString("base64url")}.`;
    requireThat(p.state?.startsWith(prefix));
    const suffix = p.state.slice(prefix.length);
    const page = suffix.startsWith("page.");
    const back = new URL(p.redirect_uri);
    requireThat(
      p.redirect_uri === back.href &&
        (page
          ? /^page\.[\w-]{22,128}$/.test(suffix) && pageRedirect(back.href)
          : /^[\w-]{22,128}$/.test(suffix) &&
            back.port &&
            back.href === `http://127.0.0.1:${back.port}/callback`),
    );
    const app = await credentials(issuer);
    const verifier = random();
    const flow = {
      aud,
      back: back.href,
      ...(page && { pageOrigin: back.origin }),
      clientState: p.state,
      challenge: p.code_challenge,
      verifier,
      state: random(),
      expires: now() + LOGIN_LIFE,
    };
    const url = new URL("https://github.com/login/oauth/authorize");
    url.search = new URLSearchParams({
      client_id: app.client_id,
      redirect_uri: app.callback,
      state: flow.state,
      prompt: "select_account",
      code_challenge_method: "S256",
      code_challenge: hash(verifier),
    }).toString();
    const payload = pack(flow);
    return setCookie(
      redirect(url),
      `${payload}.${mac(app.client_secret, payload)}`,
      LOGIN_LIFE,
    );
  }

  async function callback(issuer, p, cookies) {
    const app = await credentials(issuer);
    const matches = cookies.filter((c) => c.startsWith(`${COOKIE}=`));
    requireThat(matches.length === 1);
    const [payload, signature, extra] = matches[0]
      .slice(COOKIE.length + 1)
      .split(".");
    requireThat(
      extra === undefined && same(signature, mac(app.client_secret, payload)),
    );
    const flow = JSON.parse(Buffer.from(payload, "base64url"));
    requireThat(
      flow.expires > now() &&
        same(flow.state, p.state) &&
        addresses.includes(flow.aud),
    );
    const answer = new URLSearchParams();
    if (flow.pageOrigin) {
      requireThat(pageRedirect(flow.back));
      answer.set("iss", issuer);
    }
    answer.set("state", flow.clientState);
    try {
      requireThat(p.code && !p.error);
      const granted = await github(
        "https://github.com/login/oauth/access_token",
        {
          method: "POST",
          body: new URLSearchParams({
            client_id: app.client_id,
            client_secret: app.client_secret,
            redirect_uri: app.callback,
            code: p.code,
            code_verifier: flow.verifier,
          }),
        },
      );
      requireThat(
        typeof granted?.access_token === "string" &&
          granted.access_token.startsWith("ghu_") &&
          granted.token_type?.toLowerCase() === "bearer" &&
          Number.isSafeInteger(granted.expires_in) &&
          granted.expires_in > 0,
      );
      const handoff = random();
      await store.put(`code:${hash(handoff)}`, {
        aud: flow.aud,
        ...(flow.pageOrigin && { pageOrigin: flow.pageOrigin }),
        issuer,
        back: flow.back,
        challenge: flow.challenge,
        access: granted.access_token,
        until: now() + granted.expires_in,
        expires: now() + HANDOFF_LIFE,
      });
      answer.set("code", handoff);
    } catch {
      answer.set("error", "access_denied");
    }
    const separator = flow.back.includes("?") ? "&" : "?";
    return setCookie(redirect(flow.back + separator + answer), "", 0);
  }

  async function token(issuer, p, origin) {
    requireThat(p.client_id === client);
    if (p.grant_type === "refresh_token") {
      requireThat(typeof p.refresh_token === "string");
      const session = await store.get(`refresh:${hash(p.refresh_token)}`);
      requireThat(
        session &&
          session.pageOrigin === origin &&
          (!session.issuer || session.issuer === issuer),
      );
      if (origin) requireThat(pageRedirect(session.back));
      return issue(issuer, session);
    }
    requireThat(
      p.grant_type === "authorization_code" &&
        p.code &&
        /^[\w.~-]{43,128}$/.test(p.code_verifier ?? ""),
    );
    if (origin !== undefined) {
      requireThat(
        pageRedirect(p.redirect_uri) &&
          new URL(p.redirect_uri).origin === origin,
      );
    }
    const code = await store.consume(
      `code:${hash(p.code)}`,
      hash(p.code_verifier),
      p.redirect_uri,
      now(),
    );
    requireThat(
      code &&
        code.pageOrigin === origin &&
        (!code.issuer || code.issuer === issuer),
    );
    const session = {
      aud: code.aud,
      access: code.access,
      expires: code.until,
      issuer,
      ...(origin && { pageOrigin: origin, back: code.back }),
    };
    const refresh = random();
    return issue(issuer, session, refresh);
  }

  async function handle(event, issuer, origin) {
    try {
      const route = `${event.requestContext.http.method} ${event.rawPath}`;
      if (route === "GET /.well-known/openid-configuration") {
        return reply(200, {
          issuer,
          jwks_uri: `${issuer}/.well-known/jwks.json`,
          authorization_endpoint: `${issuer}/oauth2/authorize`,
          token_endpoint: `${issuer}/oauth2/token`,
          revocation_endpoint: `${issuer}/oauth2/revoke`,
          token_endpoint_auth_methods_supported: ["none"],
          revocation_endpoint_auth_methods_supported: ["none"],
          grant_types_supported: ["authorization_code", "refresh_token"],
          code_challenge_methods_supported: ["S256"],
          response_types_supported: ["code"],
          subject_types_supported: ["public"],
          id_token_signing_alg_values_supported: ["RS256"],
        });
      }
      if (route === "GET /.well-known/jwks.json") {
        return reply(200, {
          keys: [
            { ...(await publicKey()), alg: "RS256", use: "sig", kid: keyId },
          ],
        });
      }
      const p = params(event.rawQueryString ?? "");
      if (route === "GET /oauth2/authorize") return await authorize(issuer, p);
      if (route === "GET /github/callback")
        return await callback(issuer, p, event.cookies ?? []);
      if (route === "GET /logout") {
        requireThat(
          p.client_id === client &&
            (env.SIGNED_OUT.split(" ").includes(p.logout_uri) ||
              pageRedirect(p.logout_uri)),
        );
        return setCookie(redirect(p.logout_uri), "", 0);
      }
      if (route === "POST /oauth2/token" || route === "POST /oauth2/revoke") {
        requireThat(
          event.headers?.["content-type"]?.split(";")[0] ===
            "application/x-www-form-urlencoded" &&
            (event.body?.length ?? 0) <= 16384,
        );
        const form = params(
          event.isBase64Encoded
            ? Buffer.from(event.body, "base64").toString()
            : (event.body ?? ""),
        );
        if (route.endsWith("/token")) return await token(issuer, form, origin);
        requireThat(form.client_id === client && form.token);
        const id = `refresh:${hash(form.token)}`;
        const session = await store.get(id);
        if (session) {
          requireThat(
            session.pageOrigin === origin &&
              (!session.issuer || session.issuer === issuer),
          );
          await store.remove(id);
        }
        return reply(200, {});
      }
      return reply(404, {});
    } catch (error) {
      // Provider, SDK and parsing errors can contain tokens or codes.
      return error instanceof Refusal
        ? reply(400, { error: "invalid_grant" })
        : reply(503, { error: "temporarily_unavailable" });
    }
  }

  // Function URL CORS lives here so only discovery, keys and the two form
  // endpoints are readable by a page. Navigations alone use the flow cookie.
  return async (event, issuer) => {
    const method = event.requestContext.http.method;
    const origin = event.headers?.origin;
    const allowedMethod = {
      "/.well-known/openid-configuration": "GET",
      "/.well-known/jwks.json": "GET",
      "/oauth2/token": "POST",
      "/oauth2/revoke": "POST",
    }[event.rawPath];
    if (origin === undefined || !allowedMethod)
      return handle(event, issuer, origin);
    if (!origins.has(origin)) return reply(403, { error: "origin_denied" });
    const cors = { "access-control-allow-origin": origin, vary: "Origin" };
    if (method === "OPTIONS") {
      const requested = event.headers["access-control-request-headers"] ?? "";
      if (
        event.headers["access-control-request-method"] !== allowedMethod ||
        requested
          .split(",")
          .some((h) => h.trim() && h.trim().toLowerCase() !== "content-type")
      ) {
        return reply(403, { error: "preflight_denied" });
      }
      return {
        statusCode: 204,
        headers: {
          ...cors,
          "access-control-allow-methods": allowedMethod,
          "access-control-allow-headers": "content-type",
        },
      };
    }
    const response = await handle(event, issuer, origin);
    Object.assign(response.headers, cors);
    return response;
  };
}

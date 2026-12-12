// The package in a page, in headless Chromium: the page is on an origin of its own and
// calls a stand-in for a deployment, whose device has a service `http` at a stand-in for the test
// app's HTTP service. There is no AWS.
import assert from "node:assert/strict";
import { after, test } from "node:test";
import { closeBrowser, openPage, servePage } from "./browser.mjs";
import { Deployment, TOKEN, token } from "./stand-in.mjs";
import { TestApp } from "./test-app.mjs";

after(closeBrowser);

/** A deployment that takes the page's origin, a test app behind it, and a tab. */
async function ends(t) {
  const deployment = await Deployment.start();
  const app = await TestApp.start();
  deployment.mapsTo("http", app.port);
  const origin = await servePage(t);
  deployment.pageOrigins.push(origin);
  t.after(async () => {
    await deployment.stop();
    await app.stop();
  });
  const page = await openPage(t, origin);
  return { deployment, app, origin, page };
}

test("in a page, fetch gives the app's status, headers and streamed body, and takes a body", async (t) => {
  const { deployment, page } = await ends(t);

  const seen = await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const client = new Client(broker, () => token);
      const { fetch } = client.service("home", "http");
      const hex = async (bytes) =>
        [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))]
          .map((byte) => byte.toString(16).padStart(2, "0"))
          .join("");
      const content = (count) => {
        const bytes = new Uint8Array(Math.ceil(count / 8) * 8);
        const view = new DataView(bytes.buffer);
        for (let n = 0; n < bytes.length / 8; n += 1) {
          view.setBigUint64(n * 8, BigInt(n), true);
        }
        return bytes.subarray(0, count);
      };

      const response = await fetch("/source/1000000");
      const reader = response.body.getReader();
      const chunks = [];
      let length = 0;
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        chunks.push(value);
        length += value.length;
      }
      const body = new Uint8Array(length);
      let at = 0;
      for (const chunk of chunks) {
        body.set(chunk, at);
        at += chunk.length;
      }

      const sent = content(2_000_000);
      const sink = await fetch("/sink", { method: "POST", body: sent });
      const result = {
        status: response.status,
        type: response.headers.get("content-type"),
        chunks: chunks.length,
        body: await hex(body),
        expected: await hex(content(1_000_000)),
        report: await sink.text(),
        sent: `${sent.length} ${await hex(sent)}\n`,
      };
      await client.close();
      return result;
    },
    { broker: deployment.url, token: TOKEN },
  );

  assert.equal(seen.status, 200);
  assert.equal(seen.type, "application/octet-stream");
  assert.ok(seen.chunks > 1, "the body streamed in");
  assert.equal(seen.body, seen.expected);
  assert.equal(seen.report, seen.sent);
});

test("in a page, fetch follows a redirect within the service's origin as fetch does", async (t) => {
  const { deployment, page } = await ends(t);

  const seen = await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const client = new Client(broker, () => token);
      const { fetch } = client.service("home", "http");
      const failure = (asked) =>
        asked.then(
          () => "answered",
          (error) => error.name,
        );

      const followed = await fetch("/redirect/303?to=/request", {
        method: "POST",
        headers: { "content-type": "text/plain" },
        body: "hello",
      });
      const kept = await fetch("/redirect/307?to=/request", {
        method: "POST",
        body: "hello",
      });
      const manual = await fetch("/redirect/302?to=/request", {
        redirect: "manual",
      });
      const result = {
        status: followed.status,
        url: followed.url,
        redirected: followed.redirected,
        seen: await followed.json(),
        kept: await kept.json(),
        manual: [manual.status, manual.headers.get("location")],
        error: await failure(
          fetch("/redirect/302?to=/request", { redirect: "error" }),
        ),
        elsewhere: await failure(
          fetch("/redirect/302?to=http%3A%2F%2Felsewhere.example%2F"),
        ),
        past20: await failure(fetch("/hops/21")),
      };
      await manual.arrayBuffer();
      await client.close();
      return result;
    },
    { broker: deployment.url, token: TOKEN },
  );

  assert.equal(seen.status, 201);
  assert.equal(seen.url, "http://localhost/request");
  assert.equal(seen.redirected, true);
  assert.equal(seen.seen.method, "GET");
  assert.equal(seen.seen.body, "");
  assert.equal(seen.seen.headers["content-type"], undefined);
  assert.equal(seen.kept.method, "POST");
  assert.equal(seen.kept.body, "hello");
  assert.deepEqual(seen.manual, [302, "/request"]);
  assert.equal(seen.error, "TypeError");
  assert.equal(seen.elsewhere, "TypeError");
  assert.equal(seen.past20, "TypeError");
});

test("in a page, a WebSocket holds a live socket to the app", async (t) => {
  const { deployment, app, page } = await ends(t);

  const seen = await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const client = new Client(broker, () => token);
      const { WebSocket } = client.service("home", "http");
      const next = (target, type) =>
        new Promise((resolve) =>
          target.addEventListener(type, resolve, { once: true }),
        );
      const socket = new WebSocket("/websocket");
      await next(socket, "open");
      socket.send("hello");
      const text = (await next(socket, "message")).data;
      // A Blob, as the browser's gives by default.
      socket.send(new Uint8Array([1, 2, 3]));
      const blob = (await next(socket, "message")).data;
      const closed = next(socket, "close");
      socket.close(1000, "done");
      const { code, reason, wasClean } = await closed;
      await client.close();
      return {
        text,
        blob: [...new Uint8Array(await blob.arrayBuffer())],
        isBlob: blob instanceof Blob,
        code,
        reason,
        wasClean,
      };
    },
    { broker: deployment.url, token: TOKEN },
  );

  assert.deepEqual(seen, {
    text: "hello",
    blob: [1, 2, 3],
    isBlob: true,
    code: 1000,
    reason: "done",
    wasClean: true,
  });
  assert.equal(app.upgrades.length, 1);
});

test("in a page, a WebSocket says the encryption protocol of its session, with the browser's randomness", async (t) => {
  const { deployment, page } = await ends(t);
  // As the agent of a tunnel that requires the hybrid key exchange.
  deployment.protocols = ["Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256"];

  const seen = await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const client = new Client(broker, () => token);
      const { WebSocket } = client.service("home", "http");
      const next = (target, type) =>
        new Promise((resolve) =>
          target.addEventListener(type, resolve, { once: true }),
        );
      const socket = new WebSocket("/websocket");
      const before = socket.encryption;
      await next(socket, "open");
      const encryption = socket.encryption;
      socket.send("hello");
      const text = (await next(socket, "message")).data;
      await client.close();
      return { before, encryption, text };
    },
    { broker: deployment.url, token: TOKEN },
  );

  assert.deepEqual(seen, {
    before: null,
    encryption: {
      protocol: "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
      hybrid: true,
    },
    text: "hello",
  });
});

test("in a page, a person's client that is closed has the broker end its session once", async (t) => {
  const { deployment, page } = await ends(t);

  await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const client = new Client(broker, () => token);
      const { fetch, WebSocket } = client.service("home", "http");
      await (await fetch("/source/10")).arrayBuffer();
      const socket = new WebSocket("/websocket");
      await new Promise((resolve) => socket.addEventListener("open", resolve));
      const closed = new Promise((resolve) =>
        socket.addEventListener("close", resolve),
      );
      socket.close(1000, "done");
      await closed;
      await client.close();
    },
    { broker: deployment.url, token: token("ana", "ana") },
  );

  assert.deepEqual(deployment.ended, ["session-1"]);
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
});

test("the page opens the session's WebSocket itself, with no signed headers", async (t) => {
  const { deployment, origin, page } = await ends(t);

  await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const client = new Client(broker, () => token);
      await (await client.service("home", "http").fetch("/source/10")).text();
      await client.close();
    },
    { broker: deployment.url, token: TOKEN },
  );

  assert.equal(deployment.upgrades.length, 1);
  const [headers] = deployment.upgrades;
  // The browser's own, from the page's origin.
  assert.equal(headers.origin, origin);
  assert.match(headers["user-agent"], /HeadlessChrome/);
  const signed = Object.keys(headers).filter(
    (name) => name === "authorization" || name.startsWith("x-amz-"),
  );
  assert.deepEqual(signed, []);
});

test("a tab ends its session 30 minutes after its last stream, unless the page says otherwise", async (t) => {
  const { deployment, page } = await ends(t);

  const limits = await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      const byDefault = new Client(broker, () => token);
      const shorter = new Client(broker, () => token, { idleLimit: 300 });
      await (await shorter.service("home", "http").fetch("/source/10")).text();
      await new Promise((resolve) => setTimeout(resolve, 1000));
      return [byDefault.idleLimit, shorter.idleLimit];
    },
    { broker: deployment.url, token: TOKEN },
  );

  assert.deepEqual(limits, [30 * 60_000, 300]);
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
  assert.deepEqual(deployment.ended, ["session-1"]);
});

test("in a page, the binding gives the core the browser's randomness and the real time", async (t) => {
  const { deployment, page } = await ends(t);
  const began = Date.now();

  await page.evaluate(
    async ({ broker, token }) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      for (let tab = 0; tab < 2; tab += 1) {
        const client = new Client(broker, () => token);
        const socket = new (client.service("home", "http").WebSocket)(
          "/websocket",
        );
        await new Promise((resolve) =>
          socket.addEventListener("open", resolve),
        );
        await client.close();
      }
    },
    { broker: deployment.url, token: TOKEN },
  );

  // The messages of AWS's protocol that the page sent, as they crossed.
  const messages = deployment.crossed
    .filter(([byClient, bytes]) => byClient && bytes[0] !== 0x7b)
    .map(([, bytes]) => bytes);
  assert.ok(messages.length > 4);
  const ids = new Set();
  for (const message of messages) {
    // Where AWS's protocol has a message's date, and its id.
    const date = Number(message.readBigUInt64BE(40));
    assert.ok(began <= date && date <= Date.now(), `${date}`);
    ids.add(message.subarray(48, 56).toString("hex"));
  }
  assert.ok(ids.size > 4);
  const [first, second] = deployment.asked["/sessions"];
  assert.notDeepEqual(first.client_key, second.client_key);
});

test("a page signs its person in with PKCE and an ordinary redirect, and gives the client its token function", async (t) => {
  const { deployment, origin, page } = await ends(t);

  // The person is sent to the sign-in and comes back to the page, with a code.
  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page
      .evaluate(async (broker) => {
        const { PageSignIn } = await import("@zeroae/zae-tunnel");
        await new PageSignIn(broker).signIn();
      }, deployment.url)
      // The page goes away meanwhile.
      .catch(() => {}),
  ]);
  const [asked] = deployment.authorized;
  assert.equal(asked.response_type, "code");
  assert.equal(asked.client_id, deployment.clientId);
  assert.equal(asked.redirect_uri, `${origin}/`);
  assert.equal(asked.scope, deployment.scope);
  // RFC 8707: the token is for this broker alone.
  assert.equal(asked.resource, deployment.url);
  assert.equal(asked.code_challenge_method, "S256");
  assert.match(asked.code_challenge, /^[\w-]{43}$/);
  assert.match(asked.state, /^[\w-]{22,}$/);

  const seen = await page.evaluate(async (broker) => {
    const { Client, PageSignIn } = await import("@zeroae/zae-tunnel");
    const signIn = new PageSignIn(broker);
    const completed = await signIn.complete();
    const client = new Client(broker, signIn.accessToken);
    const response = await client.service("home", "http").fetch("/source/8");
    await response.arrayBuffer();
    await client.close();
    return {
      completed,
      signedIn: signIn.signedIn,
      status: response.status,
      address: location.href,
    };
  }, deployment.url);

  assert.deepEqual(seen, {
    completed: true,
    signedIn: true,
    status: 200,
    // The code is taken off the page's address.
    address: `${origin}/`,
  });
  const [exchanged] = deployment.tokenRequests;
  assert.equal(exchanged.grant_type, "authorization_code");
  assert.equal(exchanged.client_id, deployment.clientId);
  assert.equal(exchanged.client_secret, undefined);
  assert.equal(deployment.asked["/sessions"].length, 1);
});

test("a page takes no code that its own sign-in did not ask for", async (t) => {
  const { deployment, origin, page } = await ends(t);
  await page.goto(`${origin}/?code=code-1&state=somebody-elses`);

  const refused = await page.evaluate(async (broker) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    const signIn = new PageSignIn(broker);
    const error = await signIn.complete().then(
      () => undefined,
      (error) => error,
    );
    const token = await Promise.resolve()
      .then(signIn.accessToken)
      .then(
        () => undefined,
        (error) => error,
      );
    return {
      error: [error?.name, error?.message],
      token: token?.name,
      signedIn: signIn.signedIn,
    };
  }, deployment.url);

  assert.equal(refused.error[0], "sign-in needed");
  assert.equal(refused.token, "sign-in needed");
  assert.equal(refused.signedIn, false);
  assert.deepEqual(deployment.tokenRequests, []);
});

/** Signs the page's person in, as a page does, with the stand-in's sign-in. */
async function signedIn(page, deployment) {
  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page
      .evaluate(async (broker) => {
        const { PageSignIn } = await import("@zeroae/zae-tunnel");
        await new PageSignIn(broker).signIn();
      }, deployment.url)
      // The page goes away meanwhile.
      .catch(() => {}),
  ]);
  const completed = await page.evaluate(async (broker) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    return new PageSignIn(broker).complete();
  }, deployment.url);
  assert.equal(completed, true);
}

/** Signs the page's person out; the page goes to the sign-out page and comes back. */
async function signOut(page, deployment) {
  const back = page.waitForURL(
    (url) => deployment.logouts.length > 0 && url.origin !== deployment.url,
  );
  await page
    .evaluate(async (broker) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      await new PageSignIn(broker).signOut();
    }, deployment.url)
    // The page goes away meanwhile.
    .catch(() => {});
  await back;
}

/** What the page that came back finds of its sign-in. */
function cameBack(page, deployment) {
  return page.evaluate(async (broker) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    const signIn = new PageSignIn(broker);
    const error = await signIn.complete().then(
      () => undefined,
      (error) => error,
    );
    return {
      error: error && [error.name, error.message],
      again: await signIn.complete(),
      signedIn: signIn.signedIn,
      kept: sessionStorage.length,
      address: location.href,
    };
  }, deployment.url);
}

test("a page that signs out ends the sign-in at the user pool's sign-out page, and comes back to its own address", async (t) => {
  const { deployment, origin, page } = await ends(t);
  await signedIn(page, deployment);

  await signOut(page, deployment);

  // OpenID's parameters, and Cognito's own beside them (spec #360, decision 10).
  const [logout] = deployment.logouts;
  assert.match(logout.state, /^[\w-]{22}$/);
  assert.deepEqual(deployment.logouts, [
    {
      client_id: deployment.clientId,
      state: logout.state,
      post_logout_redirect_uri: `${origin}/`,
      logout_uri: `${origin}/`,
    },
  ]);
  const revoked = deployment.tokenRequests.at(-1);
  assert.deepEqual(revoked, {
    token: "the-refresh-token",
    client_id: deployment.clientId,
  });
  assert.deepEqual(await cameBack(page, deployment), {
    error: undefined,
    again: false,
    signedIn: false,
    kept: 0,
    address: `${origin}/`,
  });
});

test("a page whose refresh token could not be revoked still ends the sign-in in the browser, and says so when it comes back", async (t) => {
  const { deployment, origin, page } = await ends(t);
  await signedIn(page, deployment);
  deployment.refuse("/oauth2/revoke", 503, {});

  await signOut(page, deployment);

  assert.equal(deployment.logouts.length, 1);
  const seen = await cameBack(page, deployment);
  assert.deepEqual(seen.error, [
    "sign-out incomplete",
    `${deployment.url}/oauth2/revoke answered 503`,
  ]);
  // Said once, and nothing is kept.
  assert.deepEqual(
    { ...seen, error: undefined },
    {
      error: undefined,
      again: false,
      signedIn: false,
      kept: 0,
      address: `${origin}/`,
    },
  );
});

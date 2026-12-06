// Signs a person in on Cognito's managed login page, as a person in a browser does, with
// no browser: the page is a form that the server renders, and its answer is a redirect.
//
// Measured against the test deployment on 2026-12-04, with managed login's newer
// version: the address that `zae-tunnel auth login` opens redirects to `/login`, whose
// form `primary-form` posts `csrf`, `username`, `password` and an empty
// `cognitoAsfData` with the cookies of the first answer, and the post's answer is a
// 302 to the client's loopback address with the code.

import { start } from "./parts.mjs";

/** How long any one request may take. */
const PATIENCE = 30_000;

/**
 * Signs `username` in at `address`, the authorization request that the command line
 * printed, and hands the code to the command line's loopback address.
 */
export async function signInOnPage(address, username, password) {
  const back = await codeOnPage(address, username, password);
  const handed = await fetch(back, { signal: AbortSignal.timeout(PATIENCE) });
  await handed.arrayBuffer();
}

/**
 * Signs `username` in at `address`, an authorization request, and gives the address on
 * this machine that the sign-in sends the person back to, with the code: the browser
 * example's page takes it there, in the browser.
 */
export async function codeOnPage(address, username, password) {
  const cookies = new Map();
  const ask = async (url, init = {}) => {
    const answer = await fetch(url, {
      ...init,
      redirect: "manual",
      signal: AbortSignal.timeout(PATIENCE),
      headers: {
        ...init.headers,
        cookie: [...cookies].map(([k, v]) => `${k}=${v}`).join("; "),
      },
    });
    for (const cookie of answer.headers.getSetCookie()) {
      const [pair] = cookie.split(";");
      const at = pair.indexOf("=");
      cookies.set(pair.slice(0, at).trim(), pair.slice(at + 1).trim());
    }
    return answer;
  };

  let url = new URL(address);
  let answer = await ask(url);
  for (let hops = 0; isRedirect(answer) && hops < 5; hops += 1) {
    url = new URL(answer.headers.get("location"), url);
    answer = await ask(url);
  }
  if (answer.status !== 200) {
    throw new Error(`the sign-in page answered ${answer.status} at ${url}`);
  }
  const page = await answer.text();
  const form = /<form\b[^>]*\bid="primary-form"[^>]*>/.exec(page)?.[0];
  const action = form && attribute(form, "action");
  const csrf = /<input\b[^>]*\bname="csrf"[^>]*>/.exec(page)?.[0];
  if (!action || !csrf) {
    throw new Error(`the sign-in page at ${url} has no form to sign in with`);
  }

  const body = new URLSearchParams({
    csrf: attribute(csrf, "value") ?? "",
    username,
    password,
    cognitoAsfData: "",
  });
  const posted = await ask(new URL(action, url), {
    method: "POST",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body,
  });
  const back =
    isRedirect(posted) && new URL(posted.headers.get("location"), url);
  // Away from the page's own site, to the command line on this machine.
  const loopback = ["127.0.0.1", "[::1]", "localhost"];
  if (
    !back ||
    back.origin === url.origin ||
    !loopback.includes(back.hostname)
  ) {
    // Not the page's text: it may hold the name that was tried.
    throw new Error(
      `the sign-in was refused: the page answered ${posted.status}, not a redirect to this machine`,
    );
  }
  if (!back.searchParams.has("code")) {
    const error = back.searchParams.get("error") ?? "no code";
    throw new Error(`the sign-in gave no code: ${error}`);
  }
  return back.href;
}

/**
 * Goes to `address`, the sign-out page that `zae-tunnel auth logout` printed, as a browser
 * does, and to the command line's loopback address it sends the run back to.
 *
 * `/logout` answers a 302 to `logout_uri` when it is one of the app client's sign-out
 * URLs, as it is registered, and otherwise to `/login`, which answers 400
 * (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`, "Measured on the
 * test deployment").
 */
export async function signOutOnPage(address) {
  const signal = () => AbortSignal.timeout(PATIENCE);
  const url = new URL(address);
  const answer = await fetch(url, { redirect: "manual", signal: signal() });
  await answer.arrayBuffer();
  const back =
    isRedirect(answer) && new URL(answer.headers.get("location"), url);
  if (!back || back.origin === url.origin || back.hostname !== "127.0.0.1") {
    throw new Error(
      `the sign-out page answered ${answer.status}, not a redirect to this machine`,
    );
  }
  const handed = await fetch(back, { signal: signal() });
  await handed.arrayBuffer();
}

/**
 * Signs out with `zae-tunnel auth logout` (`program`), as the teardown does, on the
 * sign-out page it prints, as a person in a browser does.
 */
export async function signOut(program, broker, { env, log }) {
  const signingOut = start("sign-out", program, ["auth", "logout", broker], {
    env,
    log,
    undoing: true,
  });
  try {
    const address = await signingOut.line(/^https:\/\//, 30_000);
    await signOutOnPage(address);
    await signingOut.line(/^Signed out of /, 30_000);
  } finally {
    await signingOut.stop();
  }
}

const isRedirect = (answer) => answer.status >= 300 && answer.status < 400;

/** An attribute of an HTML tag, with its entities read. */
function attribute(tag, name) {
  const value = new RegExp(`\\b${name}="([^"]*)"`).exec(tag)?.[1];
  return value
    ?.replaceAll("&quot;", '"')
    .replaceAll("&#x27;", "'")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&amp;", "&");
}

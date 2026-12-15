// PROTOTYPE. The SharedWorker that holds the one session. It imports the package's browser
// build by URL: a worker takes no import map.
import { Client } from "/dist/browser.js";
import { createHolder } from "/holder.js";

const params = new URL(location.href).searchParams;
const me = Math.random().toString(36).slice(2, 8);
const makeClient = () => new Client(params.get("broker"), () => params.get("token"), {
  // There is no `document` here, so the package's default would be no idle limit.
  idleLimit: Number(params.get("idle") ?? 30 * 60_000),
});
const report = new WebSocket(`${location.origin.replace("http", "ws")}/report?from=shared&id=${me}`);
const queued = [];
const tell = (event, more = {}) => {
  const text = JSON.stringify({ event, ...more });
  if (report.readyState === 1) report.send(text);
  else queued.push(text);
};
report.onopen = () => queued.splice(0).forEach((t) => report.send(t));
tell("shared-start", { hasDocument: typeof document, defaultIdleLimit: new Client(params.get("broker"), () => "").idleLimit, idleLimit: makeClient().idleLimit });

self.NO_LOCK_WAIT = params.has("nolockwait");
const holder = createHolder({ makeClient, broker: params.get("broker"), token: params.get("token"), me, tell });

// Ending the session when no tab is left (`?end=`). A tab says that it goes, from its
// `pagehide` (`?watch=message`), or its Web Lock comes free (`?watch=lock`). `?grace=`
// is how long to wait for another tab, such as the same one after a reload.
const how = params.get("end");
const tabs = new Set();
const returning = new Set();
let ending;
function gone(tab) {
  if (!tabs.delete(tab) || tabs.size > 0 || !how) return;
  // `?returning`: wait only for a tab that said it would be back, by a `navigate` event.
  const grace = params.has("returning") && !returning.delete(tab) ? 0 : Number(params.get("grace") ?? 0);
  if (grace === 0) holder.end(how);
  else ending = setTimeout(() => holder.end(how), grace);
}

self.onconnect = ({ ports: [tab] }) => {
  tell("shared-connect");
  clearTimeout(ending);
  tabs.add(tab);
  tab.onmessage = async ({ data, ports }) => {
    if (data.type === "returning") returning.add(tab);
    else if (data.type === "going") gone(tab);
    else if (data.type === "back") (clearTimeout(ending), tabs.add(tab));
    else if (data.type === "tab-lock" && params.get("watch") === "lock") navigator.locks.request(data.name, () => gone(tab));
    else if (data.type === "sw-port") holder.swPort(ports[0]);
    else if (data.type === "state") tab.postMessage({ type: "state", ask: data.ask, state: await holder.state() });
    else if (data.type === "ping-ports") tab.postMessage({ type: "state", ask: data.ask, state: await holder.pingPorts() });
  };
  tab.start();
};

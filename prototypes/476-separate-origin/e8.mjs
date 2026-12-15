// E8: is the worker's origin check what keeps one tunnel's page from another's? A device's page at D has the relay's
// origin, so it can reach into the relay, ask the app for a port in the relay's name, and use that port itself.
// node e8.mjs [sandbox]: "sandbox" puts allow-scripts allow-same-origin on the device's frame.
import { launch, startServer, wait } from "./lab.mjs";
const sandbox = process.argv[2] === "sandbox" ? "allow-scripts allow-same-origin" : "";
for (const only of ["", "/_zaet/desk/"]) {
  const srv = await startServer({ strict: true });
  const D = `http://desk.t.localhost:${srv.port}`;
  const b = await launch();
  const p = await (await b.newContext()).newPage();
  await p.goto(`http://a.localhost:${srv.port}/?d=${encodeURIComponent(D)}${only ? `&only=${encodeURIComponent(only)}` : ""}`);
  await p.evaluate(() => start());
  await p.evaluate((s) => { frame("/_zaet/desk/http/index.html", s); }, sandbox);
  await wait(1500);
  const f = p.frames().find((x) => x.url().includes("/_zaet/desk/http/index.html"));
  const out = await f.evaluate(async () => {
    const viaWorker = await fetch(location.origin.replace("desk.", "other.") + "/_zaet/other/http/secret.txt").then((r) => r.text(), (e) => e.name);
    let relay = null;
    for (let i = 0; i < parent.frames.length; i++) { try { if (parent.frames[i].location.pathname === "/relay.html") relay = parent.frames[i]; } catch {} }
    if (!relay) return { viaWorker, relay: "not reached" };
    const port = await new Promise((r) => {
      relay.give = async (taken) => r(taken); // the relay would pass it to the worker; now it comes here
      relay.eval('parent.postMessage({ type: "need-port" }, "*")');
      setTimeout(() => r(null), 3000);
    });
    if (!port) return { viaWorker, relay: "reached", port: "none" };
    const ask = (path) => new Promise((r) => { port.onmessage = (m) => r(`${m.data.status} ${m.data.body.slice(0, 40)}`); port.postMessage({ id: 1, url: location.origin + path, method: "GET" }); setTimeout(() => r("no answer"), 3000); });
    return { viaWorker, relay: "reached", port: "taken", own: await ask("/_zaet/desk/http/style.css"), other: await ask("/_zaet/other/http/secret.txt") };
  });
  console.log(`frame sandbox="${sandbox}" | port ${only ? `tied by the app to ${only}` : "for every tunnel"} ->`, JSON.stringify(out));
  await b.close(); srv.close();
}

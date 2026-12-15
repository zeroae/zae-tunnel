// E7: one origin for every tunnel, or one for each. What a page of one tunnel reads of another's.
import { launch, startServer, wait } from "./lab.mjs";
const strict = process.argv[2] === "strict"; const srv = await startServer({ strict }); console.log("worker declines URLs of other origins:", strict); const P = srv.port; const A = `http://a.localhost:${P}`;
const b = await launch(); const ctx = await b.newContext();
const probe = (fr, url, mode) => fr.evaluate(async ([url, mode]) => { try { const r = await fetch(url, { mode }); return r.type + " " + r.status + " " + (r.type === "opaque" ? "(body not readable)" : (await r.text())); } catch (e) { return "ERR " + e.name; } }, [url, mode]);
{ const D = `http://d.t.localhost:${P}`; const p = await ctx.newPage(); await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); const fr = p.frames().find((f) => f.url().startsWith(D + "/relay"));
  console.log("one origin for every tunnel: the page of tunnel 'desk' fetches tunnel 'other' ->", await probe(fr, "/_zaet/other/http/secret.txt", "cors")); await p.close(); }
{ const D = `http://desk.t.localhost:${P}`, O = `http://other.t.localhost:${P}`; const p = await ctx.newPage(); await p.goto(A + "/?d=" + encodeURIComponent(D)); await p.evaluate(() => start()); const fr = p.frames().find((f) => f.url().startsWith(D + "/relay"));
  console.log("an origin for each tunnel: the page at desk.t fetches other.t/... (cors)    ->", await probe(fr, O + "/_zaet/other/http/secret.txt", "cors"));
  console.log("an origin for each tunnel: the same with no-cors (as a tag does)            ->", await probe(fr, O + "/_zaet/other/http/secret.txt", "no-cors"));
  console.log("   requests that desk.t's worker saw for other.t's URL:", srv.log.filter((l) => l.startsWith("SW") && l.includes("secret")).length, "(its fetch event gets any URL its page asks for)"); }
await b.close(); srv.close();

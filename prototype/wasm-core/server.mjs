// Dev server: static files from web/ and pkg/, plus /creds.json read from .creds.json at request time. PROTOTYPE.
import http from "node:http"; import fs from "node:fs"; import path from "node:path";
const root = path.dirname(new URL(import.meta.url).pathname);
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
export function serve(port = 0) {
  const s = http.createServer((req, res) => {
    const u = req.url.split("?")[0];
    if (u === "/creds.json") { res.setHeader("content-type", "application/json"); return res.end(fs.readFileSync(path.join(root, ".creds.json"))); }
    const f = [path.join(root, "web", u), path.join(root, u)].find(p => p.startsWith(root) && fs.existsSync(p) && fs.statSync(p).isFile());
    if (!f) { res.statusCode = 404; return res.end("nope"); }
    res.setHeader("content-type", types[path.extname(f)] || "application/octet-stream"); res.end(fs.readFileSync(f));
  });
  return new Promise(r => s.listen(port, "127.0.0.1", () => r(s)));
}

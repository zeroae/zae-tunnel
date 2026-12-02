// Dev server: static files from web/ and pkg/. PROTOTYPE.
import http from "node:http"; import fs from "node:fs"; import path from "node:path";
const root = path.dirname(new URL(import.meta.url).pathname);
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
export function serve(port) {
  const s = http.createServer((req, res) => {
    const u = req.url.split("?")[0];
    const f = [path.join(root, "web", u), path.join(root, u)].find(p => p.startsWith(root) && !p.includes("node_modules") && fs.existsSync(p) && fs.statSync(p).isFile());
    if (!f) { res.statusCode = 404; return res.end("nope"); }
    res.setHeader("content-type", types[path.extname(f)] || "application/octet-stream"); res.end(fs.readFileSync(f));
  });
  return new Promise(r => s.listen(port, "127.0.0.1", () => r(s)));
}

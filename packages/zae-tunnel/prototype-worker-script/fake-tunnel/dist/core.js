const CORE = new URL("./core.wasm", import.meta.url);
export async function core() { const r = await fetch(CORE); const b = await r.arrayBuffer(); await WebAssembly.compile(b); return `core ok (${b.byteLength} bytes)`; }

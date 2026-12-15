// PROTOTYPE (#472). A throwaway app that uses the package's page link through Vite.
import { SharedLink } from "./pkg/link.js";

const b64 = (s) =>
  btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
window.RUN = async (broker) => {
  const token = `e30.${b64(JSON.stringify({ sub: "vite", exp: Math.floor(Date.now() / 1000) + 3600 }))}.vite`;
  const link = new SharedLink({ broker, accessToken: () => token });
  const svc = link.service("home", "http");
  const bytes = (await (await svc.fetch("/source/1000000")).arrayBuffer())
    .byteLength;
  const ws = new svc.WebSocket("/websocket");
  const echoed = await new Promise((resolve, reject) => {
    ws.onopen = () => ws.send("hello");
    ws.onmessage = (e) => resolve(e.data);
    ws.onerror = (e) => reject(e.error);
  });
  ws.close();
  return { bytes, echoed, encryptionAtOpen: ws.encryption?.protocol ?? null };
};

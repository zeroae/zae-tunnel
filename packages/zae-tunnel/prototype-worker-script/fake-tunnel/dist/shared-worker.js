import { core } from "./core.js";
globalThis.onconnect = async ({ ports: [p] }) => { let said; try { said = await core(); } catch (e) { said = "core FAILED: " + e.message; } p.postMessage(`worker up, ${said}`); };

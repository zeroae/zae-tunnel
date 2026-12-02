// Minimal SigV4 (POST /, JSON body) with WebCrypto. PROTOTYPE.
const enc = new TextEncoder();
const hex = b => [...new Uint8Array(b)].map(x => x.toString(16).padStart(2, "0")).join("");
const sha = async s => hex(await crypto.subtle.digest("SHA-256", enc.encode(s)));
async function hmac(key, s) {
  const k = await crypto.subtle.importKey("raw", key, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return new Uint8Array(await crypto.subtle.sign("HMAC", k, enc.encode(s)));
}
export async function ssmCall(c, target, bodyObj) {
  const host = `ssm.${c.region}.amazonaws.com`, body = JSON.stringify(bodyObj);
  const now = new Date().toISOString().replace(/[-:]/g, "").replace(/\.\d+/, ""), day = now.slice(0, 8);
  const hdrs = { "content-type": "application/x-amz-json-1.1", host, "x-amz-date": now, "x-amz-security-token": c.sessionToken, "x-amz-target": target };
  const names = Object.keys(hdrs).sort(), signed = names.join(";");
  const canon = ["POST", "/", "", names.map(n => `${n}:${hdrs[n]}\n`).join(""), signed, await sha(body)].join("\n");
  const scope = `${day}/${c.region}/ssm/aws4_request`;
  const sts = ["AWS4-HMAC-SHA256", now, scope, await sha(canon)].join("\n");
  let k = await hmac(enc.encode("AWS4" + c.secretAccessKey), day);
  for (const p of [c.region, "ssm", "aws4_request"]) k = await hmac(k, p);
  const sig = hex(await hmac(k, sts));
  const { host: _h, ...send } = hdrs; // browser sets Host itself
  send.authorization = `AWS4-HMAC-SHA256 Credential=${c.accessKeyId}/${scope}, SignedHeaders=${signed}, Signature=${sig}`;
  return fetch(`https://${host}/`, { method: "POST", headers: send, body });
}

# Step 1: unsigned WebSocket + full Port session with a stdlib-ish Python client. PROTOTYPE.
# usage: uv run --with boto3 --with websockets probe_py.py [PORT] [--no-origin]
import asyncio, hashlib, json, struct, sys, time, uuid, boto3, websockets
c = json.load(open(".creds.json"))
import os
COMP = "deflate" if os.environ.get("COMP","1")=="1" else None
UA = os.environ.get("UA") or None
PORT = sys.argv[1] if len(sys.argv) > 1 else "9101"
ssm = boto3.client("ssm", region_name=c["region"], aws_access_key_id=c["accessKeyId"], aws_secret_access_key=c["secretAccessKey"], aws_session_token=c["sessionToken"])
r = ssm.start_session(Target=c["node"], DocumentName="AWS-StartPortForwardingSession", Parameters={"portNumber":[PORT],"localPortNumber":["0"]})
print("StartSession:", {k: (v if k!="TokenValue" else v[:6]+"...") for k,v in r.items() if k!="ResponseMetadata"}, r["ResponseMetadata"]["HTTPStatusCode"])
def pack(mtype, seq, flags, ptype, payload):
    mid = uuid.uuid4().bytes; mid = mid[8:]+mid[:8]
    return struct.pack(">I32sIQqQ16s32sII", 116, mtype.encode().ljust(32), 1, int(time.time()*1000), seq, flags, mid, hashlib.sha256(payload).digest(), ptype, len(payload)) + payload
def unpack(b):
    hl, mt, sv, cd, seq, fl, mid, dg, pt, pl = struct.unpack(">I32sIQqQ16s32sII", b[:120])
    mid = mid[8:]+mid[:8]
    return dict(type=mt.rstrip(b"\0 ").decode(), seq=seq, flags=fl, id=str(uuid.UUID(bytes=mid)), ptype=pt, payload=b[hl+4:hl+4+pl])
async def main():
    url = r["StreamUrl"]
    print("StreamUrl host/path:", url.split("?")[0][:80], "| has query:", "?" in url)
    try:
        ws = await websockets.connect(url, max_size=None, compression=COMP, user_agent_header=UA)   # no Authorization header, no Origin
    except Exception as e:
        print("UPGRADE FAILED:", repr(e)); return
    print("upgrade ok:", ws.response.status_code, ws.response.reason_phrase, dict(ws.response.headers.raw_items()) if hasattr(ws.response.headers,"raw_items") else list(ws.response.headers.items()))
    await ws.send(json.dumps({"MessageSchemaVersion":"1.0","RequestId":str(uuid.uuid4()),"TokenValue":r["TokenValue"],"ClientId":str(uuid.uuid4()),"ClientVersion":"1.2.764.0"}))
    seq = 0; expect = 0
    async def ack(m):
        await ws.send(pack("acknowledge",0,3,0,json.dumps({"AcknowledgedMessageType":m["type"],"AcknowledgedMessageId":m["id"],"AcknowledgedMessageSequenceNumber":m["seq"],"IsSequentialMessage":True}).encode()))
    async def send(ptype,data):
        nonlocal seq
        await ws.send(pack("input_stream_data",seq,0,ptype,data)); seq+=1
    smux = b""; step = 0
    try:
        while True:
            raw = await asyncio.wait_for(ws.recv(), 20)
            if isinstance(raw,str): print("TEXT:",raw); continue
            m = unpack(raw)
            print("<-", m["type"], "seq",m["seq"],"ptype",m["ptype"], m["payload"][:200])
            if m["type"]=="acknowledge": continue
            if m["type"]=="channel_closed": print("closed"); break
            await ack(m)
            if m["ptype"]==5:
                req = json.loads(m["payload"]); acts=[]
                for a in req["RequestedClientActions"]:
                    acts.append({"ActionType":a["ActionType"],"ActionStatus":1 if a["ActionType"]=="SessionType" else 3,"ActionResult":None,"Error":""})
                await send(6, json.dumps({"ClientVersion":"1.2.764.0","ProcessedClientActions":acts,"Errors":[]}).encode())
            elif m["ptype"]==7:
                # smux SYN stream 3, then HTTP-ish websocket upgrade
                await send(1, struct.pack("<BBHI",1,0,0,3))
                req = f"GET / HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n".encode()
                await send(1, struct.pack("<BBHI",1,2,len(req),3)+req)
            elif m["ptype"]==1:
                smux += m["payload"]
                if b"\r\n\r\n" in smux: print("INNER RESPONSE:", smux[:300]); break
    except asyncio.TimeoutError: print("timeout waiting")
    except websockets.ConnectionClosed as e: print("WS closed:", e)
    await ws.close()
try: asyncio.run(main())
finally:
    print("terminate:", ssm.terminate_session(SessionId=r["SessionId"])["SessionId"])

# PROTOTYPE #480: the waker. CloudFront's function sends it a request while the machine is taken to be
# asleep. It starts the machine, waits until the edge answers through CloudFront (which includes a first
# stream to the device), then sends the client back: 307 to the same URL, so that the browser sends the
# same method and body again, with a short cookie that makes the function choose the machine at once,
# ahead of the store. A WebSocket cannot follow a redirect: it gets 503 and the app reconnects.
import json, os, time, urllib.request, urllib.error
import boto3

ec2 = boto3.client("ec2")
ARN = os.environ["KVS_ARN"]
COOKIE_S = 45  # the store's lag (27 to 30 s) and a margin
HOLD = 50.0  # CloudFront waits 60 s for the origin
cold = time.time()


def write(value):
    kvs = boto3.client("cloudfront-keyvaluestore")
    etag = kvs.describe_key_value_store(KvsARN=ARN)["ETag"]
    try:
        kvs.put_key(KvsARN=ARN, Key="awake", Value=value, IfMatch=etag)
    except Exception as e:  # another call wrote meanwhile
        print("write lost", type(e).__name__)


def state():
    return ec2.describe_instances(InstanceIds=[os.environ["INSTANCE_ID"]])["Reservations"][0]["Instances"][0]["State"]["Name"]


def health(host, limit, path="/__health"):
    q = urllib.request.Request(f"https://{host}{path}", headers={
        "x-proto-secret": os.environ["SECRET"], "cookie": "__Host-zt-awake=9999999999", "user-agent": "proto480-waker"})
    try:
        with urllib.request.urlopen(q, timeout=limit) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, None
    except Exception as e:
        return type(e).__name__, None


def handler(event, context):
    if "write" in event:
        return write(event["write"])
    t0 = time.time()
    h = {k.lower(): v for k, v in (event.get("headers") or {}).items()}
    if h.get("x-proto-secret") != os.environ["SECRET"]:
        return {"statusCode": 403, "body": "no"}
    http = event["requestContext"]["http"]
    if event.get("rawPath") == "/__status":  # the function's cf.fetch: fast, and it starts nothing
        st = state()
        code = health("probe." + os.environ["HEALTH_DOMAIN"], 0.5, "/__stats")[0] if st == "running" else None
        print("STATUS " + json.dumps({"t0": t0, "state": st, "edge": code, "ms": round((time.time() - t0) * 1000), "cold": t0 - cold < 3}))
        return {"statusCode": 200 if code == 200 else 503, "headers": {"cache-control": "no-store"}, "body": ""}
    host = h.get("x-proto-host", "probe." + os.environ["HEALTH_DOMAIN"])
    upgrade = "upgrade" in h or "sec-websocket-key" in h
    out = {"id": context.aws_request_id[:8], "t0": t0, "method": http["method"], "path": event.get("rawPath"), "upgrade": upgrade,
           "cold": t0 - cold < 3, "how": h.get("x-proto-how"), "bodyBytes": len(event.get("body") or "")}
    st = out["state"] = state()
    while st in ("stopping", "shutting-down") and time.time() - t0 < HOLD:
        time.sleep(1)
        st = state()
    if st != out["state"]:
        out["waitedForStop"] = round(time.time() - t0, 2)
    if st == "stopped":
        out["startCall"] = time.time()
        r = ec2.start_instances(InstanceIds=[os.environ["INSTANCE_ID"]])
        out["startReturned"] = time.time()
        out["previous"] = r["StartingInstances"][0]["PreviousState"]["Name"]
    ok, seen, polls = False, [], 0
    while st not in ("stopping",) and time.time() - t0 < HOLD:
        polls += 1
        code, body = health(host, max(1.0, HOLD - (time.time() - t0)))  # never past the function's own limit
        if code == 200:
            ok, out["health"], out["healthy"] = True, body, time.time()
            break
        if not seen or seen[-1][1] != code:
            seen.append((round(time.time() - t0, 2), code))
        time.sleep(0.25)
    out.update(ok=ok, polls=polls, seen=seen, t1=time.time())
    print("WAKE " + json.dumps(out))
    short = {k: out.get(k) for k in ("id", "t0", "state", "startCall", "startReturned", "healthy", "health", "previous", "waitedForStop", "cold", "polls", "bodyBytes")}
    headers = {"x-waker": json.dumps(short), "cache-control": "no-store"}
    if not ok:
        headers["retry-after"] = "2"
        if http["method"] == "GET" and "text/html" in h.get("accept", "") and not upgrade:
            headers["content-type"] = "text/html"
            return {"statusCode": 503, "headers": headers, "body": "<!doctype html><meta http-equiv=refresh content=2><title>waking</title>Waking up."}
        return {"statusCode": 503, "headers": headers, "body": "waking"}
    boto3.client("lambda").invoke(FunctionName=context.function_name, InvocationType="Event", Payload=json.dumps({"write": "1"}))
    cookies = [f"__Host-zt-awake={int(time.time()) + COOKIE_S}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={COOKIE_S}"]
    if upgrade:
        return {"statusCode": 503, "headers": headers, "cookies": cookies, "body": "awake now: reconnect"}
    headers["location"] = event["rawPath"] + ("?" + event["rawQueryString"] if event.get("rawQueryString") else "")
    return {"statusCode": 307, "headers": headers, "cookies": cookies, "body": ""}

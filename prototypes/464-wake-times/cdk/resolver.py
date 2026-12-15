import os, time, json, boto3
cl = boto3.client("lambda-microvms")
lam = boto3.client("lambda")
cache = {}
def handler(event, ctx):
    h = {k.lower(): v for k, v in ((event or {}).get("headers") or {}).items()}
    if h.get("x-proto-secret") != os.environ["SECRET"]:
        return {"statusCode": 403, "body": "no"}
    items = cl.list_microvms()["items"]
    live = [m for m in items if m["state"] in ("RUNNING", "SUSPENDED")]
    if live:
        m = live[0]; mid = m["microvmId"]
        c = cache.get(mid)
        if not c or time.time() - c["t"] > 1800:
            ep = m.get("endpoint") or cl.get_microvm(microvmIdentifier=mid)["endpoint"]
            tok = cl.create_microvm_auth_token(microvmIdentifier=mid, expirationInMinutes=60, allowedPorts=[{"allPorts": {}}])["authToken"]["X-aws-proxy-auth"]
            c = cache[mid] = {"t": time.time(), "endpoint": ep, "token": tok}
        out = {"endpoint": c["endpoint"], "token": c["token"], "state": m["state"], "id": mid}
    elif [m for m in items if m["state"] == "PENDING"]:
        out = {"state": "pending"}
    else:
        r = cl.run_microvm(imageIdentifier=os.environ["IMAGE"],
            ingressNetworkConnectors=["arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:HTTP_INGRESS"],
            egressNetworkConnectors=["arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:INTERNET_EGRESS"],
            idlePolicy={"autoResumeEnabled": True, "maxIdleDurationSeconds": 3000, "suspendedDurationSeconds": 28000},
            maximumDurationInSeconds=28800, clientToken="wake-%d" % int(time.time() // 20))
        out = {"state": "started", "id": r["microvmId"]}
    return {"statusCode": 200, "headers": {"content-type": "application/json"}, "body": json.dumps(out)}

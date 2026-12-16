# PROTOTYPE #479: finds or starts the MicroVM, mints a token, and writes the record that the CloudFront
# function reads: "good-until|endpoint|token", good-until being the earlier of the token's end and the
# MicroVM's 8 hours, less a margin. The write is made by a second, asynchronous call, so that the function
# does not wait for it.
import os, time, json, boto3

cl = boto3.client("lambda-microvms")
MARGIN = 300
cache = {}
made = {}


def write(record):
    kvs = boto3.client("cloudfront-keyvaluestore")
    arn = os.environ["KVS_ARN"]
    t = time.time()
    etag = kvs.describe_key_value_store(KvsARN=arn)["ETag"]
    try:
        kvs.put_key(KvsARN=arn, Key="mvm", Value=record, IfMatch=etag)
    except Exception as e:  # another call wrote meanwhile
        print("write lost", type(e).__name__)
        return
    print("wrote the record in", round(time.time() - t, 2))


def handler(event, ctx):
    if "write" in event:
        return write(event["write"])
    h = {k.lower(): v for k, v in (event.get("headers") or {}).items()}
    if h.get("x-proto-secret") != os.environ["SECRET"]:
        return {"statusCode": 403, "body": "no"}
    t0 = time.time()
    image = os.environ["IMAGE"]
    items = [m for m in cl.list_microvms()["items"] if m["imageArn"] == image]
    live = [m for m in items if m["state"] in ("RUNNING", "SUSPENDED", "SUSPENDING")]
    if live:
        m = live[0]
        mid = m["microvmId"]
        c = cache.get(mid)
        if not c or c["until"] - time.time() < 600:
            ep = cl.get_microvm(microvmIdentifier=mid)["endpoint"]
            minted = time.time()
            tok = cl.create_microvm_auth_token(microvmIdentifier=mid, expirationInMinutes=60,
                                               allowedPorts=[{"allPorts": {}}])["authToken"]["X-aws-proxy-auth"]
            until = int(min(minted + 3600, m["startedAt"].timestamp() + 28800) - MARGIN)
            c = cache[mid] = {"until": until, "endpoint": ep, "token": tok}
        record = "%d|%s|%s" % (c["until"], c["endpoint"], c["token"])
        if made.get(mid) != c["until"] or time.time() - made.get("at", 0) > 40:
            made[mid], made["at"] = c["until"], time.time()
            boto3.client("lambda").invoke(FunctionName=ctx.function_name, InvocationType="Event",
                                          Payload=json.dumps({"write": record}))
        out = {"endpoint": c["endpoint"], "token": c["token"], "state": m["state"], "id": mid}
    elif [m for m in items if m["state"] == "PENDING"]:
        out = {"state": "pending"}
    else:
        r = cl.run_microvm(
            imageIdentifier=image,
            ingressNetworkConnectors=["arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:HTTP_INGRESS"],
            egressNetworkConnectors=["arn:aws:lambda:us-east-1:aws:network-connector:aws-network-connector:INTERNET_EGRESS"],
            idlePolicy={"autoResumeEnabled": True, "maxIdleDurationSeconds": 900, "suspendedDurationSeconds": 7200},
            maximumDurationInSeconds=28800, clientToken="wake-%d" % int(time.time() // 20))
        out = {"state": "started", "id": r["microvmId"]}
    print(json.dumps({"state": out.get("state"), "took": round(time.time() - t0, 3)}))
    return {"statusCode": 200, "headers": {"content-type": "application/json"}, "body": json.dumps(out)}

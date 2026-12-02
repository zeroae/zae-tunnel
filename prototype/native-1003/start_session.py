# usage: uv run --with boto3 start_session.py  -> prints StartSession JSON (StreamUrl, TokenValue, SessionId); terminate with terminate_session.py ID
import json, boto3, sys, os
c = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)),"..","wasm-core",".creds.json")))
ssm = boto3.client("ssm", region_name=c["region"], aws_access_key_id=c["accessKeyId"], aws_secret_access_key=c["secretAccessKey"], aws_session_token=c["sessionToken"])
if len(sys.argv) > 1: print(ssm.terminate_session(SessionId=sys.argv[1])["SessionId"], file=sys.stderr); sys.exit()
r = ssm.start_session(Target=c["node"], DocumentName="AWS-StartPortForwardingSession", Parameters={"portNumber": [os.environ.get("PORT","9150")], "localPortNumber": ["0"]})
print(json.dumps({k: r[k] for k in ("SessionId", "StreamUrl", "TokenValue")}))

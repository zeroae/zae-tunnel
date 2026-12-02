# usage: uv run --with boto3 start_session.py  -> prints StartSession JSON (StreamUrl, TokenValue, SessionId); terminate with terminate_session.py ID
import json, boto3, sys
c = json.load(open(".creds.json"))
ssm = boto3.client("ssm", region_name=c["region"], aws_access_key_id=c["accessKeyId"], aws_secret_access_key=c["secretAccessKey"], aws_session_token=c["sessionToken"])
if len(sys.argv) > 1: print(ssm.terminate_session(SessionId=sys.argv[1])["SessionId"], file=sys.stderr); sys.exit()
r = ssm.start_session(Target=c["node"], DocumentName="AWS-StartPortForwardingSession", Parameters={"portNumber": ["9101"], "localPortNumber": ["0"]})
print(json.dumps({k: r[k] for k in ("SessionId", "StreamUrl", "TokenValue")}))

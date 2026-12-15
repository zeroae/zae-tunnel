// PROTOTYPE #464: candidate (d): a Lambda MicroVM behind CloudFront. A CloudFront Function reads the MicroVM's
// endpoint and its token from a key-value store and sends the visitor there.
import { CfnOutput, Duration, Stack } from "aws-cdk-lib";
import * as cf from "aws-cdk-lib/aws-cloudfront";
import * as origins from "aws-cdk-lib/aws-cloudfront-origins";
import { SECRET, role } from "./waker.ts";
import { Fn } from "aws-cdk-lib";
import { ManagedPolicy, PolicyStatement } from "aws-cdk-lib/aws-iam";
import { Architecture, Code, Function as LFn, FunctionUrlAuthType, Runtime } from "aws-cdk-lib/aws-lambda";

export function microvmStack(stack: Stack) {
  const kvs = new cf.KeyValueStore(stack, "Kvs", { keyValueStoreName: "zae-tunnel-proto-464-microvm" });
  const code = `import cf from 'cloudfront';
const kvs = cf.kvs();
async function handler(event) {
  var req = event.request;
  var h = req.headers['x-proto-secret'];
  if (!h || h.value !== '${SECRET}') { return { statusCode: 403, statusDescription: 'Forbidden' }; }
  var ep = await kvs.get('endpoint');
  var tok = await kvs.get('token');
  cf.updateRequestOrigin({ domainName: ep, customHeaders: { 'x-aws-proxy-auth': tok } });
  return req;
}`;
  const fn = new cf.Function(stack, "Fn", { code: cf.FunctionCode.fromInline(code), runtime: cf.FunctionRuntime.JS_2_0, keyValueStore: kvs });
  fn.node.addDependency(kvs);
  const d = new cf.Distribution(stack, "Dist", {
    comment: "zae-tunnel-proto-464 microvm",
    defaultBehavior: {
      origin: new origins.HttpOrigin("placeholder.example.com", {
        protocolPolicy: cf.OriginProtocolPolicy.HTTPS_ONLY,
        readTimeout: Duration.seconds(60),
        connectionAttempts: 1,
        connectionTimeout: Duration.seconds(5),
      }),
      cachePolicy: cf.CachePolicy.CACHING_DISABLED,
      originRequestPolicy: cf.OriginRequestPolicy.ALL_VIEWER_EXCEPT_HOST_HEADER,
      allowedMethods: cf.AllowedMethods.ALLOW_ALL,
      viewerProtocolPolicy: cf.ViewerProtocolPolicy.HTTPS_ONLY,
      functionAssociations: [{ function: fn, eventType: cf.FunctionEventType.VIEWER_REQUEST }],
    },
  });
  // The other way: a resolver (a Lambda function URL, an origin of the distribution) that the function calls once per
  // request with cf.fetch, in place of reading the key-value store.
  const r = role(stack, "resolver", "lambda.amazonaws.com");
  r.addManagedPolicy(new ManagedPolicy(stack, "ResolverPolicy", {
    managedPolicyName: `PowerUserPB-${stack.stackName}-resolver`,
    statements: [new PolicyStatement({ actions: ["lambda:*", "logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], resources: ["*"] })],
  }));
  const resolver = new LFn(stack, "Resolver", {
    runtime: Runtime.PYTHON_3_13, architecture: Architecture.ARM_64, handler: "index.handler", role: r, memorySize: 256, timeout: Duration.seconds(30),
    environment: { SECRET, IMAGE: process.env.IMG ?? "" },
    code: Code.fromAsset(process.env.RESOLVER_DIR!),
  });
  const rurl = resolver.addFunctionUrl({ authType: FunctionUrlAuthType.NONE });
  const rdomain = Fn.select(2, Fn.split("/", rurl.url));
  const code2 = `import cf from 'cloudfront';
async function handler(event) {
  var req = event.request;
  var h = req.headers['x-proto-secret'];
  if (!h || h.value !== '${SECRET}') { return { statusCode: 403, statusDescription: 'Forbidden' }; }
  var j = null;
  try { var r = await cf.fetch('/resolve', { originId: 'resolver', includeBody: true }); j = await r.json(); } catch (e) { j = { err: String(e).slice(0, 80) }; }
  if (!j || !j.endpoint) { return { statusCode: 503, statusDescription: 'Service Unavailable', headers: { 'retry-after': { value: '1' }, 'x-resolver': { value: JSON.stringify(j || {}).slice(0, 120) } } }; }
  cf.updateRequestOrigin({ domainName: j.endpoint, customHeaders: { 'x-aws-proxy-auth': j.token } });
  return req;
}`;
  const fn2 = new cf.Function(stack, "FnResolver", { code: cf.FunctionCode.fromInline(code2), runtime: cf.FunctionRuntime.JS_2_0 });
  const d2 = new cf.Distribution(stack, "DistResolver", {
    comment: "zae-tunnel-proto-464 microvm resolver",
    defaultBehavior: {
      origin: new origins.HttpOrigin("placeholder.example.com", { protocolPolicy: cf.OriginProtocolPolicy.HTTPS_ONLY, readTimeout: Duration.seconds(60), connectionAttempts: 1, connectionTimeout: Duration.seconds(5) }),
      cachePolicy: cf.CachePolicy.CACHING_DISABLED,
      originRequestPolicy: cf.OriginRequestPolicy.ALL_VIEWER_EXCEPT_HOST_HEADER,
      allowedMethods: cf.AllowedMethods.ALLOW_ALL,
      viewerProtocolPolicy: cf.ViewerProtocolPolicy.HTTPS_ONLY,
      functionAssociations: [{ function: fn2, eventType: cf.FunctionEventType.VIEWER_REQUEST }],
    },
  });
  const cfn2 = d2.node.defaultChild as cf.CfnDistribution;
  cfn2.addPropertyOverride("DistributionConfig.Origins.1", {
    Id: "resolver", DomainName: rdomain,
    CustomOriginConfig: { OriginProtocolPolicy: "https-only", HTTPSPort: 443, OriginSSLProtocols: ["TLSv1.2"] },
    OriginCustomHeaders: [{ HeaderName: "X-Proto-Secret", HeaderValue: SECRET }],
  });
  new CfnOutput(stack, "ResolverDomain", { value: d2.distributionDomainName });
  new CfnOutput(stack, "ResolverDistId", { value: d2.distributionId });
  new CfnOutput(stack, "Domain", { value: d.distributionDomainName });
  new CfnOutput(stack, "DistId", { value: d.distributionId });
  new CfnOutput(stack, "KvsArn", { value: kvs.keyValueStoreArn });
}

const RESOLVER = `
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
`;

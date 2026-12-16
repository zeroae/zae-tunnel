// PROTOTYPE #479: CloudFront in front of the MicroVM. One function refuses every request without the
// secret, then reads the MicroVM's address and token from the key-value store, and asks the resolver only
// when the record is missing or past its time.
import { CfnOutput, Duration, Fn, type Stack } from "aws-cdk-lib";
import { Certificate, CertificateValidation } from "aws-cdk-lib/aws-certificatemanager";
import * as cf from "aws-cdk-lib/aws-cloudfront";
import * as origins from "aws-cdk-lib/aws-cloudfront-origins";
import { PolicyStatement } from "aws-cdk-lib/aws-iam";
import { Architecture, Code, FunctionUrlAuthType, Function as LFn, Runtime } from "aws-cdk-lib/aws-lambda";
import { ARecord, AaaaRecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { CloudFrontTarget } from "aws-cdk-lib/aws-route53-targets";
import { role } from "./common.ts";

export const DOMAIN = "proto479.dev.zeroae.com";
export const NAMES = ["t3", "probe", "app"];

export function front(stack: Stack, secret: string, image: string) {
  const zone = HostedZone.fromHostedZoneAttributes(stack, "Zone", { hostedZoneId: "Z09050402C7KC169LJYEU", zoneName: "dev.zeroae.com" });
  const cert = new Certificate(stack, "Cert", { domainName: `*.${DOMAIN}`, validation: CertificateValidation.fromDns(zone) });
  const kvs = new cf.KeyValueStore(stack, "Kvs", { keyValueStoreName: "zae-tunnel-proto-479" });

  const r = role(stack, "resolver", "lambda.amazonaws.com");
  r.addToPolicy(new PolicyStatement({ actions: ["lambda:*"], resources: ["*"] }));
  r.addToPolicy(new PolicyStatement({ actions: ["cloudfront-keyvaluestore:DescribeKeyValueStore", "cloudfront-keyvaluestore:PutKey", "cloudfront-keyvaluestore:GetKey"], resources: [kvs.keyValueStoreArn] }));
  r.addToPolicy(new PolicyStatement({ actions: ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], resources: ["*"] }));
  const resolver = new LFn(stack, "Resolver", {
    runtime: Runtime.PYTHON_3_13, architecture: Architecture.ARM_64, handler: "index.handler", role: r,
    memorySize: 512, timeout: Duration.seconds(30), retryAttempts: 0,
    environment: { SECRET: secret, IMAGE: image, KVS_ARN: kvs.keyValueStoreArn },
    code: Code.fromAsset(process.env.RESOLVER_DIR!),
  });
  const url = resolver.addFunctionUrl({ authType: FunctionUrlAuthType.NONE });

  const code = `import cf from 'cloudfront';
const kvs = cf.kvs();
const S = '${secret}';
function refuse(status, text, how) { return { statusCode: status, statusDescription: text, headers: { 'retry-after': { value: '1' }, 'x-proto-how': { value: how } } }; }
async function handler(event) {
  var req = event.request;
  if (req.uri === '/__enter' && req.querystring.s && req.querystring.s.value === S) {
    return { statusCode: 303, statusDescription: 'See Other', headers: { location: { value: '/' } },
      cookies: { '__Host-proto479': { value: S, attributes: 'Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=86400' } } };
  }
  var h = req.headers['x-proto-secret'];
  var c = req.cookies['__Host-proto479'];
  if (!((h && h.value === S) || (c && c.value === S))) { return { statusCode: 403, statusDescription: 'Forbidden' }; }
  req.headers['x-proto-secret'] = { value: S };
  req.headers['x-proto-host'] = { value: req.headers.host.value };
  var nostore = !!req.headers['x-proto-nostore'];
  var ep = null, tok = null, how = 'store';
  if (!nostore) {
    try {
      var v = (await kvs.get('mvm')).split('|');
      if (Number(v[0]) > Date.now() / 1000) { ep = v[1]; tok = v[2]; }
    } catch (e) {}
  }
  if (!ep) {
    how = 'resolver';
    var j = null;
    try { var r = await cf.fetch('/resolve', { originId: 'resolver', includeBody: true }); j = await r.json(); } catch (e) { return refuse(503, 'Service Unavailable', 'resolver-error'); }
    if (!j || !j.endpoint) { return refuse(503, 'Service Unavailable', 'resolver-' + (j && j.state)); }
    ep = j.endpoint; tok = j.token;
  }
  req.headers['x-proto-how'] = { value: how };
  cf.updateRequestOrigin({ domainName: ep, customHeaders: { 'x-aws-proxy-auth': tok } });
  return req;
}`;
  const fn = new cf.Function(stack, "Fn", { code: cf.FunctionCode.fromInline(code), runtime: cf.FunctionRuntime.JS_2_0, keyValueStore: kvs });
  fn.node.addDependency(kvs);
  const d = new cf.Distribution(stack, "Dist", {
    comment: "zae-tunnel-proto-479",
    domainNames: NAMES.map((n) => `${n}.${DOMAIN}`),
    certificate: cert,
    defaultBehavior: {
      origin: new origins.HttpOrigin("placeholder.example.com", {
        protocolPolicy: cf.OriginProtocolPolicy.HTTPS_ONLY, readTimeout: Duration.seconds(60),
        connectionAttempts: 1, connectionTimeout: Duration.seconds(10),
      }),
      cachePolicy: cf.CachePolicy.CACHING_DISABLED,
      originRequestPolicy: cf.OriginRequestPolicy.ALL_VIEWER_EXCEPT_HOST_HEADER,
      allowedMethods: cf.AllowedMethods.ALLOW_ALL,
      viewerProtocolPolicy: cf.ViewerProtocolPolicy.HTTPS_ONLY,
      functionAssociations: [{ function: fn, eventType: cf.FunctionEventType.VIEWER_REQUEST }],
    },
  });
  (d.node.defaultChild as cf.CfnDistribution).addPropertyOverride("DistributionConfig.Origins.1", {
    Id: "resolver", DomainName: Fn.select(2, Fn.split("/", url.url)),
    CustomOriginConfig: { OriginProtocolPolicy: "https-only", HTTPSPort: 443, OriginSSLProtocols: ["TLSv1.2"] },
    OriginCustomHeaders: [{ HeaderName: "X-Proto-Secret", HeaderValue: secret }],
  });
  for (const n of NAMES) {
    const target = RecordTarget.fromAlias(new CloudFrontTarget(d));
    new ARecord(stack, `A-${n}`, { zone, recordName: `${n}.${DOMAIN}`, target });
    new AaaaRecord(stack, `Aaaa-${n}`, { zone, recordName: `${n}.${DOMAIN}`, target });
  }
  new CfnOutput(stack, "DistId", { value: d.distributionId });
  new CfnOutput(stack, "KvsArn", { value: kvs.keyValueStoreArn });
  new CfnOutput(stack, "ResolverName", { value: resolver.functionName });
}

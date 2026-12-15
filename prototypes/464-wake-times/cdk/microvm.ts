// PROTOTYPE #464: candidate (d): a Lambda MicroVM behind CloudFront. A CloudFront Function reads the MicroVM's
// endpoint and its token from a key-value store and sends the visitor there.
import { CfnOutput, Duration, Stack } from "aws-cdk-lib";
import * as cf from "aws-cdk-lib/aws-cloudfront";
import * as origins from "aws-cdk-lib/aws-cloudfront-origins";
import { SECRET } from "./waker.ts";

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
  new CfnOutput(stack, "Domain", { value: d.distributionDomainName });
  new CfnOutput(stack, "DistId", { value: d.distributionId });
  new CfnOutput(stack, "KvsArn", { value: kvs.keyValueStoreArn });
}

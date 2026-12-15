// PROTOTYPE #464: candidate (a) and (b): one t4g.nano, stopped or hibernated, behind CloudFront.
import { CfnOutput, Duration, Fn, RemovalPolicy, Stack } from "aws-cdk-lib";
import * as ec2 from "aws-cdk-lib/aws-ec2";
import * as cf from "aws-cdk-lib/aws-cloudfront";
import * as origins from "aws-cdk-lib/aws-cloudfront-origins";
import { ManagedPolicy, PolicyStatement } from "aws-cdk-lib/aws-iam";
import { readFileSync } from "node:fs";
import { SECRET, role, waker } from "./waker.ts";

export const originSecretHeader = { "X-Proto-Secret": SECRET };

/** The viewer-request function: the secret first, then (when `kvs`) which origin. */
export function viewerFunction(stack: Stack, id: string, kvs?: cf.KeyValueStore, edgeId = "edge") {
  const code = `import cf from 'cloudfront';
${kvs ? "const kvs = cf.kvs();" : ""}
async function handler(event) {
  var req = event.request;
  var h = req.headers['x-proto-secret'];
  if (!h || h.value !== '${SECRET}') { return { statusCode: 403, statusDescription: 'Forbidden' }; }
${
  kvs
    ? `  var awake = false;
  try { awake = (await kvs.get('awake')) === '1'; } catch (e) { awake = false; }
  cf.selectRequestOriginById(awake ? '${edgeId}' : 'waker');`
    : ""
}
  return req;
}`;
  const fn = new cf.Function(stack, id, {
    code: cf.FunctionCode.fromInline(code),
    runtime: cf.FunctionRuntime.JS_2_0,
    keyValueStore: kvs,
  });
  if (kvs) fn.node.addDependency(kvs);
  return fn;
}

export function ec2Stack(stack: Stack) {
  const urls = JSON.parse(readFileSync(process.env.EDGE_URLS_FILE!, "utf8"));
  const vpc = new ec2.Vpc(stack, "Vpc", {
    ipAddresses: ec2.IpAddresses.cidr("10.46.0.0/16"),
    maxAzs: 2,
    natGateways: 0,
    subnetConfiguration: [{ name: "pub", subnetType: ec2.SubnetType.PUBLIC, cidrMask: 24, mapPublicIpOnLaunch: true }],
  });
  const sg = new ec2.SecurityGroup(stack, "Sg", { vpc, allowAllOutbound: true });
  sg.addIngressRule(ec2.Peer.ipv4("10.46.0.0/16"), ec2.Port.tcp(80), "CloudFront VPC origin from inside the VPC");

  const edgeRole = role(stack, "edge", "ec2.amazonaws.com");
  const userData = ec2.UserData.forLinux();
  userData.addCommands(
    "set -eux",
    "mkdir -p /opt/edge/config",
    `curl -fsS -o /opt/edge/zae-tunnel '${urls.zae}'`,
    `curl -fsS -o /opt/edge/caddy '${urls.caddy}'`,
    `curl -fsS -o /tmp/config.tgz '${urls.config}'`,
    `curl -fsS -o /tmp/edge.tgz '${urls.edge}'`,
    "tar xzf /tmp/config.tgz -C /opt/edge/config",
    "tar xzf /tmp/edge.tgz -C /opt/edge",
    `printf 'PROTO_SECRET=${SECRET}\\nEDGE_PORT=80\\nCONNECT_PORT=18090\\nBROKER=${process.env.BROKER}\\nTUNNEL=proto464\\n' > /etc/edge.env`,
    "bash /opt/edge/setup-ubuntu.sh",
  );
  const instance = new ec2.Instance(stack, "Edge", {
    vpc,
    instanceType: new ec2.InstanceType("t4g.nano"),
    machineImage: ec2.MachineImage.fromSsmParameter("/aws/service/canonical/ubuntu/server/24.04/stable/current/arm64/hvm/ebs-gp3/ami-id", {
      os: ec2.OperatingSystemType.LINUX,
    }),
    vpcSubnets: { subnetType: ec2.SubnetType.PUBLIC, availabilityZones: [vpc.availabilityZones[0]] },
    associatePublicIpAddress: true,
    securityGroup: sg,
    role: edgeRole,
    userData,
    userDataCausesReplacement: false,
    blockDevices: [{ deviceName: "/dev/sda1", volume: ec2.BlockDeviceVolume.ebs(8, { volumeType: ec2.EbsDeviceVolumeType.GP3, encrypted: true }) }],
  });
  (instance.node.defaultChild as ec2.CfnInstance).hibernationOptions = { configured: true };

  // The waker: wakes the instance.
  const { url } = waker(
    stack,
    "ec2",
    { INSTANCE_ID: instance.instanceId },
    [
      new PolicyStatement({ actions: ["ec2:DescribeInstances"], resources: ["*"] }),
      new PolicyStatement({ actions: ["ec2:StartInstances"], resources: [stack.formatArn({ service: "ec2", resource: "instance", resourceName: instance.instanceId })] }),
    ],
  );
  const wakerDomain = Fn.select(2, Fn.split("/", url.url));

  const kvs = new cf.KeyValueStore(stack, "Kvs", { keyValueStoreName: "zae-tunnel-proto-464-ec2" });
  edgeRole.addManagedPolicy(
    new ManagedPolicy(stack, "EdgeKvsPolicy", {
      managedPolicyName: `PowerUserPB-${stack.stackName}-edge-kvs`,
      statements: [new PolicyStatement({ actions: ["cloudfront-keyvaluestore:PutKey", "cloudfront-keyvaluestore:DescribeKeyValueStore"], resources: [kvs.keyValueStoreArn] })],
    }),
  );

  const vpcOrigin = origins.VpcOrigin.withEc2Instance(instance, {
    protocolPolicy: cf.OriginProtocolPolicy.HTTP_ONLY,
    httpPort: 80,
    connectionAttempts: 1,
    connectionTimeout: Duration.seconds(1),
    readTimeout: Duration.seconds(30),
    customHeaders: originSecretHeader,
  });
  const wakerOrigin = new FunctionUrlOriginHelper(wakerDomain);
  const common = {
    cachePolicy: cf.CachePolicy.CACHING_DISABLED,
    originRequestPolicy: cf.OriginRequestPolicy.ALL_VIEWER_EXCEPT_HOST_HEADER,
    allowedMethods: cf.AllowedMethods.ALLOW_ALL,
    viewerProtocolPolicy: cf.ViewerProtocolPolicy.HTTPS_ONLY,
  };

  // 1. An origin group: the edge first, one attempt of one second, and the waker after.
  const group = new origins.OriginGroup({
    primaryOrigin: vpcOrigin,
    fallbackOrigin: wakerOrigin.make(),
    fallbackStatusCodes: [500, 502, 503, 504, 403, 404],
  });
  const dOg = new cf.Distribution(stack, "DistOg", {
    comment: "zae-tunnel-proto-464 origin group",
    defaultBehavior: { origin: group, ...common, allowedMethods: cf.AllowedMethods.ALLOW_GET_HEAD_OPTIONS, functionAssociations: [{ function: viewerFunction(stack, "FnOg"), eventType: cf.FunctionEventType.VIEWER_REQUEST }] },
  });

  // 2. A function that reads a key-value store and chooses the origin.
  const fnKvs = viewerFunction(stack, "FnKvs", kvs, "edge");
  const dFn = new cf.Distribution(stack, "DistFn", {
    comment: "zae-tunnel-proto-464 function and key-value store",
    defaultBehavior: { origin: vpcOrigin, ...common, functionAssociations: [{ function: fnKvs, eventType: cf.FunctionEventType.VIEWER_REQUEST }] },
    additionalBehaviors: {},
  });
  // The function names origins by id: add the waker as an origin of this distribution too.
  const cfnFn = dFn.node.defaultChild as cf.CfnDistribution;
  cfnFn.addPropertyOverride("DistributionConfig.Origins.0.Id", "edge");
  cfnFn.addPropertyOverride("DistributionConfig.DefaultCacheBehavior.TargetOriginId", "edge");
  cfnFn.addPropertyOverride("DistributionConfig.Origins.1", {
    Id: "waker",
    DomainName: wakerDomain,
    CustomOriginConfig: { OriginProtocolPolicy: "https-only", HTTPSPort: 443, OriginSSLProtocols: ["TLSv1.2"] },
    OriginCustomHeaders: [{ HeaderName: "X-Proto-Secret", HeaderValue: SECRET }],
    ConnectionAttempts: 1,
  });
  new CfnOutput(stack, "InstanceId", { value: instance.instanceId });
  new CfnOutput(stack, "DomainOg", { value: dOg.distributionDomainName });
  new CfnOutput(stack, "DistOgId", { value: dOg.distributionId });
  new CfnOutput(stack, "DomainFn", { value: dFn.distributionDomainName });
  new CfnOutput(stack, "DistFnId", { value: dFn.distributionId });
  new CfnOutput(stack, "KvsArn", { value: kvs.keyValueStoreArn });
  new CfnOutput(stack, "WakerUrl", { value: url.url });
  return { dFn, cfnFn, wakerDomain, vpcOrigin, dOg };
}

class FunctionUrlOriginHelper {
  domain: string;
  constructor(domain: string) {
    this.domain = domain;
  }
  make() {
    return new origins.HttpOrigin(this.domain, {
      protocolPolicy: cf.OriginProtocolPolicy.HTTPS_ONLY,
      customHeaders: originSecretHeader,
      connectionAttempts: 1,
    });
  }
}

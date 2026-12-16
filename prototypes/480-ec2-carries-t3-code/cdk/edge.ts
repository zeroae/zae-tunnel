// PROTOTYPE #480: one t4g.nano, stopped, behind CloudFront. The viewer-request function refuses every
// request without the secret, then sends it to the machine (CloudFront's VPC origin) when the store or
// the visitor's short "awake" cookie says it is up, and to the waker (a Lambda function URL) when not.
import { CfnOutput, Duration, Fn, Stack } from "aws-cdk-lib";
import { Certificate, CertificateValidation } from "aws-cdk-lib/aws-certificatemanager";
import * as cf from "aws-cdk-lib/aws-cloudfront";
import * as origins from "aws-cdk-lib/aws-cloudfront-origins";
import * as ec2 from "aws-cdk-lib/aws-ec2";
import { ManagedPolicy, PolicyStatement, Role, ServicePrincipal } from "aws-cdk-lib/aws-iam";
import { Architecture, CfnPermission, Code, Function as LFn, FunctionUrlAuthType, Runtime } from "aws-cdk-lib/aws-lambda";
import { LogGroup, RetentionDays } from "aws-cdk-lib/aws-logs";
import { ARecord, AaaaRecord, HostedZone, RecordTarget } from "aws-cdk-lib/aws-route53";
import { CloudFrontTarget } from "aws-cdk-lib/aws-route53-targets";
import { RemovalPolicy } from "aws-cdk-lib";
import { readFileSync } from "node:fs";

export const DOMAIN = "proto480.dev.zeroae.com";
export const SERVICES: Record<string, string> = {
  t3: "desk/t3", probe: "desk/probe", app: "desk/app",
  "t3-2": "desk2/t3", "t3-3": "desk3/t3", "t3-4": "desk4/t3",
};

function role(stack: Stack, id: string, principal: string): Role {
  return new Role(stack, `Role${id}`, {
    roleName: `PowerUserPB-${stack.stackName}-${id}`,
    assumedBy: new ServicePrincipal(principal),
    permissionsBoundary: ManagedPolicy.fromManagedPolicyName(stack, `Boundary${id}`, "ZAEPowerUserBoundary"),
  });
}

export function edgeStack(stack: Stack) {
  const SECRET = process.env.PROTO_SECRET!;
  if (!SECRET || SECRET.length < 32) throw new Error("PROTO_SECRET");
  const urls = JSON.parse(readFileSync(process.env.EDGE_URLS_FILE!, "utf8"));
  const zone = HostedZone.fromHostedZoneAttributes(stack, "Zone", { hostedZoneId: "Z09050402C7KC169LJYEU", zoneName: "dev.zeroae.com" });

  const vpc = new ec2.Vpc(stack, "Vpc", {
    ipAddresses: ec2.IpAddresses.cidr("10.48.0.0/16"),
    maxAzs: 2, natGateways: 0,
    subnetConfiguration: [{ name: "pub", subnetType: ec2.SubnetType.PUBLIC, cidrMask: 24, mapPublicIpOnLaunch: true }],
    restrictDefaultSecurityGroup: false,
  });
  // No ingress rule here: the one rule, from CloudFront's VPC origin's own group, is added once that exists.
  const sg = new ec2.SecurityGroup(stack, "Sg", { vpc, allowAllOutbound: true });

  const edgeRole = role(stack, "edge", "ec2.amazonaws.com");
  edgeRole.addManagedPolicy(ManagedPolicy.fromAwsManagedPolicyName("AmazonSSMManagedInstanceCore")); // to run commands on it

  const env = [
    `EDGE_HOSTS="${Object.entries(SERVICES).map(([n, s]) => `${n}.${DOMAIN}=${s}`).join(" ")}"`,
    `EDGE_BROKER=${process.env.BROKER}`,
    `PROTO_SECRET=${SECRET}`,
    `ZAE_TUNNEL_CONFIG_DIR=/opt/edge/config`,
  ].join("\n");
  const userData = ec2.UserData.forLinux();
  userData.addCommands(
    "set -eu",
    "useradd -r -M edge",
    "mkdir -p /opt/edge/config",
    `curl -fsS -o /opt/edge/zae-tunnel '${urls.zae}'`,
    `curl -fsS -o /opt/edge/edge '${urls.edge}'`,
    `curl -fsS -o /tmp/config.tgz '${urls.config}'`,
    "tar xzf /tmp/config.tgz -C /opt/edge/config && rm /tmp/config.tgz",
    "chmod 755 /opt/edge/zae-tunnel /opt/edge/edge; chown -R edge /opt/edge/config",
    `cat > /etc/edge.env <<'ENV'\n${env}\nENV`,
    "chmod 600 /etc/edge.env",
    `cat > /etc/systemd/system/edge.service <<'U'
[Unit]
Description=edge
After=network.target
StartLimitIntervalSec=0
[Service]
User=edge
Environment=HOME=/opt/edge/config
EnvironmentFile=/etc/edge.env
ExecStart=/opt/edge/edge
AmbientCapabilities=CAP_NET_BIND_SERVICE
Restart=always
RestartSec=1
LimitNOFILE=65536
[Install]
WantedBy=multi-user.target
U`,
    "systemctl daemon-reload && systemctl enable --now edge.service",
  );
  const instance = new ec2.Instance(stack, "Edge", {
    vpc,
    instanceType: new ec2.InstanceType("t4g.nano"),
    machineImage: ec2.MachineImage.genericLinux({ "us-east-1": process.env.AMI! }),
    vpcSubnets: { subnetType: ec2.SubnetType.PUBLIC, availabilityZones: [vpc.availabilityZones[0]] },
    associatePublicIpAddress: true,
    securityGroup: sg,
    role: edgeRole,
    userData,
    userDataCausesReplacement: false,
    blockDevices: [{ deviceName: "/dev/sda1", volume: ec2.BlockDeviceVolume.ebs(8, { volumeType: ec2.EbsDeviceVolumeType.GP3, encrypted: true }) }],
  });

  const kvs = new cf.KeyValueStore(stack, "Kvs", { keyValueStoreName: "zae-tunnel-proto-480" });

  // The waker.
  const wr = role(stack, "waker", "lambda.amazonaws.com");
  const fnName = "zae-tunnel-proto-480-waker";
  const logs = new LogGroup(stack, "WakerLogs", { logGroupName: `/aws/lambda/${fnName}`, retention: RetentionDays.ONE_WEEK, removalPolicy: RemovalPolicy.DESTROY });
  logs.grantWrite(wr);
  wr.addToPolicy(new PolicyStatement({ actions: ["ec2:DescribeInstances"], resources: ["*"] }));
  wr.addToPolicy(new PolicyStatement({ actions: ["ec2:StartInstances"], resources: [stack.formatArn({ service: "ec2", resource: "instance", resourceName: instance.instanceId })] }));
  wr.addToPolicy(new PolicyStatement({ actions: ["cloudfront-keyvaluestore:DescribeKeyValueStore", "cloudfront-keyvaluestore:PutKey"], resources: [kvs.keyValueStoreArn] }));
  wr.addToPolicy(new PolicyStatement({ actions: ["lambda:InvokeFunction"], resources: [`arn:aws:lambda:us-east-1:${stack.account}:function:${fnName}`] }));
  const waker = new LFn(stack, "Waker", {
    functionName: fnName, logGroup: logs,
    runtime: Runtime.PYTHON_3_13, architecture: Architecture.ARM_64, handler: "index.handler", role: wr,
    memorySize: 1024, timeout: Duration.seconds(58), retryAttempts: 0,
    environment: { SECRET, INSTANCE_ID: instance.instanceId, KVS_ARN: kvs.keyValueStoreArn, HEALTH_DOMAIN: DOMAIN },
    code: Code.fromAsset(process.env.WAKER_DIR!),
  });
  const url = waker.addFunctionUrl({ authType: FunctionUrlAuthType.NONE });

  // A second URL behind origin access control, only to see what a POST without a body hash gets.
  const echo = new LFn(stack, "OacEcho", {
    functionName: "zae-tunnel-proto-480-oac",
    logGroup: new LogGroup(stack, "OacLogs", { logGroupName: "/aws/lambda/zae-tunnel-proto-480-oac", retention: RetentionDays.ONE_WEEK, removalPolicy: RemovalPolicy.DESTROY }),
    runtime: Runtime.PYTHON_3_13, architecture: Architecture.ARM_64, handler: "index.handler", role: role(stack, "oac", "lambda.amazonaws.com"),
    code: Code.fromInline('def handler(e, c):\n    return {"statusCode": 200, "body": "reached %d" % len(e.get("body") or "")}\n'),
  });
  const echoUrl = echo.addFunctionUrl({ authType: FunctionUrlAuthType.AWS_IAM });

  const code = `import cf from 'cloudfront';
const kvs = cf.kvs();
const S = '${SECRET}';
async function handler(event) {
  var req = event.request;
  if (req.uri === '/__enter' && req.querystring.s && req.querystring.s.value === S) {
    return { statusCode: 303, statusDescription: 'See Other', headers: { location: { value: '/' } },
      cookies: { '__Host-proto480': { value: S, attributes: 'Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=86400' } } };
  }
  var h = req.headers['x-proto-secret'];
  var c = req.cookies['__Host-proto480'];
  if (!((h && h.value === S) || (c && c.value === S))) { return { statusCode: 403, statusDescription: 'Forbidden' }; }
  req.headers['x-proto-secret'] = { value: S };
  req.headers['x-proto-host'] = { value: req.headers.host.value };
  if (req.uri.indexOf('/__oac') === 0) { return req; }
  var a = req.cookies['__Host-zt-awake'];
  var awake = !!a && Number(a.value) > Date.now() / 1000;
  if (!awake) { try { awake = (await kvs.get('awake')) === '1'; } catch (e) {} }
  // A WebSocket upgrade cannot be sent on by a 307, and its cookie is lost: while the store says asleep, its one
  // network call (CloudFront ends it after 1 s) asks the waker whether the edge is up after all.
  if (!awake && (req.headers['sec-websocket-key'] || req.headers['sec-websocket-version'])) {
    try { var r = await cf.fetch('/__status', { originId: 'waker' }); awake = r.status === 200; req.headers['x-proto-how'] = { value: 'status-' + r.status }; }
    catch (e) { req.headers['x-proto-how'] = { value: 'status-error ' + String(e.message).slice(0, 120) }; }
  }
  cf.selectRequestOriginById(awake ? 'edge' : 'waker');
  return req;
}`;
  const fn = new cf.Function(stack, "Fn", { code: cf.FunctionCode.fromInline(code), runtime: cf.FunctionRuntime.JS_2_0, keyValueStore: kvs });
  fn.node.addDependency(kvs);

  const cert = new Certificate(stack, "Cert", { domainName: `*.${DOMAIN}`, validation: CertificateValidation.fromDns(zone) });
  const common = {
    cachePolicy: cf.CachePolicy.CACHING_DISABLED,
    originRequestPolicy: cf.OriginRequestPolicy.ALL_VIEWER_EXCEPT_HOST_HEADER,
    allowedMethods: cf.AllowedMethods.ALLOW_ALL,
    viewerProtocolPolicy: cf.ViewerProtocolPolicy.HTTPS_ONLY,
    functionAssociations: [{ function: fn, eventType: cf.FunctionEventType.VIEWER_REQUEST }],
  };
  const d = new cf.Distribution(stack, "Dist", {
    comment: "zae-tunnel-proto-480",
    domainNames: [`*.${DOMAIN}`],
    certificate: cert,
    // CloudFront would otherwise keep an origin's error for 10 s.
    errorResponses: [500, 502, 503, 504].map((httpStatus) => ({ httpStatus, ttl: Duration.seconds(0) })),
    defaultBehavior: {
      origin: origins.VpcOrigin.withEc2Instance(instance, {
        protocolPolicy: cf.OriginProtocolPolicy.HTTP_ONLY, httpPort: 80,
        connectionAttempts: 1, connectionTimeout: Duration.seconds(1), readTimeout: Duration.seconds(60),
      }),
      ...common,
    },
    additionalBehaviors: { "/__oac*": { origin: origins.FunctionUrlOrigin.withOriginAccessControl(echoUrl), ...common } },
  });
  new CfnPermission(stack, "OacInvoke", { action: "lambda:InvokeFunction", functionName: echo.functionArn, principal: "cloudfront.amazonaws.com", sourceArn: `arn:aws:cloudfront::${stack.account}:distribution/${d.distributionId}` });
  const cfn = d.node.defaultChild as cf.CfnDistribution;
  cfn.addPropertyOverride("DistributionConfig.Origins.0.Id", "edge");
  cfn.addPropertyOverride("DistributionConfig.DefaultCacheBehavior.TargetOriginId", "edge");
  cfn.addPropertyOverride("DistributionConfig.Origins.2", {
    Id: "waker", DomainName: Fn.select(2, Fn.split("/", url.url)), ConnectionAttempts: 1,
    CustomOriginConfig: { OriginProtocolPolicy: "https-only", HTTPSPort: 443, OriginSSLProtocols: ["TLSv1.2"], OriginReadTimeout: 60 },
    OriginCustomHeaders: [{ HeaderName: "X-Proto-Secret", HeaderValue: SECRET }],
  });

  const target = RecordTarget.fromAlias(new CloudFrontTarget(d));
  new ARecord(stack, "A", { zone, recordName: `*.${DOMAIN}`, target });
  new AaaaRecord(stack, "Aaaa", { zone, recordName: `*.${DOMAIN}`, target });

  new CfnOutput(stack, "InstanceId", { value: instance.instanceId });
  new CfnOutput(stack, "SgId", { value: sg.securityGroupId });
  new CfnOutput(stack, "VpcId", { value: vpc.vpcId });
  new CfnOutput(stack, "DistId", { value: d.distributionId });
  new CfnOutput(stack, "KvsArn", { value: kvs.keyValueStoreArn });
  new CfnOutput(stack, "WakerUrl", { value: url.url });
}

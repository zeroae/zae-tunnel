// PROTOTYPE #464: candidate (c): Fargate at zero tasks, ARM 0.25 vCPU, behind CloudFront with a DNS name.
import { CfnOutput, Duration, Fn, RemovalPolicy, Stack } from "aws-cdk-lib";
import * as ec2 from "aws-cdk-lib/aws-ec2";
import * as ecs from "aws-cdk-lib/aws-ecs";
import * as ecr from "aws-cdk-lib/aws-ecr";
import * as logs from "aws-cdk-lib/aws-logs";
import * as cf from "aws-cdk-lib/aws-cloudfront";
import * as origins from "aws-cdk-lib/aws-cloudfront-origins";
import { ManagedPolicy, PolicyStatement } from "aws-cdk-lib/aws-iam";
import { SECRET, role, waker } from "./waker.ts";
import { viewerFunction, originSecretHeader } from "./ec2.ts";

export const ZONE_ID = "Z09050402C7KC169LJYEU";
export const ORIGIN_NAME = "fargate.proto464.dev.zeroae.com";

export function fargateStack(stack: Stack) {
  // The account is at its limit of VPCs and has no default one: the EC2 stack's VPC (public subnets, an internet gateway) is used.
  const vpc = ec2.Vpc.fromVpcAttributes(stack, "Vpc", {
    vpcId: "vpc-06622c981628d964e",
    availabilityZones: ["us-east-1a", "us-east-1b"],
    publicSubnetIds: ["subnet-0f31b775ce7dcbb39", "subnet-0a5be90fdb42a13e4"],
  });
  const sg = new ec2.SecurityGroup(stack, "Sg", { vpc, allowAllOutbound: true });
  sg.addIngressRule(ec2.Peer.prefixList("pl-3b927c52"), ec2.Port.tcp(80), "CloudFront origin facing addresses");
  const repo = new ecr.Repository(stack, "Repo", { repositoryName: "zae-tunnel-proto-464-edge", removalPolicy: RemovalPolicy.DESTROY });
  const cluster = new ecs.Cluster(stack, "Cluster", { vpc, clusterName: "zae-tunnel-proto-464" });
  const execRole = role(stack, "exec", "ecs-tasks.amazonaws.com");
  const taskRole = role(stack, "task", "ecs-tasks.amazonaws.com");
  taskRole.addManagedPolicy(
    new ManagedPolicy(stack, "TaskPolicy", {
      managedPolicyName: `PowerUserPB-${stack.stackName}-task`,
      statements: [new PolicyStatement({ actions: ["route53:ChangeResourceRecordSets"], resources: [`arn:aws:route53:::hostedzone/${ZONE_ID}`] })],
    }),
  );
  const td = new ecs.FargateTaskDefinition(stack, "Td", {
    cpu: 256,
    memoryLimitMiB: 512,
    runtimePlatform: { cpuArchitecture: ecs.CpuArchitecture.ARM64, operatingSystemFamily: ecs.OperatingSystemFamily.LINUX },
    executionRole: execRole,
    taskRole,
  });
  const lg = new logs.LogGroup(stack, "Logs", { logGroupName: "/zae-tunnel-proto-464/fargate", removalPolicy: RemovalPolicy.DESTROY, retention: logs.RetentionDays.ONE_DAY });
  td.addContainer("edge", {
    image: ecs.ContainerImage.fromEcrRepository(repo, "latest"),
    portMappings: [{ containerPort: 80 }],
    logging: ecs.LogDrivers.awsLogs({ streamPrefix: "edge", logGroup: lg }),
  });
  const service = new ecs.FargateService(stack, "Service", {
    cluster,
    serviceName: "edge",
    taskDefinition: td,
    desiredCount: 0,
    assignPublicIp: true,
    securityGroups: [sg],
    vpcSubnets: { subnetType: ec2.SubnetType.PUBLIC },
    minHealthyPercent: 0,
    maxHealthyPercent: 100,
  });
  const { url } = waker(
    stack,
    "fargate",
    { CLUSTER: cluster.clusterName, SERVICE: "edge" },
    [
      new PolicyStatement({ actions: ["ecs:DescribeServices"], resources: ["*"] }),
      new PolicyStatement({ actions: ["ecs:UpdateService"], resources: [service.serviceArn] }),
    ],
  );
  const wakerDomain = Fn.select(2, Fn.split("/", url.url));
  const kvs = new cf.KeyValueStore(stack, "Kvs", { keyValueStoreName: "zae-tunnel-proto-464-fargate" });

  const edgeOrigin = new origins.HttpOrigin(ORIGIN_NAME, {
    protocolPolicy: cf.OriginProtocolPolicy.HTTP_ONLY,
    httpPort: 80,
    connectionAttempts: 1,
    connectionTimeout: Duration.seconds(1),
    readTimeout: Duration.seconds(30),
    customHeaders: originSecretHeader,
  });
  const wakerOrigin = () =>
    new origins.HttpOrigin(wakerDomain, { protocolPolicy: cf.OriginProtocolPolicy.HTTPS_ONLY, customHeaders: originSecretHeader, connectionAttempts: 1 });
  const common = {
    cachePolicy: cf.CachePolicy.CACHING_DISABLED,
    originRequestPolicy: cf.OriginRequestPolicy.ALL_VIEWER_EXCEPT_HOST_HEADER,
    viewerProtocolPolicy: cf.ViewerProtocolPolicy.HTTPS_ONLY,
  };
  const group = new origins.OriginGroup({ primaryOrigin: edgeOrigin, fallbackOrigin: wakerOrigin(), fallbackStatusCodes: [500, 502, 503, 504, 403, 404] });
  const dOg = new cf.Distribution(stack, "DistOg", {
    comment: "zae-tunnel-proto-464 fargate origin group",
    defaultBehavior: { origin: group, ...common, allowedMethods: cf.AllowedMethods.ALLOW_GET_HEAD_OPTIONS, functionAssociations: [{ function: viewerFunction(stack, "FnOg"), eventType: cf.FunctionEventType.VIEWER_REQUEST }] },
  });
  const dFn = new cf.Distribution(stack, "DistFn", {
    comment: "zae-tunnel-proto-464 fargate function and key-value store",
    defaultBehavior: { origin: edgeOrigin, ...common, allowedMethods: cf.AllowedMethods.ALLOW_ALL, functionAssociations: [{ function: viewerFunction(stack, "FnKvs", kvs, "edge"), eventType: cf.FunctionEventType.VIEWER_REQUEST }] },
  });
  const cfn = dFn.node.defaultChild as cf.CfnDistribution;
  cfn.addPropertyOverride("DistributionConfig.Origins.0.Id", "edge");
  cfn.addPropertyOverride("DistributionConfig.DefaultCacheBehavior.TargetOriginId", "edge");
  cfn.addPropertyOverride("DistributionConfig.Origins.1", {
    Id: "waker",
    DomainName: wakerDomain,
    CustomOriginConfig: { OriginProtocolPolicy: "https-only", HTTPSPort: 443, OriginSSLProtocols: ["TLSv1.2"] },
    OriginCustomHeaders: [{ HeaderName: "X-Proto-Secret", HeaderValue: SECRET }],
    ConnectionAttempts: 1,
  });
  new CfnOutput(stack, "RepoUri", { value: repo.repositoryUri });
  new CfnOutput(stack, "DomainOg", { value: dOg.distributionDomainName });
  new CfnOutput(stack, "DistOgId", { value: dOg.distributionId });
  new CfnOutput(stack, "DomainFn", { value: dFn.distributionDomainName });
  new CfnOutput(stack, "DistFnId", { value: dFn.distributionId });
  new CfnOutput(stack, "KvsArn", { value: kvs.keyValueStoreArn });
}

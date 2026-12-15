// PROTOTYPE #464: the waker Lambda (function URL) and what every candidate's distribution shares.
import { Duration, Stack } from "aws-cdk-lib";
import { Construct } from "constructs";
import { ManagedPolicy, PolicyStatement, Role, ServicePrincipal } from "aws-cdk-lib/aws-iam";
import { Code, Function as Fn, FunctionUrlAuthType, Runtime, Architecture } from "aws-cdk-lib/aws-lambda";

export const SECRET = process.env.PROTO_SECRET ?? "unset";
if (SECRET === "unset" || SECRET.length < 32) throw new Error("PROTO_SECRET must be set (a long random value)");

export function role(scope: Construct, id: string, principal: string): Role {
  const stack = Stack.of(scope);
  const name = `PowerUserPB-${stack.stackName}-${id}`;
  return new Role(scope, `Role${id}`, {
    roleName: name,
    assumedBy: new ServicePrincipal(principal),
    permissionsBoundary: ManagedPolicy.fromManagedPolicyName(scope, `Boundary${id}`, "ZAEPowerUserBoundary"),
  });
}

/** A waker whose wake call is python `wake()` over the env. `kind` says which call. */
export function waker(scope: Construct, kind: "ec2" | "fargate", env: Record<string, string>, statements: PolicyStatement[]) {
  const r = role(scope, "waker", "lambda.amazonaws.com");
  r.addManagedPolicy(
    new ManagedPolicy(scope, "WakerPolicy", {
      managedPolicyName: `PowerUserPB-${Stack.of(scope).stackName}-waker`,
      statements: [
        new PolicyStatement({ actions: ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], resources: ["*"] }),
        ...statements,
      ],
    }),
  );
  const fn = new Fn(scope, "Waker", {
    runtime: Runtime.PYTHON_3_13,
    architecture: Architecture.ARM_64,
    handler: "index.handler",
    role: r,
    memorySize: 256,
    timeout: Duration.seconds(30),
    environment: { SECRET, KIND: kind, ...env },
    code: Code.fromInline(WAKER),
  });
  const url = fn.addFunctionUrl({ authType: FunctionUrlAuthType.NONE });
  return { fn, url };
}

const WAKER = `
import os, time, json, boto3
t_cold = time.time()
KIND = os.environ["KIND"]
ec2 = boto3.client("ec2") if KIND == "ec2" else None
ecs = boto3.client("ecs") if KIND == "fargate" else None
def handler(event, context):
    t0 = time.time()
    h = {k.lower(): v for k, v in (event.get("headers") or {}).items()}
    if h.get("x-proto-secret") != os.environ["SECRET"]:
        return {"statusCode": 403, "body": "no"}
    out = {"t0": t0}
    t1 = time.time()
    if KIND == "ec2":
        iid = os.environ["INSTANCE_ID"]
        st = ec2.describe_instances(InstanceIds=[iid])["Reservations"][0]["Instances"][0]["State"]["Name"]
        out["state"] = st
        if st == "stopped":
            t1 = time.time()
            ec2.start_instances(InstanceIds=[iid])
            out["woke"] = True
    else:
        svc = ecs.describe_services(cluster=os.environ["CLUSTER"], services=[os.environ["SERVICE"]])["services"][0]
        out["state"] = "desired=%d running=%d pending=%d" % (svc["desiredCount"], svc["runningCount"], svc["pendingCount"])
        if svc["desiredCount"] == 0:
            t1 = time.time()
            ecs.update_service(cluster=os.environ["CLUSTER"], service=os.environ["SERVICE"], desiredCount=1)
            out["woke"] = True
    t2 = time.time()
    out["t_call_start"] = t1
    out["t_call_end"] = t2
    out["cold_import_s"] = t0 - t_cold if t0 - t_cold < 5 else None
    return {"statusCode": 503, "headers": {"content-type": "application/json", "retry-after": "1",
            "x-waker": json.dumps(out)}, "body": json.dumps(out)}
`;

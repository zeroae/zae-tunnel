#!/bin/sh
# Step 2: role token + heartbeat, then ask the service what it shows. Env OWN_AGENT_NAME / OWN_AGENT_VERSION override the identity.
cd "$(dirname "$0")"; P="--profile zeroae-code/ZAEPowerUserAccess --region us-east-1"
{ nice -n 19 cargo run -q -- heartbeat 2>&1
  ID=$(python3 -I -c "import json;print(json.load(open('state/registration.json'))['instance_id'])")
  echo "--- aws ssm describe-instance-information"
  aws ssm describe-instance-information $P --filters Key=InstanceIds,Values=$ID --query 'InstanceInformationList[0].{Id:InstanceId,Ping:PingStatus,Agent:AgentVersion,Name:ComputerName,Platform:PlatformType,Type:ResourceType,Last:LastPingDateTime,Latest:IsLatestVersion,Assoc:AssociationStatus,Activation:ActivationId,IP:IPAddress}' --output json
} 2>&1 | ./redact.sh

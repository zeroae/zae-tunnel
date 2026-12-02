#!/usr/bin/env bash
# auto.sh NODE CONTAINER : run the Automation (an aws:runCommand step) against ONE confine node; wait; show status and the file it wrote.
cd "$(dirname "$0")"; . ./env.sh
NODE=$1; C=$2
EX=$(aws ssm start-automation-execution --document-name zae-tunnel-confine-auto-runcmd --parameters "InstanceId=$NODE" --query AutomationExecutionId --output text) || exit 1
echo "execution $EX"; sleep 40
aws ssm get-automation-execution --automation-execution-id "$EX" --query 'AutomationExecution.[AutomationExecutionStatus,FailureMessage,StepExecutions[].[StepName,StepStatus]]' --output json | redact
echo "file on the box:"; docker exec zae-tunnel-confine-$C cat /tmp/auto-ran.txt 2>&1; docker exec zae-tunnel-confine-$C rm -f /tmp/auto-ran.txt

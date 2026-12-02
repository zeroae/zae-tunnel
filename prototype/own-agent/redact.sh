#!/bin/sh
# usage: some-command 2>&1 | ./redact.sh > out/file.txt   (account id read at run time)
ACC=$(aws sts get-caller-identity --profile zeroae-code/ZAEPowerUserAccess --query Account --output text)
sed -e "s/$ACC/<account>/g" -e "s/patrick@zeroae\.us/<user>/g"

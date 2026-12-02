#!/bin/sh
# Register once (the registration lives in the /var/lib/amazon/ssm volume), start the bulk test app on loopback
# (127.0.0.1:9000), then run AWS's agent in the foreground.
set -eu
if [ ! -s /var/lib/amazon/ssm/registration ]; then
  : "${SSM_ACTIVATION_CODE:?not registered yet}"; : "${SSM_ACTIVATION_ID:?not registered yet}"
  amazon-ssm-agent -register -y -code "$SSM_ACTIVATION_CODE" -id "$SSM_ACTIVATION_ID" -region "${AWS_REGION:-us-east-1}"
fi
(python3 /opt/rate_app.py 9000 /var/log/rate_app.log >/var/log/rate_app.out 2>&1 &)
exec amazon-ssm-agent

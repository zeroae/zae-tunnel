# The rate box: a throwaway container that runs AWS's SSM agent and a test
# app on its own loopback address. Root inside this container is not root on
# the host, and the container has no host networking or host mounts.
FROM ubuntu:24.04
ARG TARGETARCH
ARG SSM_AGENT_VERSION=3.3.5828.0
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl python3 \
 && rm -rf /var/lib/apt/lists/*
# dpkg's post-install script looks for systemd and may fail without it; the
# binaries are in place either way, which the test below checks.
RUN curl -fsSL -o /tmp/agent.deb \
      "https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/${SSM_AGENT_VERSION}/debian_${TARGETARCH}/amazon-ssm-agent.deb" \
 && (dpkg -i /tmp/agent.deb || true) \
 && rm /tmp/agent.deb \
 && test -x /usr/bin/amazon-ssm-agent && test -x /usr/bin/ssm-session-worker
COPY entrypoint.sh /entrypoint.sh
COPY rate_app.py /opt/rate_app.py
COPY box_cpu.py /opt/box_cpu.py
ENTRYPOINT ["/entrypoint.sh"]

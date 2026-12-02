# THROWAWAY: client side for the drop tests. AWS CLI v2 + two plugin versions + python.
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl unzip python3 iproute2 iptables procps && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL -o /tmp/awscli.zip https://awscli.amazonaws.com/awscli-exe-linux-aarch64.zip && unzip -q /tmp/awscli.zip -d /tmp && /tmp/aws/install && rm -rf /tmp/aws /tmp/awscli.zip
RUN mkdir -p /opt/plugin/1.2.779.0 /opt/plugin/1.2.896.0 /usr/local/sessionmanagerplugin
COPY plugin-1.2.779.0 /opt/plugin/1.2.779.0/session-manager-plugin
RUN curl -fsSL -o /tmp/p.deb https://s3.amazonaws.com/session-manager-downloads/plugin/1.2.896.0/ubuntu_arm64/session-manager-plugin.deb && dpkg-deb -x /tmp/p.deb /tmp/px && cp /tmp/px/usr/local/sessionmanagerplugin/bin/session-manager-plugin /opt/plugin/1.2.896.0/ && cp /tmp/px/usr/local/sessionmanagerplugin/seelog.xml.template /usr/local/sessionmanagerplugin/ && rm -rf /tmp/p.deb /tmp/px && chmod +x /opt/plugin/*/session-manager-plugin
COPY seelog.xml /usr/local/sessionmanagerplugin/seelog.xml
ENV PLUGIN_VERSION=1.2.896.0
CMD ["sleep","infinity"]

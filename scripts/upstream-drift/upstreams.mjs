// AWS's agent and client: where AWS publishes them, and which of their source files
// hold what crosses the wire.

// Where the pins are, from the repository's root: in the core, whose build reads the
// versions, as a crate's archive holds nothing from above its folder (#257).
export const PINS = "crates/zae-tunnel-core/upstream";

// With `all` a file's every constant and type is in the manifest, and otherwise those in
// `names` are. Either way a file without one of `names` fails the extraction.
export const upstreams = {
  "aws-agent": {
    title: "AWS's agent",
    versionFile:
      "https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/latest/VERSION",
    repository: "https://github.com/aws/amazon-ssm-agent",
    files: [
      {
        path: "agent/session/config/config.go",
        all: true,
        names: [
          "APIVersion",
          "ControlChannel",
          "DataChannel",
          "LocalPortForwarding",
          "MessageSchemaVersion",
          "RoleQueryParameter",
          "ServiceName",
          "StreamDataPayloadSize",
          "StreamQueryParameter",
        ],
      },
      {
        path: "agent/session/contracts/model.go",
        all: true,
        names: [
          "AcknowledgeContent",
          "AcknowledgeMessage",
          "AgentSessionState",
          "AgentSessionStateContent",
          "AgentTaskCompletePayload",
          "AgentTaskPayload",
          "ChannelClosed",
          "ChannelClosedMessage",
          "HandshakeCompletePayload",
          "HandshakeRequestPayload",
          "HandshakeResponsePayload",
          "InputStreamDataMessage",
          "InteractiveShellMessage",
          "MGSPayload",
          "OutputStreamDataMessage",
          "PayloadType",
          "PayloadTypeFlag",
          "SessionTypeRequest",
          "StartPublicationMessage",
          "TaskAcknowledgeMessage",
          "TaskCompleteMessage",
        ],
      },
      {
        path: "agent/session/contracts/agentmessage.go",
        all: true,
        names: ["AgentMessage", "AgentMessage_PayloadOffset"],
      },
      {
        path: "agent/session/service/api.go",
        all: true,
        names: [
          "CreateControlChannelInput",
          "CreateControlChannelOutput",
          "CreateDataChannelInput",
          "CreateDataChannelOutput",
          "OpenControlChannelInput",
          "OpenDataChannelInput",
        ],
      },
      {
        path: "agent/session/datachannel/datachannel.go",
        names: [
          "clientVersionWithoutOutputSeparation",
          "firstVersionWithOutputSeparationFeature",
          "messageFlags",
          "schemaVersion",
          "sequenceNumber",
        ],
      },
      {
        path: "agent/session/plugins/port/port.go",
        names: [
          "PortParameters",
          "muxKeepAliveDisabledAfterThisClientVersion",
          "muxSupportedClientVersion",
        ],
      },
      {
        path: "agent/contracts/model.go",
        names: ["SessionDocumentContent", "SessionInputs"],
      },
      {
        path: "agent/appconfig/constants.go",
        names: ["DefaultSsmHealthFrequencyMinutes"],
        // Every constant of this type, which a registration reports.
        types: ["Provider"],
      },
      {
        path: "agent/ssm/rsaauth/v4.go",
        names: ["authHeaderPrefix", "shortTimeFormat", "timeFormat"],
      },
      {
        path: "agent/ssm/rsaauth/ssm_rsaV4.go",
        names: ["SsmAuthHeader"],
      },
      {
        path: "extra/aws-sdk-go-v2/service/ssm/api_op_RegisterManagedInstance.go",
        names: [
          "RegisterManagedInstanceInput",
          "RegisterManagedInstanceOutput",
        ],
      },
      {
        path: "extra/aws-sdk-go-v2/service/ssm/api_op_RequestManagedInstanceRoleToken.go",
        names: [
          "RequestManagedInstanceRoleTokenInput",
          "RequestManagedInstanceRoleTokenOutput",
        ],
      },
      {
        path: "extra/aws-sdk-go-v2/service/ssm/api_op_UpdateManagedInstancePublicKey.go",
        names: [
          "UpdateManagedInstancePublicKeyInput",
          "UpdateManagedInstancePublicKeyOutput",
        ],
      },
      {
        path: "extra/aws-sdk-go-v2/service/ssm/api_op_UpdateInstanceInformation.go",
        names: [
          "UpdateInstanceInformationInput",
          "UpdateInstanceInformationOutput",
        ],
      },
    ],
  },
  "aws-client": {
    title: "AWS's client",
    versionFile:
      "https://s3.amazonaws.com/session-manager-downloads/plugin/latest/VERSION",
    repository: "https://github.com/aws/session-manager-plugin",
    files: [
      {
        path: "src/config/config.go",
        all: true,
        names: [
          "MessageSchemaVersion",
          "RolePublishSubscribe",
          "StreamDataPayloadSize",
          "TerminateSessionFlagSupportedAfterThisAgentVersion",
          "TCPMultiplexingSupportedAfterThisAgentVersion",
          "TCPMultiplexingWithSmuxKeepAliveDisabledAfterThisAgentVersion",
        ],
      },
      {
        path: "src/message/clientmessage.go",
        all: true,
        names: [
          "AcknowledgeContent",
          "AcknowledgeMessage",
          "ChannelClosed",
          "ChannelClosedMessage",
          "ClientMessage",
          "ClientMessage_PayloadOffset",
          "InputStreamMessage",
          "OutputStreamMessage",
          "PayloadType",
          "PayloadTypeFlag",
          "StartPublicationMessage",
        ],
      },
      {
        path: "src/message/handshakemessage.go",
        all: true,
        names: [
          "ActionType",
          "HandshakeCompletePayload",
          "HandshakeRequestPayload",
          "HandshakeResponsePayload",
          "SessionTypeRequest",
        ],
      },
      {
        path: "src/service/service.go",
        all: true,
        names: ["OpenDataChannelInput"],
      },
      {
        path: "src/sessionmanagerplugin/session/portsession/portsession.go",
        names: ["LocalPortForwardingType", "PortParameters"],
      },
    ],
  },
};

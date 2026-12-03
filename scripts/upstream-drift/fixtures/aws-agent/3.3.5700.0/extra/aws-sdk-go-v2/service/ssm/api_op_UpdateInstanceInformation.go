// Excerpt, made for zae-tunnel's tests: only the package, constants and structs are kept.

package ssm

type UpdateInstanceInformationInput struct {
	AgentName *string

	AgentStatus *string

	AgentVersion *string

	AvailabilityZone *string

	AvailabilityZoneId *string

	ComputerName *string

	// IPAddress is a sensitive parameter and its value will be
	// replaced with "sensitive" in string returned by UpdateInstanceInformationInput's
	// String and GoString methods.
	IPAddress *string

	// InstanceId is a required field
	InstanceId *string

	PlatformName *string

	PlatformType *string

	PlatformVersion *string

	SourceId *string

	SourceLocation *string

	SourceType *string

	SSMConnectionChannel *string

	noSmithyDocumentSerde
}

type UpdateInstanceInformationOutput struct {
	// Metadata pertaining to the operation's result.
	ResultMetadata middleware.Metadata

	noSmithyDocumentSerde
}


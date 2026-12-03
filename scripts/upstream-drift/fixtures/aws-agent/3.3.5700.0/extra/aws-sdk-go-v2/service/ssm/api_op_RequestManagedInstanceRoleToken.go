// Excerpt, made for zae-tunnel's tests: only the package, constants and structs are kept.

package ssm

type RequestManagedInstanceRoleTokenInput struct {
	// Fingerprint is a required field
	Fingerprint *string

	noSmithyDocumentSerde
}

type RequestManagedInstanceRoleTokenOutput struct {
	// AccessKeyId is a sensitive parameter and its value will be
	// replaced with "sensitive" in string returned by RequestManagedInstanceRoleTokenOutput's
	// String and GoString methods.
	AccessKeyId *string

	// SecretAccessKey is a sensitive parameter and its value will be
	// replaced with "sensitive" in string returned by RequestManagedInstanceRoleTokenOutput's
	// String and GoString methods.
	SecretAccessKey *string

	// SessionToken is a sensitive parameter and its value will be
	// replaced with "sensitive" in string returned by RequestManagedInstanceRoleTokenOutput's
	// String and GoString methods.
	SessionToken *string

	TokenExpirationDate *time.Time

	UpdateKeyPair *bool

	// Metadata pertaining to the operation's result.
	ResultMetadata middleware.Metadata

	noSmithyDocumentSerde
}


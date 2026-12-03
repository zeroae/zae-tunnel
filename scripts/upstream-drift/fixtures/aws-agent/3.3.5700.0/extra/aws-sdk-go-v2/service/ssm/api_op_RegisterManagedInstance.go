// Excerpt, made for zae-tunnel's tests: only the package, constants and structs are kept.

package ssm

type RegisterManagedInstanceInput struct {

	// The ID assigned to the managed node when you registered it using the activation
	// process.
	//
	// This member is required.
	ActivationCode *string

	ActivationId *string

	Fingerprint *string

	IamRole *string

	PublicKey *string

	PublicKeyType *string

	Provider *string

	Tags []types.Tag

	noSmithyDocumentSerde
}

type RegisterManagedInstanceOutput struct {
	InstanceId *string
	// Metadata pertaining to the operation's result.
	ResultMetadata middleware.Metadata

	noSmithyDocumentSerde
}


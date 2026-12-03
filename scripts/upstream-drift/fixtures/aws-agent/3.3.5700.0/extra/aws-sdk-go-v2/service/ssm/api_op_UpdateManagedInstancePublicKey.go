// Excerpt, made for zae-tunnel's tests: only the package, constants and structs are kept.

package ssm

type UpdateManagedInstancePublicKeyInput struct {
	// NewPublicKey is a required field
	NewPublicKey *string

	// NewPublicKeyType is a required field
	NewPublicKeyType *string

	noSmithyDocumentSerde
}

type UpdateManagedInstancePublicKeyOutput struct {
	// Metadata pertaining to the operation's result.
	ResultMetadata middleware.Metadata

	noSmithyDocumentSerde
}


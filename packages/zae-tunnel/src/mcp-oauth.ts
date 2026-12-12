// The OAuth operations of the official MCP TypeScript SDK that the page's sign-in calls
// (spec #360, decision 46): its lower-level ones, and not `auth()`, whose defaults are
// not ours (sign-in.ts says which). The build bundles this module, with what it reaches
// of the SDK, in place of tsc's copy (bundle-sdk.mjs), so that a page with no bundler
// loads the package as it did, with the one name in its import map.

export {
  discoverAuthorizationServerMetadata,
  discoverOAuthProtectedResourceMetadata,
  exchangeAuthorization,
  IssuerMismatchError,
  OAuthError,
  refreshAuthorization,
  startAuthorization,
} from "@modelcontextprotocol/client";

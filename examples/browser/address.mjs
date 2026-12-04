// Where the example's page is served, which the test deployment lists among its pages'
// redirect addresses and origins (infra/deployments.ts). A deployment of your own lists
// it too, or the address you serve the page at: `pageRedirects` and `pageOrigins` of
// the construct.

/** The page's origin: a deployment's `pageOrigins` lists it. */
export const ORIGIN = "http://localhost:8080";

/** Where the sign-in sends the person back to: a deployment's `pageRedirects` lists it. */
export const REDIRECT = `${ORIGIN}/`;

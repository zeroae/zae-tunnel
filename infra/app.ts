import { App } from "aws-cdk-lib";
import { deployments } from "./deployments.ts";
import { githubActions } from "./github-actions.ts";

const app = new App();
deployments(app);
githubActions(app);

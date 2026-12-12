import { SERVICES } from "../shared";

export const deploymentGroupId = "docs";

export const deploy = () => ({
  services: {
    [SERVICES.docs]: {
      type: "serverless",
      ports: { 3000: { protocol: "http" } },
      dockerfilePath: "Dockerfile",
      minInstances: 1,
      maxInstances: 2,
      env: {},
    },
  },
});

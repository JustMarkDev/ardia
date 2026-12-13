import { POSTGRES_17_7, SEAWEEDFS_4_51, SECRETS, SERVICES } from "../shared";

export const deploymentGroupId = "sync-relay";

export const SYNC_RELAY_URL = "https://sync.ardia.dev";

export const deploy = ({ secret, service }: any) => ({
  services: {
    [SERVICES.syncRelay]: {
      type: "server",
      public: true,
      minInstances: 2,
      maxInstances: 6,
      memory: "512MB",
      ports: { 4321: { protocol: "http" } },
      rootDirectory: "app",
      dockerfilePath: "Dockerfile",
      env: {
        HOST: "0.0.0.0",
        PORT: "4321",
        RELAY_PUBLIC_URL: SYNC_RELAY_URL,
        PGHOST: service(SERVICES.syncRelayDb).hostname(),
        PGPORT: "5432",
        PGUSER: "syncrelay",
        PGDATABASE: "syncrelay",
        PGPASSWORD: secret(SECRETS.syncRelayPostgresPassword),
        OBJECTS_HOST: service(SERVICES.syncRelayObjects).hostname(),
        RELAY_CLIENT_IP_HEADER: "fly-client-ip",
        RELAY_QUOTA_BYTES: String(50 * 1024 * 1024),
        RELAY_RETENTION_DAYS: "365",
        RELAY_MAX_BLOB_BYTES: String(8 * 1024 * 1024),
        RELAY_MAX_DEVICES: "32",
        RELAY_MAX_SCOPES: "64",
      },
    },

    [SERVICES.syncRelayDb]: {
      type: "server",
      minInstances: 1,
      memory: "1GB",
      ports: { 5432: { protocol: "tcp" } },
      image: POSTGRES_17_7,
      persistentVolumes: { pgdata: { path: "/data/pgdata", sizeGb: 20 } },
      env: {
        POSTGRES_USER: "syncrelay",
        POSTGRES_DB: "syncrelay",
        POSTGRES_PASSWORD: secret(SECRETS.syncRelayPostgresPassword),
        PGDATA: "/data/pgdata",
      },
    },

    [SERVICES.syncRelayObjects]: {
      type: "server",
      minInstances: 1,
      memory: "1GB",
      ports: { 8888: { protocol: "tcp" } },
      image: SEAWEEDFS_4_51,
      startCommand:
        "mkdir -p /data/weed && cd /data/weed && " +
        "exec weed server -dir=/data/weed -filer -master.volumePreallocate=false -master.volumeSizeLimitMB=512 -volume.max=40",
      persistentVolumes: { blobs: { path: "/data", sizeGb: 25 } },
      env: {},
    },
  },
});

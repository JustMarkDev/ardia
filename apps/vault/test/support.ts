import { after } from "node:test";
import { PGlite } from "@electric-sql/pglite";
import { memoryAdapter } from "better-auth/adapters/memory";
import { createApp } from "../src/app.ts";
import { createAuth } from "../src/auth.ts";
import type { Auth, AuthOptions, VerificationSender } from "../src/auth.ts";
import { migrate } from "../src/db.ts";
import type { Row, SqlClient, SqlPool } from "../src/db.ts";
import { MemoryRepository } from "../src/memory.ts";
import { PostgresRepository } from "../src/postgres.ts";
import type { VaultRepository } from "../src/repository.ts";

export const SECRET = "test-secret-that-is-long-enough-for-better-auth-0123456789";
export const BASE = "http://localhost:3000";
export const KDF = JSON.stringify({ algorithm: "pbkdf2-sha256", iterations: 600000, salt: "AAAAAAAAAAAAAAAAAAAAAA" });
export const STORES = ["postgres", "memory"] as const;
export type Store = (typeof STORES)[number];

function commandOf(text: string): string {
  return /^\s*(\w+)/.exec(text)?.[1]?.toUpperCase() ?? "";
}

export function pglitePool(db: PGlite, onEnd: () => Promise<void> = () => db.close()): SqlPool & { queries: string[] } {
  let tail: Promise<void> = Promise.resolve();
  const queries: string[] = [];
  const acquire = async (): Promise<() => void> => {
    let release: () => void = () => {};
    const previous = tail;
    tail = new Promise<void>((done) => {
      release = done;
    });
    await previous;
    return release;
  };
  const run = async <R extends Row>(text: string, params?: unknown[]) => {
    queries.push(text);
    if (params === undefined) {
      const results = await db.exec(text);
      const last = results[results.length - 1];
      return { rows: (last?.rows ?? []) as R[], rowCount: last?.affectedRows ?? 0, command: commandOf(text) };
    }
    const result = await db.query<R>(text, params);
    return { rows: result.rows, rowCount: result.affectedRows ?? result.rows.length, command: commandOf(text) };
  };
  return {
    queries,
    async connect(): Promise<SqlClient> {
      const release = await acquire();
      let released = false;
      return {
        query: run,
        release: () => {
          if (released) return;
          released = true;
          release();
        },
      };
    },
    async query<R extends Row>(text: string, params?: unknown[]) {
      const release = await acquire();
      try {
        return await run<R>(text, params);
      } finally {
        release();
      }
    },
    async end() {
      await onEnd();
    },
  };
}

export type Harness = {
  store: Store;
  fetch: (request: Request) => Promise<Response>;
  repo: VaultRepository;
  auth: Auth;
  pool: (SqlPool & { queries: string[] }) | null;
  clock: { now: number };
  close: () => Promise<void>;
};

export type HarnessOptions = {
  perUserPerMinute?: number;
  perIpPerMinute?: number;
  maxInflightBodyBytes?: number;
  maxInflightClientBytes?: number;
  maxInflightBodies?: number;
  maxInflightPerClient?: number;
  bodyReadTimeoutMs?: number;
  allowedOrigins?: string[];
  authRateLimit?: boolean;
  clientIpHeader?: string;
  requireEmailVerification?: boolean;
  sendVerificationEmail?: VerificationSender;
};

type PooledDb = { db: PGlite; truncateSql: string };
const idleDbs: PooledDb[] = [];
const allDbs = new Set<PGlite>();

after(async () => {
  idleDbs.length = 0;
  await Promise.allSettled([...allDbs].map((db) => db.close()));
  allDbs.clear();
});

async function acquireDb(): Promise<PooledDb> {
  const existing = idleDbs.pop();
  if (existing) {
    if (existing.truncateSql) await existing.db.exec(existing.truncateSql);
    return existing;
  }
  const db = new PGlite();
  allDbs.add(db);
  const boot = pglitePool(db);
  await migrate(boot);
  const { rows } = await boot.query<{ tablename: string }>(
    "SELECT tablename FROM pg_tables WHERE schemaname = 'public' AND tablename <> 'vault_migrations' ORDER BY tablename",
  );
  const tables = rows.map((row) => `"${row.tablename.replace(/"/g, '""')}"`).join(", ");
  return { db, truncateSql: tables ? `TRUNCATE TABLE ${tables} RESTART IDENTITY CASCADE` : "" };
}

export async function harness(store: Store, options: HarnessOptions = {}): Promise<Harness> {
  const clock = { now: Date.parse("2026-12-07T12:00:00Z") };
  const now = () => clock.now;
  let pool: (SqlPool & { queries: string[] }) | null = null;
  let repo: VaultRepository;
  let database: AuthOptions["database"];
  if (store === "postgres") {
    const pooled = await acquireDb();
    let released = false;
    pool = pglitePool(pooled.db, async () => {
      if (released) return;
      released = true;
      idleDbs.push(pooled);
    });
    database = pool;
    repo = new PostgresRepository(pool);
  } else {
    const tables: Record<string, Record<string, unknown>[]> = { user: [], session: [], account: [], verification: [], rateLimit: [] };
    database = memoryAdapter(tables);
    repo = new MemoryRepository(tables, now);
  }
  const allowedOrigins = options.allowedOrigins ?? ["https://allowed.example"];
  const auth = createAuth({ database, secret: SECRET, baseURL: BASE, trustedOrigins: allowedOrigins, rateLimit: options.authRateLimit ?? false, rateLimitStorage: "memory", sendVerificationEmail: options.sendVerificationEmail });
  const { fetch } = createApp({ auth, repo, secret: SECRET, baseURL: BASE, allowedOrigins, now, perUserPerMinute: options.perUserPerMinute, perIpPerMinute: options.perIpPerMinute, maxInflightBodyBytes: options.maxInflightBodyBytes, maxInflightClientBytes: options.maxInflightClientBytes, maxInflightBodies: options.maxInflightBodies, maxInflightPerClient: options.maxInflightPerClient, bodyReadTimeoutMs: options.bodyReadTimeoutMs, clientIpHeader: options.clientIpHeader, requireEmailVerification: options.requireEmailVerification });
  return { store, fetch, repo, auth, pool, clock, close: async () => pool?.end() };
}

export type Answer = { status: number; body: any; headers: Headers };

export async function call(h: Harness, method: string, path: string, body?: unknown, token?: string, headers: Record<string, string> = {}, ip?: string): Promise<Answer> {
  const init: RequestInit = { method, headers: { ...headers } };
  if (body !== undefined) {
    (init.headers as Record<string, string>)["content-type"] = "application/json";
    init.body = typeof body === "string" ? body : JSON.stringify(body);
  }
  if (token) (init.headers as Record<string, string>).authorization = `Bearer ${token}`;
  const response = await h.fetch(Object.assign(new Request(`${BASE}${path}`, init), { ip }));
  const text = await response.text();
  let parsed: unknown = null;
  try {
    parsed = text ? JSON.parse(text) : null;
  } catch {
    parsed = text;
  }
  return { status: response.status, body: parsed, headers: response.headers };
}

export function password(seed: string): string {
  return Buffer.from(seed.padEnd(32, "#").slice(0, 32)).toString("base64url");
}

export async function signUp(h: Harness, email: string): Promise<{ token: string; userId: string }> {
  const answer = await call(h, "POST", "/api/auth/sign-up/email", { email, password: password(email), name: email, kdf: KDF });
  if (answer.status !== 200) throw new Error(`sign up failed: ${answer.status} ${JSON.stringify(answer.body)}`);
  return { token: answer.headers.get("set-auth-token") ?? answer.body.token, userId: answer.body.user.id };
}

export function envelope(fill = 7, bytes = 64): string {
  const raw = Buffer.alloc(bytes, fill);
  raw[0] = 1;
  return raw.toString("base64url");
}

export function itemId(n: number): string {
  return `item-${String(n).padStart(16, "0")}`;
}

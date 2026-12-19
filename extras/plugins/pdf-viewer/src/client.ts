export type Output = { id: number; stream: "stdout" | "stderr"; data: string };
export type Exited = { id: number; code: number | null; signal: number | null };

export type ProcessPort = {
  spawn(command: string, args: string[]): Promise<{ id: number }>;
  write(id: number, data: string): Promise<unknown>;
  kill(id: number): Promise<unknown>;
  onOutput(listener: (event: Output) => void): void;
  onExit(listener: (event: Exited) => void): void;
};

export type Timers = {
  set(callback: () => void, ms: number): unknown;
  clear(handle: unknown): void;
};

export type Launch = { command: string; args: string[] };

export type TileEvent = {
  docId: string;
  key: string;
  page: number;
  scaleQ: number;
  col: number;
  row: number;
  preview: boolean;
  theme: string;
  path: string | null;
  solid: string | null;
  x: number;
  y: number;
  w: number;
  h: number;
  pw: number;
  ph: number;
};

export type FindMatch = { page: number; index: number; snippet: string; rects: Array<{ x: number; y: number; w: number; h: number }> };

export type FindProgress = {
  docId: string;
  searchId: number | string;
  page: number;
  matches: FindMatch[];
  scanned: number;
  total: number;
  done: boolean;
};

export type ClientState = "idle" | "starting" | "ready" | "failed" | "stopped";

export const MAX_LINE = 16 * 1024 * 1024;
export const ERROR_TIMEOUT = -32000;
export const ERROR_EXITED = -32001;
export const ERROR_UNAVAILABLE = -32002;
export const ERROR_PASSWORD = 1001;
export const ERROR_BAD_PASSWORD = 1002;
export const LEGACY_ERROR_PASSWORD = 4010;
export const LEGACY_ERROR_BAD_PASSWORD = 4011;

export class RpcError extends Error {
  readonly code: number;
  readonly data: unknown;

  constructor(code: number, message: string, data?: unknown) {
    super(message);
    this.name = "RpcError";
    this.code = code;
    this.data = data;
  }
}

export function isPasswordError(error: unknown): "required" | "wrong" | null {
  if (!(error instanceof RpcError)) return null;
  if (error.code === ERROR_BAD_PASSWORD || error.code === LEGACY_ERROR_BAD_PASSWORD) return "wrong";
  if (error.code === ERROR_PASSWORD || error.code === LEGACY_ERROR_PASSWORD) return "required";
  if (/invalid_password/i.test(error.message)) return "wrong";
  if (/incorrect password|wrong password|bad password/i.test(error.message)) return "wrong";
  if (/password/i.test(error.message)) return "required";
  return null;
}

export class LineFramer {
  private buffer = "";
  overflowed = false;

  push(chunk: string): string[] {
    this.buffer += chunk;
    const lines: string[] = [];
    let start = 0;
    let at = this.buffer.indexOf("\n", start);
    while (at >= 0) {
      const line = this.buffer.slice(start, at).replace(/\r$/, "");
      if (line.trim()) lines.push(line);
      start = at + 1;
      at = this.buffer.indexOf("\n", start);
    }
    this.buffer = this.buffer.slice(start);
    if (this.buffer.length > MAX_LINE) {
      this.buffer = "";
      this.overflowed = true;
    }
    return lines;
  }

  finish(): string[] {
    const rest = this.buffer.replace(/\r$/, "");
    this.buffer = "";
    return rest.trim() ? [rest] : [];
  }
}

type Pending = {
  method: string;
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer: unknown;
};

export type ClientOptions = {
  port: ProcessPort;
  launch: () => Promise<Launch>;
  timers?: Timers;
  timeoutMs?: number;
  maxRestarts?: number;
  restartWindowMs?: number;
  now?: () => number;
};

const defaultTimers: Timers = {
  set: (callback, ms) => setTimeout(callback, ms),
  clear: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

export class DarklineClient {
  state: ClientState = "idle";
  lastError: string | null = null;
  stderr = "";
  private readonly port: ProcessPort;
  private readonly launch: () => Promise<Launch>;
  private readonly timers: Timers;
  private readonly timeoutMs: number;
  private readonly maxRestarts: number;
  private readonly restartWindowMs: number;
  private readonly now: () => number;
  private processId = 0;
  private starting: Promise<number> | null = null;
  private early: Array<{ kind: "output"; event: Output } | { kind: "exit"; event: Exited }> = [];
  private framer = new LineFramer();
  private nextId = 1;
  private readonly pending = new Map<number, Pending>();
  private readonly tileListeners = new Set<(event: TileEvent) => void>();
  private readonly findListeners = new Set<(event: FindProgress) => void>();
  private readonly restartListeners = new Set<() => void>();
  private readonly crashes: number[] = [];
  private everStarted = false;

  constructor(options: ClientOptions) {
    this.port = options.port;
    this.launch = options.launch;
    this.timers = options.timers ?? defaultTimers;
    this.timeoutMs = options.timeoutMs ?? 30000;
    this.maxRestarts = options.maxRestarts ?? 3;
    this.restartWindowMs = options.restartWindowMs ?? 60000;
    this.now = options.now ?? (() => Date.now());
    this.port.onOutput((event) => this.hearOutput(event));
    this.port.onExit((event) => this.hearExit(event));
  }

  onTile(listener: (event: TileEvent) => void): () => void {
    this.tileListeners.add(listener);
    return () => this.tileListeners.delete(listener);
  }

  onFind(listener: (event: FindProgress) => void): () => void {
    this.findListeners.add(listener);
    return () => this.findListeners.delete(listener);
  }

  onRestart(listener: () => void): () => void {
    this.restartListeners.add(listener);
    return () => this.restartListeners.delete(listener);
  }

  pendingCount(): number {
    return this.pending.size;
  }

  get pid(): number {
    return this.processId;
  }

  async request<T = unknown>(method: string, params: Record<string, unknown> = {}, options: { timeoutMs?: number } = {}): Promise<T> {
    if (this.state === "stopped") throw new RpcError(ERROR_UNAVAILABLE, "The PDF engine was stopped.");
    if (this.state === "failed") throw new RpcError(ERROR_UNAVAILABLE, this.lastError ?? "The PDF engine keeps stopping.");
    const id = await this.ensure();
    const requestId = this.nextId++;
    const line = `${JSON.stringify({ id: requestId, method, params })}\n`;
    return new Promise<T>((resolve, reject) => {
      const timer = this.timers.set(() => {
        if (!this.pending.delete(requestId)) return;
        reject(new RpcError(ERROR_TIMEOUT, `The PDF engine didn't answer ${method} in time.`));
      }, options.timeoutMs ?? this.timeoutMs);
      this.pending.set(requestId, { method, resolve: resolve as (value: unknown) => void, reject, timer });
      this.port.write(id, line).catch((error: unknown) => {
        const entry = this.pending.get(requestId);
        if (!entry) return;
        this.pending.delete(requestId);
        this.timers.clear(entry.timer);
        reject(new RpcError(ERROR_UNAVAILABLE, `Couldn't reach the PDF engine: ${messageOf(error)}`));
      });
    });
  }

  async stop(): Promise<void> {
    const id = this.processId;
    this.state = "stopped";
    this.processId = 0;
    this.starting = null;
    this.failAll(new RpcError(ERROR_UNAVAILABLE, "The PDF engine was stopped."));
    if (id) await this.port.kill(id).catch(() => {});
  }

  reset(): void {
    if (this.state === "failed" || this.state === "stopped") {
      this.state = "idle";
      this.crashes.length = 0;
      this.lastError = null;
    }
  }

  private ensure(): Promise<number> {
    if (this.processId && this.state === "ready") return Promise.resolve(this.processId);
    if (this.starting) return this.starting;
    this.state = "starting";
    this.early = [];
    const starting = (async () => {
      try {
        const launch = await this.launch();
        const started = await this.port.spawn(launch.command, launch.args);
        if (this.state === "stopped") {
          await this.port.kill(started.id).catch(() => {});
          throw new RpcError(ERROR_UNAVAILABLE, "The PDF engine was stopped.");
        }
        this.processId = started.id;
        this.framer = new LineFramer();
        this.state = "ready";
        const early = this.early;
        this.early = [];
        const restarted = this.everStarted;
        this.everStarted = true;
        for (const item of early) {
          if (item.event.id !== started.id) continue;
          if (item.kind === "output") this.hearOutput(item.event);
          else this.hearExit(item.event);
        }
        if (restarted && this.processId === started.id) for (const listener of [...this.restartListeners]) safely(listener);
        return started.id;
      } catch (error) {
        if (this.state !== "stopped") this.state = "idle";
        this.lastError = `Couldn't start the PDF engine: ${messageOf(error)}`;
        throw error instanceof RpcError ? error : new RpcError(ERROR_UNAVAILABLE, this.lastError);
      } finally {
        this.starting = null;
      }
    })();
    this.starting = starting;
    return starting;
  }

  private hearOutput(event: Output): void {
    if (this.state === "starting" && !this.processId) {
      this.early.push({ kind: "output", event });
      return;
    }
    if (event.id !== this.processId) return;
    if (event.stream === "stderr") {
      this.stderr = (this.stderr + event.data).slice(-4096);
      return;
    }
    for (const line of this.framer.push(event.data)) this.take(line);
  }

  private hearExit(event: Exited): void {
    if (this.state === "starting" && !this.processId) {
      this.early.push({ kind: "exit", event });
      return;
    }
    if (event.id !== this.processId) return;
    for (const line of this.framer.finish()) this.take(line);
    this.processId = 0;
    if (this.state === "stopped") return;
    const detail = this.stderr.trim().split("\n").pop() ?? "";
    this.failAll(new RpcError(ERROR_EXITED, detail ? `The PDF engine stopped: ${detail}` : "The PDF engine stopped."));
    const now = this.now();
    this.crashes.push(now);
    while (this.crashes.length && now - this.crashes[0] > this.restartWindowMs) this.crashes.shift();
    if (this.crashes.length > this.maxRestarts) {
      this.state = "failed";
      this.lastError = detail ? `The PDF engine keeps stopping: ${detail}` : "The PDF engine keeps stopping.";
      return;
    }
    this.state = "idle";
    this.ensure().catch(() => {});
  }

  private take(line: string): void {
    let message: unknown;
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    if (!message || typeof message !== "object") return;
    const record = message as Record<string, unknown>;
    if (typeof record.event === "string") {
      this.dispatch(record.event, (record.params ?? {}) as Record<string, unknown>);
      return;
    }
    const id = record.id;
    if (typeof id !== "number") return;
    const entry = this.pending.get(id);
    if (!entry) return;
    this.pending.delete(id);
    this.timers.clear(entry.timer);
    const failure = record.error as { code?: unknown; message?: unknown; data?: unknown } | undefined;
    if (failure && typeof failure === "object") {
      const code = typeof failure.code === "number" ? failure.code : -32603;
      const text = typeof failure.message === "string" && failure.message ? failure.message : `${entry.method} failed.`;
      entry.reject(new RpcError(code, text, failure.data));
      return;
    }
    entry.resolve(record.result ?? null);
  }

  private dispatch(event: string, params: Record<string, unknown>): void {
    if (event === "tile") {
      const tile = params as unknown as TileEvent;
      for (const listener of [...this.tileListeners]) safely(() => listener(tile));
    } else if (event === "findProgress") {
      const progress = params as unknown as FindProgress;
      for (const listener of [...this.findListeners]) safely(() => listener(progress));
    }
  }

  private failAll(error: RpcError): void {
    const entries = [...this.pending.values()];
    this.pending.clear();
    for (const entry of entries) {
      this.timers.clear(entry.timer);
      entry.reject(error);
    }
  }
}

function safely(run: () => void): void {
  try {
    run();
  } catch {
    return;
  }
}

export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function isWindowsPath(path: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(path) || path.includes("\\");
}

export function joinPath(base: string, ...parts: string[]): string {
  const separator = isWindowsPath(base) ? "\\" : "/";
  let out = base.replace(/[\\/]+$/, "");
  for (const part of parts) out += separator + part.replace(/^[\\/]+|[\\/]+$/g, "");
  return out;
}

export async function resolveLaunch(
  paths: { pluginDir: string; storageDir: string },
  exists: (path: string) => Promise<boolean>,
): Promise<Launch> {
  const binary = isWindowsPath(paths.pluginDir) ? "ardia-darkline.exe" : "ardia-darkline";
  const bundled = joinPath(paths.pluginDir, "bin", binary);
  const cacheDir = joinPath(paths.storageDir, "tile-cache");
  const found = await exists(bundled).catch(() => false);
  return { command: found ? bundled : "ardia-darkline", args: ["--cache-dir", cacheDir] };
}

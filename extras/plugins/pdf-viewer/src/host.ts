import { exit, kill, output, spawn, write } from "ardia/process";
import { exists, mkdir, paths, pickFile, printFile, remove, saveFile } from "ardia/fs";
import { fetchToFile } from "ardia/net";
import { contentType, list, navigate, open, saveDocument } from "ardia/tabs";
import { registerSlot, unregister } from "ardia/chrome";
import { writeText } from "ardia/clipboard";
import { get, set } from "ardia/storage";
import { DarklineClient, isWindowsPath, joinPath, resolveLaunch } from "./client.ts";
import { fileUrlOf } from "./detect.ts";
import type { Exited, Output, ProcessPort } from "./client.ts";
import { Registry, sharedRegistry } from "./store.ts";
import type { Services } from "./store.ts";
import { Watcher } from "./watcher.ts";
import type { SlotSpec, WatchHost } from "./watcher.ts";

const port: ProcessPort = {
  spawn: (command: string, args: string[]) => spawn(command, args, {}),
  write: (id: number, data: string) => write(id, data),
  kill: (id: number) => kill(id, "term"),
  onOutput: (listener: (event: Output) => void) => {
    output.on(listener);
  },
  onExit: (listener: (event: Exited) => void) => {
    exit.on(listener);
  },
};

let staging: Promise<string> | null = null;

function stagingDir(): Promise<string> {
  if (!staging) {
    staging = (async () => {
      const dir = joinPath(paths().storageDir, "documents");
      await mkdir(dir, { recursive: true }).catch(() => {});
      return dir;
    })();
  }
  return staging;
}

function services(engine: DarklineClient): Services {
  return {
    engine,
    saveDocument: (tabId: string, path: string) => saveDocument(tabId, path),
    fetchToFile: (url: string, path: string) => fetchToFile(url, path, { timeoutMs: 120000 }),
    stagingPath: async (name: string) => joinPath(await stagingDir(), name),
    remove: (path: string) => remove(path, {}),
    readPref: (key: string) => get(key),
    writePref: (key: string, value: unknown) => set(key, value),
    copy: (text: string) => writeText(text),
    chooseSavePath: (name: string, extensions: string[]) => saveFile({ title: "Save", defaultName: name, extensions }),
    print: async (path: string) => {
      const printed = (await printFile(path)) as { ok?: boolean } | null;
      if (!printed || printed.ok !== true) throw new Error("The system couldn't print this PDF.");
    },
    openUrl: (url: string) => open(url, {}),
    defer: (run: () => void, ms: number) => setTimeout(run, ms),
    cancel: (handle: unknown) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    now: () => Date.now(),
  };
}

export function registry(): Registry {
  return sharedRegistry(() => {
    const engine = new DarklineClient({
      port,
      launch: async () => {
        const where = paths();
        const launch = await resolveLaunch(where, (path: string) => exists(path));
        await mkdir(launch.args[1], { recursive: true }).catch(() => {});
        return launch;
      },
    });
    const created = new Registry(services(engine));
    void created.loadPrefs();
    return created;
  });
}

export const watchHost: WatchHost = {
  list: () => listTabs(),
  contentType: (tabId: string) => contentType(tabId),
  registerSlot: (spec: SlotSpec) => registerSlot(spec),
  unregister: (handle: unknown) => unregister(handle as number),
};

function listTabs() {
  return list().map((tab: { id: string; url?: string | null; loading?: boolean }) => ({ id: tab.id, url: tab.url ?? null, loading: !!tab.loading }));
}

export function watcher(): Watcher {
  const holder = globalThis as unknown as { __darklinePdfWatcher?: Watcher };
  if (!holder.__darklinePdfWatcher) {
    const docs = registry();
    holder.__darklinePdfWatcher = new Watcher(watchHost, {
      open: (tabId: string, url: string) => docs.open(tabId, url),
      close: (tabId: string) => docs.close(tabId),
    });
  }
  return holder.__darklinePdfWatcher;
}

export async function pickPdfs(): Promise<string[]> {
  const picked = await pickFile({ title: "Open PDF", extensions: ["pdf"], multiple: true }).catch(() => []);
  return Array.isArray(picked) ? picked : [];
}

export async function openPicked(replaceTabId: string | null): Promise<number> {
  const files = await pickPdfs();
  let opened = 0;
  for (const file of files) {
    const url = fileUrlOf(file);
    try {
      if (opened === 0 && replaceTabId) await navigate(replaceTabId, url);
      else await open(url, {});
      opened++;
    } catch {
      continue;
    }
  }
  return opened;
}

let macCache: boolean | null = null;

export function isMac(): boolean {
  if (macCache !== null) return macCache;
  try {
    const where = paths();
    const home = where.homeDir ?? "";
    macCache = !isWindowsPath(where.pluginDir) && (home.startsWith("/Users/") || (where.dataDir ?? "").includes("/Library/"));
  } catch {
    macCache = true;
  }
  return macCache;
}

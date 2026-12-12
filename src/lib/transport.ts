/**
 * Transport layer abstraction.
 * Detects whether we're running inside Tauri (desktop) or a plain browser (web mode).
 * In Tauri: uses IPC invoke(). In browser: uses HTTP POST to /api/{command}.
 */

import i18n from "@/lib/i18n";
import { toast } from "@/stores/toast-store";
import {
  type EnvironmentResult,
  isMergeable,
  mergeResults,
  splitId,
} from "./all-environments";
import {
  ALL_TARGET,
  getEnvironmentTarget,
  LOCAL_ONLY_COMMANDS,
  LOCAL_TARGET,
  READ_COMMAND,
} from "./environment-target";

// Tauri v2 injects __TAURI_INTERNALS__ on the window object
const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Use a Promise to avoid race condition: the first API call waits for the
// dynamic import to resolve before proceeding.
const tauriInvokePromise: Promise<
  (cmd: string, args?: Record<string, unknown>) => Promise<unknown>
> | null = isTauri
  ? import("@tauri-apps/api/core").then((mod) => mod.invoke)
  : null;

/**
 * Call a backend command.
 * - In Tauri: `invoke(command, args)` via IPC
 * - In browser: `POST /api/{command}` with JSON body
 */
export async function transport<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (tauriInvokePromise) {
    const invoke = await tauriInvokePromise;
    return invoke(command, args) as Promise<T>;
  }
  const target = getEnvironmentTarget();
  if (target === LOCAL_TARGET || LOCAL_ONLY_COMMANDS.has(command)) {
    return httpInvoke<T>(command, args);
  }
  if (target === ALL_TARGET) return allEnvironments<T>(command, args);
  return httpInvoke<T>(command, args, target);
}

/** Call a command on one environment, whichever is selected. Web only. */
export function invokeOn<T>(
  environment: string,
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  return httpInvoke<T>(
    command,
    args,
    environment === "local" ? undefined : environment,
  );
}

/** Settings keyed by name rather than id: set them everywhere. */
const FAN_OUT_COMMANDS = new Set(["set_agent_enabled"]);

/** Split id arguments by owning environment. Null when the args carry none. */
function routeByIds(
  args?: Record<string, unknown>,
): Map<string, Record<string, unknown>> | null {
  if (!args) return null;
  const routed = new Map<string, Record<string, unknown>>();
  const single = splitId(args.id) ?? splitId(args.cliId);
  if (single) {
    const key = "id" in args ? "id" : "cliId";
    routed.set(single.environment, { ...args, [key]: single.id });
    return routed;
  }
  if (Array.isArray(args.ids) && args.ids.length > 0) {
    for (const raw of args.ids) {
      const parts = splitId(raw);
      if (!parts) return null;
      const entry = routed.get(parts.environment) ?? { ...args, ids: [] };
      (entry.ids as string[]).push(parts.id);
      routed.set(parts.environment, entry);
    }
    return routed;
  }
  return null;
}

type Asked = { id: string; name: string; node?: string };

/** How long the machines and this one's name are kept between merged reads. */
const NODES_TTL_MS = 5_000;
let nodesCache: { at: number; asked: Promise<Asked[]> } | undefined;

/** Forget the machines, after one was added or removed. */
export function forgetNodes(): void {
  nodesCache = undefined;
}

/** This machine and every registered one: a merged page asks for them often. */
function everyMachine(): Promise<Asked[]> {
  if (nodesCache && Date.now() - nodesCache.at < NODES_TTL_MS) {
    return nodesCache.asked;
  }
  const asked = Promise.all([
    httpInvoke<{ id: string; name: string }[]>("list_nodes", {}),
    httpInvoke<{ node_name: string }>("server_info", {}),
  ]).then(([nodes, self]): Asked[] => [
    { id: "local", name: self.node_name },
    ...nodes.map((n) => ({ id: n.id, name: n.name, node: n.id })),
  ]);
  const entry = { at: Date.now(), asked };
  nodesCache = entry;
  // A failed lookup is not kept.
  asked.catch(() => {
    if (nodesCache === entry) nodesCache = undefined;
  });
  return asked;
}

/** The machines last reported unreachable, so each is said once. */
let reportedMissing = "";

function reportUnreachable(results: EnvironmentResult<unknown>[]) {
  const names = results
    .filter((r) => r.value === undefined)
    .map((r) => r.name)
    .sort();
  const key = names.join("\u0000");
  if (key === reportedMissing) return;
  reportedMissing = key;
  if (names.length) {
    toast.warning(
      i18n.t("environments:errors.someUnreachable", {
        names: names.join(", "),
      }),
    );
  }
}

/** Run a command on every registered environment (and this one) and merge. */
async function allEnvironments<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const routed = routeByIds(args);
  if (routed) {
    // Item-level commands go to whichever environment owns each row.
    const settled = await Promise.allSettled(
      Array.from(routed, ([environment, routedArgs]) =>
        httpInvoke<T>(
          command,
          routedArgs,
          environment === "local" ? undefined : environment,
        ),
      ),
    );
    const failed = settled.find((r) => r.status === "rejected");
    if (failed && failed.status === "rejected") throw failed.reason;
    const first = settled[0];
    return (first?.status === "fulfilled" ? first.value : undefined) as T;
  }
  // The library is shared, so with everything selected this machine records the
  // choice and delivers it to the others.
  if (command === "library_items") return httpInvoke<T>(command, args);
  if (FAN_OUT_COMMANDS.has(command)) {
    // A setting given a value applies to every environment.
    const nodes = await httpInvoke<{ id: string }[]>("list_nodes", {});
    const settled = await Promise.allSettled([
      httpInvoke<T>(command, args),
      ...nodes.map((n) => httpInvoke<T>(command, args, n.id)),
    ]);
    const failed = settled.find((r) => r.status === "rejected");
    if (failed && failed.status === "rejected") throw failed.reason;
    const first = settled[0];
    return (first?.status === "fulfilled" ? first.value : undefined) as T;
  }
  if (command === "scan_and_sync") {
    // A rescan only refreshes each machine's own inventory, so it is safe on
    // all of them. The local result is returned to the page.
    const nodes = await httpInvoke<{ id: string }[]>("list_nodes", {});
    const [local] = await Promise.all([
      httpInvoke<T>(command, args),
      ...nodes.map((n) =>
        httpInvoke<unknown>(command, args, n.id).catch(() => undefined),
      ),
    ]);
    return local;
  }
  if (!isMergeable(command)) {
    if (READ_COMMAND.test(command)) return httpInvoke<T>(command, args);
    throw JSON.stringify({
      kind: "Validation",
      message: i18n.t("environments:errors.singleEnvironment"),
    });
  }
  const asked = await everyMachine();
  const results: EnvironmentResult<unknown>[] = await Promise.all(
    asked.map(async (entry) => {
      try {
        return {
          id: entry.id,
          name: entry.name,
          value: await httpInvoke<unknown>(command, args, entry.node),
        };
      } catch (error) {
        return {
          id: entry.id,
          name: entry.name,
          error: typeof error === "string" ? error : String(error),
        };
      }
    }),
  );
  if (results.every((r) => r.value === undefined)) {
    throw results[0]?.error ?? i18n.t("environments:errors.noResponse");
  }
  reportUnreachable(results);
  return mergeResults(command, results) as T;
}

/** Token for authenticated web mode — set by the login page or URL param */
let authToken: string | null = null;

export function setAuthToken(token: string): void {
  authToken = token;
  // localStorage (not sessionStorage) so the token survives across new tabs
  // and reloads — the user only has to open the `?token=` URL once.
  localStorage.setItem("hk_token", token);
}

export function getAuthToken(): string | null {
  if (authToken) return authToken;
  authToken = localStorage.getItem("hk_token");
  return authToken;
}

/**
 * Consume a `?token=` query param (printed by `hk serve` for authenticated
 * binds): store it, then strip it from the address bar via replaceState so the
 * token doesn't linger in browser history or leak via the Referer header on
 * outbound asset/badge requests. Mirrors Jupyter's `?token=` login flow.
 * Call once, before anything renders or fires a request.
 */
export function consumeUrlToken(): void {
  const url = new URL(window.location.href);
  const token = url.searchParams.get("token");
  if (!token) return;
  setAuthToken(token);
  url.searchParams.delete("token");
  window.history.replaceState({}, "", url.pathname + url.search + url.hash);
}

/** Convert camelCase keys to snake_case (Tauri invoke does this automatically) */
function toSnakeKeys(obj: Record<string, unknown>): Record<string, unknown> {
  const result: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(obj)) {
    const snakeKey = key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    result[snakeKey] = value;
  }
  return result;
}

async function httpInvoke<T>(
  command: string,
  args?: Record<string, unknown>,
  node?: string,
): Promise<T> {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };
  const token = getAuthToken();
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }

  const path = node ? `/api/node/${node}/${command}` : `/api/${command}`;
  const response = await fetch(path, {
    method: "POST",
    headers,
    body: JSON.stringify(toSnakeKeys(args ?? {})),
  });

  if (!response.ok) {
    const text = await response.text();
    // Throw as-is — parseError() in error-types.ts handles both
    // JSON HkError strings and plain text formats
    throw text || `HTTP ${response.status}`;
  }

  return response.json() as Promise<T>;
}

/** Running on macOS (desktop build or browser). */
export function isMac(): boolean {
  return /Mac/.test(navigator.platform);
}

/** Whether we're running in Tauri desktop or web browser */
export function isDesktop(): boolean {
  return isTauri;
}

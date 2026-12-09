/**
 * Transport layer abstraction.
 * Detects whether we're running inside Tauri (desktop) or a plain browser (web mode).
 * In Tauri: uses IPC invoke(). In browser: uses HTTP POST to /api/{command}.
 */

import {
  type EnvironmentResult,
  isMergeable,
  mergeResults,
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

/** Run a command on every registered environment (and this one) and merge. */
async function allEnvironments<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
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
      message:
        "Select a single environment to make changes. Changes are not applied to all environments at once.",
    });
  }
  const nodes = await httpInvoke<{ id: string; name: string }[]>(
    "list_nodes",
    {},
  );
  const self = await httpInvoke<{ node_name: string }>("server_info", {});
  const asked: { id: string; name: string; node?: string }[] = [
    { id: "local", name: self.node_name },
    ...nodes.map((n) => ({ id: n.id, name: n.name, node: n.id })),
  ];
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
    throw results[0]?.error ?? "No environment responded";
  }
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

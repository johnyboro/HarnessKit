import { create } from "zustand";
import type { SyncReport } from "@/lib/sync";
import { transport } from "@/lib/transport";

export type SyncRequest = { kind: string } & Record<string, unknown>;

interface SyncState {
  report?: SyncReport;
  busy: boolean;
  error?: string;
  showBuiltin: boolean;
  setShowBuiltin: (show: boolean) => void;
  /** Read the current state without changing anything. */
  load: () => Promise<void>;
  send: (request: SyncRequest) => Promise<boolean>;
}

export function failureMessage(failure: unknown): string {
  const text = failure instanceof Error ? failure.message : String(failure);
  try {
    return (JSON.parse(text) as { message?: string }).message ?? text;
  } catch {
    return text;
  }
}

let latest = 0;
let queue: Promise<unknown> = Promise.resolve();
const changed: Array<() => void> = [];

/** Run `listener` after something here may have changed files. */
export function onSyncChange(listener: () => void) {
  changed.push(listener);
}

export const useSyncStore = create<SyncState>((set) => {
  const run = async (request: SyncRequest) => {
    const turn = ++latest;
    const writes = request.kind !== "list";
    if (writes) set({ busy: true, error: undefined });
    try {
      const report = await transport<SyncReport>("library_items", { request });
      if (turn === latest) set({ report, error: undefined });
      if (writes) for (const listener of changed) listener();
      return true;
    } catch (failure) {
      set({ error: failureMessage(failure) });
      return false;
    } finally {
      if (writes) set({ busy: false });
    }
  };
  // The library takes one request at a time, so they are sent in turn.
  const send = (request: SyncRequest) => {
    const result = queue.then(() => run(request));
    queue = result;
    return result;
  };
  return {
    busy: false,
    showBuiltin: false,
    setShowBuiltin: (showBuiltin) => set({ showBuiltin }),
    load: async () => {
      await send({ kind: "list" });
    },
    send,
  };
});

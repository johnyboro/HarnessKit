import { create } from "zustand";
import type { SyncReport } from "@/lib/sync";
import { transport } from "@/lib/transport";

export type SyncRequest = { kind: string } & Record<string, unknown>;

interface SyncState {
  report?: SyncReport;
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

let queue: Promise<unknown> = Promise.resolve();
const changed: Array<() => void> = [];

/** Run `listener` after something here may have changed files. */
export function onSyncChange(listener: () => void) {
  changed.push(listener);
}

export const useSyncStore = create<SyncState>((set, get) => {
  const run = async (request: SyncRequest) => {
    const writes = request.kind !== "list";
    if (writes) set({ error: undefined });
    try {
      const report = await transport<SyncReport>("library_items", { request });
      // Only "Sync now" waits for the other machines, so only it can say how
      // that went.
      const peers =
        request.kind === "sync" ? report.peers : (get().report?.peers ?? []);
      set({ report: { ...report, peers }, error: undefined });
      if (writes) for (const listener of changed) listener();
      return true;
    } catch (failure) {
      set({ error: failureMessage(failure) });
      return false;
    }
  };
  // The library takes one request at a time, so they are sent in turn.
  const send = (request: SyncRequest) => {
    const result = queue.then(() => run(request));
    queue = result;
    return result;
  };
  return {
    showBuiltin: false,
    setShowBuiltin: (showBuiltin) => set({ showBuiltin }),
    load: async () => {
      await send({ kind: "list" });
    },
    send,
  };
});

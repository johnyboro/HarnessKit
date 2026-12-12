import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SyncReport } from "@/lib/sync";

const invokeOn = vi.fn();
const transport = vi.fn();
vi.mock("@/lib/transport", () => ({ invokeOn, transport }));

function report(id: string, name: string, revision = "r1"): SyncReport {
  return {
    items: [],
    untracked: [],
    default_mode: "automatic",
    remote: null,
    revision,
    machine: id,
    machines: [{ id, name }],
    setups: [],
    files: [],
    agents: [],
    builtin_plugins: [],
    profile_extensions: [],
    peers: [],
  };
}

async function load() {
  vi.resetModules();
  return import("../sync-store");
}

/** Answers `library_items` per environment; `list_nodes` names one peer. */
function machines(answer: (env: string, kind?: string) => unknown) {
  invokeOn.mockImplementation(
    async (
      env: string,
      command: string,
      args?: { request?: { kind: string } },
    ) => {
      if (command === "list_nodes") return [{ id: "b", name: "Box" }];
      return answer(env, args?.request?.kind);
    },
  );
}

beforeEach(() => {
  localStorage.clear();
  invokeOn.mockReset();
  transport.mockReset();
});

describe("with all environments selected", () => {
  beforeEach(() => localStorage.setItem("HK_ENVIRONMENT", "all"));

  it("leaves a machine that fails to list out, instead of its old report", async () => {
    let boxUp = true;
    machines((env) => {
      if (env === "b") {
        if (!boxUp) throw "offline";
        return report("b", "Box", "old");
      }
      return report("local", "Mine");
    });
    const { useSyncStore } = await load();
    await useSyncStore.getState().send({ kind: "list" });
    expect(useSyncStore.getState().machines?.map((m) => m.env)).toEqual([
      "local",
      "b",
    ]);

    boxUp = false;
    expect(await useSyncStore.getState().send({ kind: "list" })).toBe(false);
    const state = useSyncStore.getState();
    expect(state.machines?.map((m) => m.env)).toEqual(["local"]);
    expect(state.error).toContain("Box: offline");
  });

  it("says where a targeted change applied and where it failed, and reads again", async () => {
    const seen: string[] = [];
    machines((env, kind) => {
      seen.push(`${env}:${kind}`);
      if (env === "b" && kind === "apply") throw "disk full";
      return report(env, env === "b" ? "Box" : "Mine");
    });
    const { useSyncStore } = await load();
    await useSyncStore.getState().send({ kind: "list" });
    seen.length = 0;
    // Ask both machines to apply one key.
    const store = useSyncStore.getState();
    const ok = await store.act([
      { env: "local", request: { kind: "apply", key: "k" } },
      { env: "b", request: { kind: "apply", key: "k" } },
    ]);
    expect(ok).toBe(false);
    const { error, machines: held } = useSyncStore.getState();
    expect(error).toContain("disk full");
    // Every machine is read again after the change.
    expect(seen).toEqual(expect.arrayContaining(["local:list", "b:list"]));
    expect(held?.map((m) => m.env)).toEqual(["local", "b"]);
  });
});

describe("errors", () => {
  it("are kept by a poll that succeeds after a failed write", async () => {
    transport.mockImplementation(
      async (_: string, args: { request: { kind: string } }) => {
        if (args.request.kind === "track") throw "no space left";
        return report("local", "Mine");
      },
    );
    const { useSyncStore } = await load();
    expect(await useSyncStore.getState().send({ kind: "track" })).toBe(false);
    expect(useSyncStore.getState().error).toBe("no space left");

    await useSyncStore.getState().load();
    expect(useSyncStore.getState().error).toBe("no space left");
  });

  it("from a failed read go away when a read works again", async () => {
    let up = false;
    transport.mockImplementation(async () => {
      if (!up) throw "offline";
      return report("local", "Mine");
    });
    const { useSyncStore, pollDelay } = await load();
    const calm = pollDelay();
    await useSyncStore.getState().load();
    expect(useSyncStore.getState().error).toBe("offline");
    expect(pollDelay()).toBeGreaterThan(calm);

    up = true;
    await useSyncStore.getState().load();
    expect(useSyncStore.getState().error).toBeUndefined();
    expect(pollDelay()).toBe(calm);
  });
});

describe("loadOverview", () => {
  beforeEach(() => localStorage.clear());

  it("is read once for callers that ask together", async () => {
    machines((env) => report(env, env));
    const { useSyncStore } = await load();
    const { loadOverview } = useSyncStore.getState();
    await Promise.all([loadOverview(), loadOverview()]);
    const lists = invokeOn.mock.calls.filter(([, c]) => c === "list_nodes");
    expect(lists).toHaveLength(1);
    expect(useSyncStore.getState().overview).toHaveLength(2);
  });

  it("does not put an answer that came late over newer data", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let reads = 0;
    machines(async (env) => {
      if (env === "local" && reads++ === 0) {
        await gate;
        return report("local", "Mine", "stale");
      }
      return report(env, env, "fresh");
    });
    transport.mockResolvedValue(report("local", "Mine", "fresh"));
    const { useSyncStore } = await load();
    const loading = useSyncStore.getState().loadOverview();
    // A change is asked for while the first read is still on its way.
    const sending = useSyncStore.getState().send({ kind: "apply", key: "k" });
    release();
    await Promise.all([loading, sending]);
    const revisions = useSyncStore
      .getState()
      .overview?.map((m) => m.report.revision);
    expect(revisions).toBeDefined();
    expect(revisions).not.toContain("stale");
  });
});

describe("the queue", () => {
  it("keeps going when a listener throws", async () => {
    transport.mockResolvedValue(report("local", "Mine"));
    const { useSyncStore, onSyncChange } = await load();
    const failing = vi.fn(() => {
      throw new Error("listener broke");
    });
    const after = vi.fn();
    onSyncChange(failing);
    onSyncChange(after);
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});

    expect(await useSyncStore.getState().send({ kind: "sync" })).toBe(true);
    expect(await useSyncStore.getState().send({ kind: "sync" })).toBe(true);
    expect(failing).toHaveBeenCalledTimes(2);
    expect(after).toHaveBeenCalledTimes(2);
    quiet.mockRestore();
  });

  it("keeps going when queued work throws", async () => {
    const { useSyncStore } = await load();
    await expect(
      useSyncStore.getState().queued(async () => {
        throw new Error("boom");
      }),
    ).rejects.toThrow("boom");
    await expect(
      useSyncStore.getState().queued(async () => "next"),
    ).resolves.toBe("next");
  });
});

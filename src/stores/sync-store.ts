import { create } from "zustand";
import { combine, type MachineReport, targets } from "@/lib/all-machines";
import { ALL_TARGET, getEnvironmentTarget } from "@/lib/environment-target";
import { type SyncReport, thisMachine } from "@/lib/sync";
import { invokeOn, transport } from "@/lib/transport";

export type SyncRequest = { kind: string } & Record<string, unknown>;

/** Whether changes and states cover every machine. */
export const everywhere = () => getEnvironmentTarget() === ALL_TARGET;

type Node = { id: string; name: string };

/** `env` is "local" or the id of a registered environment. */
export type Step = { env: string; request: SyncRequest };

interface SyncState {
  /** With all environments selected, one report that speaks for every one. */
  report?: SyncReport;
  /** What each machine reported, this one first. */
  machines?: MachineReport[];
  /** The same, whichever environment is selected, for views that compare. */
  overview?: MachineReport[];
  loadOverview: () => Promise<void>;
  /** Being deleted from every machine, so nothing about them needs deciding. */
  leaving: ReadonlySet<string>;
  /** Make changes on particular machines, one after another. */
  act: (steps: Step[]) => Promise<boolean>;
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
  const ask = (env: string, request: SyncRequest) =>
    invokeOn<SyncReport>(env, "library_items", { request });

  /** Send to every machine concerned, and report what they all say. */
  const runEverywhere = async (request: SyncRequest) => {
    const failed: string[] = [];
    const nodes = await invokeOn<Node[]>("local", "list_nodes", {});
    const names = new Map(nodes.map((node) => [node.id, node.name]));
    const known = new Map(get().machines?.map((m) => [m.env, m.report]));
    const nameOf = (env: string) => {
      const report = known.get(env);
      return (report && thisMachine(report)) ?? names.get(env) ?? env;
    };
    const tell = async (env: string, what: SyncRequest) => {
      try {
        known.set(env, await ask(env, what));
      } catch (failure) {
        failed.push(`${nameOf(env)}: ${failureMessage(failure)}`);
      }
    };

    // A change needs to know who has what, so look first if nobody has yet.
    if (request.kind !== "list" && !get().machines) {
      await Promise.all(
        ["local", ...names.keys()].map((env) => tell(env, { kind: "list" })),
      );
    }
    const seen = [...known].map(([env, report]) => ({
      env,
      name: nameOf(env),
      report,
    }));
    const to =
      request.kind === "list" ? null : targets(request, get().machines ?? seen);
    if (to) {
      for (const env of names.keys()) {
        if (!known.has(env)) failed.push(`${nameOf(env)}: not reached`);
      }
    }
    if (to) {
      // This machine first: the library takes the choice from here.
      for (const env of to) await tell(env, request);
    } else {
      if (request.kind !== "list") {
        await tell("local", request);
        // Hand the change on before asking the others what they see.
        if (request.kind !== "sync") await tell("local", { kind: "sync" });
      }
      // Machines that have not removed their own copy yet do so now.
      if (request.kind === "delete") {
        for (const machine of get().machines ?? []) {
          const holds = [
            ...machine.report.items,
            ...machine.report.untracked,
          ].some((item) => (request.keys as string[]).includes(item.key));
          if (machine.env !== "local" && holds) {
            await tell(machine.env, request);
          }
        }
      }
      await Promise.all(
        ["local", ...names.keys()]
          .filter((env) => request.kind === "list" || env !== "local")
          .map((env) => tell(env, { kind: "list" })),
      );
    }
    const machines = ["local", ...names.keys()].flatMap((env) => {
      const report = known.get(env);
      return report ? [{ env, name: nameOf(env), report }] : [];
    });
    if (machines[0]?.env !== "local") throw failed.join("\n");
    return {
      machines,
      report: combine(machines),
      peers: machines[0].report.peers,
      failed: failed.join("\n"),
    };
  };

  const run = async (request: SyncRequest) => {
    const writes = request.kind !== "list";
    if (writes) set({ error: undefined });
    try {
      let report: SyncReport;
      let machines: MachineReport[] | undefined;
      let failed: string | undefined;
      let peers: SyncReport["peers"];
      if (everywhere()) {
        ({ report, machines, failed, peers } = await runEverywhere(request));
      } else {
        report = await transport<SyncReport>("library_items", { request });
        peers = report.peers;
      }
      // Only "Sync now" waits for the other machines, so only it can say how
      // that went.
      if (request.kind !== "sync") peers = get().report?.peers ?? [];
      set({
        report: { ...report, peers },
        machines,
        // Elsewhere it is read again when next needed.
        overview: machines ?? (writes ? undefined : get().overview),
        error: failed || undefined,
      });
      if (writes) for (const listener of changed) listener();
      return !failed;
    } catch (failure) {
      set({ error: failureMessage(failure) });
      return false;
    }
  };
  const loadOverview = async () => {
    try {
      const nodes = await invokeOn<Node[]>("local", "list_nodes", {});
      const asked = [{ id: "local", name: "" }, ...nodes];
      const found = await Promise.all(
        asked.map(async ({ id, name }) => {
          try {
            const report = await ask(id, { kind: "list" });
            return { env: id, name: thisMachine(report) ?? name, report };
          } catch {
            return undefined;
          }
        }),
      );
      set({ overview: found.filter((machine) => !!machine) });
    } catch {
      // The desktop app has no other environments to compare with.
      set({ overview: [] });
    }
  };

  const runSteps = async (steps: Step[]) => {
    const failed: string[] = [];
    for (const [index, { env, request }] of steps.entries()) {
      try {
        // Each machine has to receive the step before it.
        if (index > 0) await ask("local", { kind: "sync" });
        await ask(env, request);
      } catch (failure) {
        const machine = get().overview?.find((m) => m.env === env);
        failed.push(`${machine?.name ?? env}: ${failureMessage(failure)}`);
        break;
      }
    }
    try {
      await ask("local", { kind: "sync" });
    } catch {
      // The background pass will pass it on.
    }
    set({ overview: undefined });
    await run({ kind: "list" });
    for (const listener of changed) listener();
    if (failed.length) set({ error: failed.join("\n") });
    return !failed.length;
  };

  // The library takes one request at a time, so they are sent in turn.
  const send = (request: SyncRequest) => {
    const result = queue.then(() => run(request));
    queue = result;
    return result;
  };
  return {
    showBuiltin: false,
    leaving: new Set(),
    setShowBuiltin: (showBuiltin) => set({ showBuiltin }),
    load: async () => {
      await send({ kind: "list" });
    },
    send,
    loadOverview,
    act: (steps) => {
      set({ error: undefined });
      const result = queue.then(() => runSteps(steps));
      queue = result;
      return result;
    },
  };
});

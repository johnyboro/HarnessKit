import { create } from "zustand";
import { combine, type MachineReport, targets } from "@/lib/all-machines";
import { ALL_TARGET, getEnvironmentTarget } from "@/lib/environment-target";
import i18n from "@/lib/i18n";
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
  /** Read every machine; reads already on their way are shared. */
  loadOverview: () => Promise<void>;
  /** Run something that talks to the library in its turn, after the requests
   *  already waiting, so two never overlap. */
  queued: <T>(work: () => Promise<T>) => Promise<T>;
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

/** Counts every request put in line (see `enqueue`), so a read that started earlier can tell its
 *  answer is already out of date. */
let epoch = 0;
/** What the last message in `error` came from: a read heals itself, a write
 *  stays until the next write. */
let errorFrom: "read" | "write" | undefined;
/** Reads in a row that failed, to wait longer between polls. */
let failedReads = 0;

const POLL_MS = 60_000;
const MAX_BACKOFF = 4;

/** How long to wait before reading again: longer while reads keep failing. */
export function pollDelay() {
  return POLL_MS * 2 ** Math.min(failedReads, MAX_BACKOFF);
}

/** Run `listener` after something here may have changed files. */
export function onSyncChange(listener: () => void) {
  changed.push(listener);
}

/** Tell everyone who asked; one that throws must not keep the others, or the
 *  requests waiting behind this one, from running. */
function notifyChanged() {
  for (const listener of changed) {
    try {
      listener();
    } catch (failure) {
      console.error("sync change listener failed", failure);
    }
  }
}

/** The library takes one request at a time, so they are run in turn. */
function enqueue<T>(work: () => Promise<T>, changes = true): Promise<T> {
  if (changes) epoch++;
  const result = queue.then(work);
  // A failure belongs to whoever asked; the next in line still runs.
  queue = result.then(
    () => undefined,
    () => undefined,
  );
  return result;
}

export const useSyncStore = create<SyncState>((set, get) => {
  const ask = (env: string, request: SyncRequest) =>
    invokeOn<SyncReport>(env, "library_items", { request });
  const fail = (message: string | undefined, from: "read" | "write") => {
    errorFrom = message ? from : undefined;
    set({ error: message });
  };

  /** Send to every machine concerned, and report what they all say. */
  const runEverywhere = async (request: SyncRequest) => {
    const failures: { name: string; reason: string }[] = [];
    const applied = new Set<string>();
    const nodes = await invokeOn<Node[]>("local", "list_nodes", {});
    const names = new Map(nodes.map((node) => [node.id, node.name]));
    const everyone = ["local", ...names.keys()];
    const known = new Map(get().machines?.map((m) => [m.env, m.report]));
    const nameOf = (env: string) => {
      const report = known.get(env);
      return (report && thisMachine(report)) ?? names.get(env) ?? env;
    };
    const tell = async (env: string, what: SyncRequest) => {
      const name = nameOf(env);
      try {
        const outgoing =
          what.kind === "set_default_mode" ? { ...what, bulk: true } : what;
        known.set(env, await ask(env, outgoing));
        if (what === request) applied.add(name);
      } catch (failure) {
        // What it said before is not what it holds now.
        if (what.kind === "list") known.delete(env);
        failures.push({ name, reason: failureMessage(failure) });
      }
    };
    const listAll = (except?: string) =>
      Promise.all(
        everyone
          .filter((env) => env !== except)
          .map((env) => tell(env, { kind: "list" })),
      );

    // A change needs to know who has what, so look first if nobody has yet.
    if (request.kind !== "list" && !get().machines) {
      await listAll();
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
        if (!known.has(env)) {
          failures.push({
            name: nameOf(env),
            reason: i18n.t("environments:errors.notReached"),
          });
        }
      }
      // This machine first: the library takes the choice from here.
      for (const env of to) await tell(env, request);
      // What each machine holds now, not what it held before.
      await listAll();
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
          if (
            machine.env !== "local" &&
            machine.report.default_mode !== "untracked" &&
            holds
          ) {
            await tell(machine.env, request);
          }
        }
      }
      await listAll(request.kind === "list" ? undefined : "local");
    }
    const machines = everyone.flatMap((env) => {
      const report = known.get(env);
      return report ? [{ env, name: nameOf(env), report }] : [];
    });
    const lines = failures.map((f) => `${f.name}: ${f.reason}`);
    if (to && applied.size && failures.length) {
      lines.unshift(
        i18n.t("environments:errors.appliedAndFailed", {
          ok: [...applied].join(", "),
          failed: [...new Set(failures.map((f) => f.name))].join(", "),
        }),
      );
    }
    if (machines[0]?.env !== "local") throw lines.join("\n");
    return {
      machines,
      report: combine(machines),
      peers: machines[0].report.peers,
      failed: lines.join("\n"),
    };
  };

  const run = async (request: SyncRequest) => {
    const writes = request.kind !== "list";
    if (writes) fail(undefined, "write");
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
      });
      // A read says nothing new about an earlier failure, unless the failure
      // came from a read that now works.
      if (failed) fail(failed, writes ? "write" : "read");
      else if (writes || errorFrom === "read") fail(undefined, "write");
      if (!writes) failedReads = failed ? failedReads + 1 : 0;
      if (writes) notifyChanged();
      return !failed;
    } catch (failure) {
      fail(failureMessage(failure), writes ? "write" : "read");
      if (!writes) failedReads++;
      return false;
    }
  };

  /** What each machine reports; one that cannot be asked is left out. */
  const readOverview = async () => {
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
      return found.filter((machine) => !!machine);
    } catch {
      // The desktop app has no other environments to compare with.
      return [];
    }
  };

  let loading: Promise<void> | undefined;
  const loadOverview = () => {
    loading ??= (async () => {
      try {
        // A change asked for meanwhile makes the answer old: ask again behind it.
        for (let done = false; !done; ) {
          // Taken now: whatever is asked for after this is behind this read in
          // line, and makes what it finds old.
          const asked = epoch;
          done = await enqueue(async () => {
            const found = await readOverview();
            if (asked !== epoch) return false;
            set({ overview: found });
            return true;
          }, false);
        }
      } finally {
        loading = undefined;
      }
    })();
    return loading;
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
    notifyChanged();
    if (failed.length) fail(failed.join("\n"), "write");
    return !failed.length;
  };

  const send = (request: SyncRequest) => enqueue(() => run(request));
  return {
    showBuiltin: false,
    leaving: new Set(),
    setShowBuiltin: (showBuiltin) => set({ showBuiltin }),
    load: async () => {
      await send({ kind: "list" });
      // Elsewhere the overview is the same read, so it is kept fresh too.
      if (!everywhere() && get().overview) await loadOverview();
    },
    send,
    loadOverview,
    queued: (work) => enqueue(work),
    act: (steps) => {
      fail(undefined, "write");
      return enqueue(() => runSteps(steps));
    },
  };
});

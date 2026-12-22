/**
 * "All environments" for sync settings: one report that speaks for every
 * machine, and which machines a change has to be sent to.
 */
import type { Access, AgentRules, Mode, SyncReport, Where } from "./sync";
import { thisMachine } from "./sync";

export type MachineReport = {
  /** "local" or the id of a registered environment. */
  env: string;
  name: string;
  report: SyncReport;
};

/** Most urgent first. Anything not listed means there is nothing to do. */
const URGENCY = [
  "error",
  "conflict",
  "deleted_elsewhere",
  "needs_trust",
  "needs_review",
  "merge_ready",
  "changed_here",
  "local_change",
  "not_sent",
  "removed_here",
  "ready_to_apply",
  "update_available",
  "new_from_library",
  "missing_document",
  "current",
];
/** The machine takes no part, so it says nothing about the others. */
const ABSENT = new Set([
  "not_here",
  "no_agent",
  "missing_root",
  "not_installed",
  "untracked",
  "off",
  "local",
  "new",
]);
const SYNCED = new Set(["applied", "published", "merged"]);

const rank = (status: string) => {
  const at = URGENCY.indexOf(SYNCED.has(status) ? "current" : status);
  if (at >= 0) return at;
  return ABSENT.has(status) ? URGENCY.length + 1 : URGENCY.length;
};

type Held<T> = { name: string; value: T };

/** Entries with the same key from every machine, in first-seen order. */
function byKey<T>(
  reports: MachineReport[],
  list: (report: SyncReport) => T[],
  key: (entry: T) => string,
): Held<T>[][] {
  const found = new Map<string, Held<T>[]>();
  for (const { name, report } of reports) {
    for (const value of list(report)) {
      const held = found.get(key(value)) ?? [];
      held.push({ name, value });
      found.set(key(value), held);
    }
  }
  return [...found.values()];
}

const common = <T>(values: T[]): T | "mixed" =>
  values.every((value) => value === values[0]) ? values[0] : "mixed";

function status(
  held: Held<{ status: string }>[],
  machines: number,
): { status: string; where: Where } {
  const worst = held.reduce((a, b) =>
    rank(b.value.status) < rank(a.value.status) ? b : a,
  ).value.status;
  const names = held
    .filter((entry) => rank(entry.value.status) === rank(worst))
    .map((entry) => entry.name);
  return {
    status: worst,
    where: { names, all: machines > 1 && names.length === machines },
  };
}

function rules(held: Held<Record<string, Access>>[]) {
  const names = new Set(held.flatMap((entry) => Object.keys(entry.value)));
  return Object.fromEntries(
    [...names].map((name) => [
      name,
      common(held.map((entry) => entry.value[name])) as Access,
    ]),
  );
}

/** `reports` starts with this machine, whose files are the ones shown. */
export function combine(reports: MachineReport[]): SyncReport {
  const local = reports[0].report;
  const count = reports.length;
  const items = byKey(
    reports,
    (r) => r.items,
    (item) => item.key,
  ).map((held) => ({
    ...held[0].value,
    ...status(held, count),
    mode: common<Mode | "mixed">(held.map((e) => e.value.mode)),
    installed: held.some((e) => e.value.installed),
  }));
  const tracked = new Set(items.map((item) => item.key));
  return {
    ...local,
    default_share: reports.every(
      ({ report }) =>
        JSON.stringify(report.default_share ?? { kind: "local" }) ===
        JSON.stringify(local.default_share ?? { kind: "local" }),
    )
      ? (local.default_share ?? { kind: "local" })
      : "mixed",
    default_mode: common<Mode | "mixed">(
      reports.map((r) => r.report.default_mode),
    ),
    remote:
      local.remote ??
      reports.find((r) => r.report.remote)?.report.remote ??
      null,
    remote_missing: reports.some((r) => r.report.remote)
      ? reports.filter((r) => !r.report.remote).map((r) => r.name)
      : [],
    items,
    untracked: byKey(
      reports,
      (r) => r.untracked,
      (item) => item.key,
    )
      .map((held) => held[0].value)
      .filter((item) => !tracked.has(item.key)),
    setups: byKey(
      reports,
      (r) => r.setups,
      (setup) => setup.id,
    ).map((held) => ({
      ...held[0].value,
      present: held.some((e) => e.value.present),
      mode: common<Mode | "mixed">(held.map((e) => e.value.mode)),
    })),
    files: byKey(
      reports,
      (r) => r.files,
      (file) => file.key,
    ).map((held) => ({
      ...held[0].value,
      ...status(held, count),
      // Only this machine's path can be opened from here.
      absolute:
        local.files.find((f) => f.key === held[0].value.key)?.absolute ?? null,
      own_mode: common(held.map((e) => e.value.own_mode)),
      mode: common<Mode | "mixed">(held.map((e) => e.value.mode)),
      error: held
        .filter((e) => e.value.error)
        .map((e) => `${e.name}: ${e.value.error}`)
        .join("\n"),
    })),
    agents: byKey(
      reports,
      (r) => r.agents,
      (agent) => agent.key,
    ).map(
      (held): AgentRules => ({
        ...held[0].value,
        skills: rules(
          held.map((e) => ({ name: e.name, value: e.value.skills })),
        ),
        mcp: rules(held.map((e) => ({ name: e.name, value: e.value.mcp }))),
      }),
    ),
    backups: reports
      .flatMap(({ env, name, report }) =>
        (report.backups ?? []).map((b) => ({ ...b, env, machine: name })),
      )
      .sort((a, b) => b.created.localeCompare(a.created)),
    builtin_plugins: [
      ...new Set(reports.flatMap((r) => r.report.builtin_plugins)),
    ],
    profile_extensions: byKey(
      reports,
      (r) => r.profile_extensions,
      (e) => `${e.kind}/${e.setup}/${e.name}`,
    ).map((held) => ({
      ...held[0].value,
      enabled: common(held.map((e) => e.value.enabled)),
    })),
  };
}

/** Settings each machine keeps for itself, so each has to be told. */
const PER_MACHINE = new Set([
  "set_setup_mode",
  "set_file_mode",
  "set_mode",
  "set_default_mode",
  "set_default_share",
  "set_remote",
  "set_profile_extension",
  "set_access",
  "apply",
  "publish",
]);

const APPLIES = new Set([
  "new_from_library",
  "removed_here",
  "update_available",
  "changed_here",
  "conflict",
]);

/** The environments a change goes to; null when the shared library holds it,
 *  and telling this machine is enough. */
export function targets(
  request: { kind: string } & Record<string, unknown>,
  reports: MachineReport[],
): string[] | null {
  if (!PER_MACHINE.has(request.kind)) return null;
  const { kind, key, setup, path } = request;
  const wanted = reports.filter(({ report }) => {
    // A paused machine must be resumed individually.
    if (
      report.default_mode === "untracked" &&
      !["set_remote", "set_access", "set_profile_extension"].includes(kind)
    )
      return false;
    switch (kind) {
      case "set_file_mode":
        return report.files.some((f) => f.setup === setup && f.path === path);
      case "set_access":
        return report.agents.some((a) => a.setup === setup && a.path === path);
      case "set_mode":
        return report.items.some((item) => item.key === key);
      case "apply":
        return report.items.some(
          (item) => item.key === key && APPLIES.has(item.status),
        );
      case "publish":
        return report.items.some(
          (item) =>
            item.key === key &&
            (item.status === "changed_here" || item.status === "conflict"),
        );
      case "set_profile_extension":
        return report.profile_extensions.some(
          (e) =>
            e.setup === setup &&
            e.kind === request.target &&
            e.name === request.name,
        );
      default:
        return true;
    }
  });
  return wanted.map((machine) => machine.env);
}

export const machineName = (report: SyncReport, fallback: string) =>
  thisMachine(report) ?? fallback;

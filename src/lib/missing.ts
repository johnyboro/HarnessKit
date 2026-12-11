/** Skills and MCP servers a setup expects that a machine does not have. */
import type { MachineReport } from "./all-machines";
import type { SyncReport } from "./sync";

export type Fix =
  /** The library has it. */
  | { type: "install" }
  /** Another machine has the skill, which can go through the library. */
  | { type: "share"; from: string; fromName: string }
  /** Another app on the same machine has the MCP server. */
  | { type: "copy"; agent: string }
  /** Only another machine has the MCP server. */
  | { type: "elsewhere"; fromName: string }
  | { type: "find" };

export type Missing = {
  env: string;
  machine: string;
  kind: "skill" | "mcp";
  name: string;
  key: string;
  fix: Fix;
};

type Kind = "skill" | "mcp";

/** Names this machine has for a setup. */
function has(report: SyncReport, setup: string, kind: Kind): Set<string> {
  const agents = kind === "skill" ? [setup, "shared"] : [setup];
  const found = [
    ...report.items.filter((item) =>
      kind === "skill" ? item.installed : item.status === "current",
    ),
    ...report.untracked.filter(
      (item) => !(item.kind === "skill" && item.builtin),
    ),
  ].filter((item) => item.kind === kind && agents.includes(item.agent));
  const names = new Set(found.map((item) => item.name));
  for (const entry of report.profile_extensions) {
    if (entry.setup === setup && entry.kind === kind) names.add(entry.name);
  }
  return names;
}

/** Whether the setup reaches this machine from others. */
function receives(report: SyncReport, setup: string): boolean {
  const share = report.setups.find((entry) => entry.id === setup)?.share;
  if (!share || share.kind === "local") return false;
  return (
    share.kind === "all" || !!share.machines?.includes(report.machine ?? "")
  );
}

export function missing(machines: MachineReport[], setup: string): Missing[] {
  const sharing = machines.filter((m) => receives(m.report, setup));
  const found: Missing[] = [];
  for (const { env, name: machine, report } of machines) {
    if (!report.setups.find((entry) => entry.id === setup)?.present) continue;
    for (const kind of ["skill", "mcp"] as Kind[]) {
      const here = has(report, setup, kind);
      const wanted = new Set<string>();
      if (receives(report, setup)) {
        // What the library holds for the setup.
        for (const item of report.items) {
          if (
            item.kind === kind &&
            item.agent === setup &&
            ["new_from_library", "removed_here", "not_installed"].includes(
              item.status,
            )
          ) {
            wanted.add(item.name);
          }
        }
        // Server definitions stay on their machine, so compare directly.
        if (kind === "mcp") {
          for (const other of sharing) {
            for (const name of has(other.report, setup, kind)) wanted.add(name);
          }
        }
      }
      // What an agent file on this machine is explicitly allowed to use.
      for (const agent of report.agents) {
        if (agent.setup !== setup) continue;
        const rules = kind === "skill" ? agent.skills : agent.mcp;
        for (const [name, access] of Object.entries(rules)) {
          if (access === "allow" && !name.includes("*")) wanted.add(name);
        }
      }
      for (const name of wanted) {
        if (here.has(name)) continue;
        const key = `${kind}/${setup}/${name}`;
        found.push({
          env,
          machine,
          kind,
          name,
          key,
          fix: fixFor(machines, env, report, setup, kind, name),
        });
      }
    }
  }
  return found;
}

function fixFor(
  machines: MachineReport[],
  env: string,
  report: SyncReport,
  setup: string,
  kind: Kind,
  name: string,
): Fix {
  const holder = machines.find(
    (m) => m.env !== env && has(m.report, setup, kind).has(name),
  );
  if (kind === "skill") {
    const key = `skill/${setup}/${name}`;
    if (report.items.some((item) => item.key === key)) {
      return { type: "install" };
    }
    return holder
      ? { type: "share", from: holder.env, fromName: holder.name }
      : { type: "find" };
  }
  const other = [...report.items, ...report.untracked].find(
    (item) =>
      item.kind === "mcp" &&
      item.name === name &&
      item.agent !== setup &&
      (!("installed" in item) || item.status === "current"),
  );
  // A named profile is not a target the copy can write to.
  if (other && !setup.includes("@")) {
    return { type: "copy", agent: other.agent };
  }
  return holder
    ? { type: "elsewhere", fromName: holder.name }
    : { type: "find" };
}

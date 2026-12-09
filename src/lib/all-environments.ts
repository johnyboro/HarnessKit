import type { AgentInfo, DashboardStats, Extension } from "./types";

export interface EnvironmentResult<T> {
  id: string;
  name: string;
  /** undefined when that environment could not be reached */
  value?: T;
  error?: string;
}

/** How an item looks on each environment that was asked. */
export interface EnvironmentPresence {
  id: string;
  name: string;
  present: boolean;
  enabled: boolean;
}

const MERGEABLE = new Set([
  "list_extensions",
  "list_agents",
  "get_dashboard_stats",
]);

export function isMergeable(command: string): boolean {
  return MERGEABLE.has(command);
}

function scopeKey(e: Extension): string {
  return e.scope.type === "global" ? "global" : e.scope.path;
}

function mergeExtensions(
  results: EnvironmentResult<Extension[]>[],
): Extension[] {
  const reachable = results.filter((r) => r.value);
  const merged = new Map<string, Extension>();
  const presence = new Map<string, Map<string, EnvironmentPresence>>();
  for (const result of reachable) {
    for (const ext of result.value ?? []) {
      const key = `${ext.kind}\u0000${ext.name}\u0000${scopeKey(ext)}`;
      const base = merged.get(key);
      if (!base) {
        merged.set(key, { ...ext, agents: [...ext.agents] });
      } else {
        base.agents = Array.from(new Set([...base.agents, ...ext.agents]));
        base.enabled = base.enabled || ext.enabled;
        if (ext.trust_score != null)
          base.trust_score =
            base.trust_score == null
              ? ext.trust_score
              : Math.min(base.trust_score, ext.trust_score);
      }
      const per = presence.get(key) ?? new Map();
      const previous = per.get(result.id);
      per.set(result.id, {
        id: result.id,
        name: result.name,
        present: true,
        // Several rows can share a key on one node (e.g. per agent): it is
        // enabled there if any of them is.
        enabled: Boolean(previous?.enabled) || ext.enabled,
      });
      presence.set(key, per);
    }
  }
  return Array.from(merged, ([key, ext]) => {
    const per = presence.get(key) ?? new Map();
    return {
      ...ext,
      environments: reachable.map(
        (r) =>
          per.get(r.id) ?? {
            id: r.id,
            name: r.name,
            present: false,
            enabled: false,
          },
      ),
    };
  });
}

function mergeAgents(results: EnvironmentResult<AgentInfo[]>[]): AgentInfo[] {
  const merged = new Map<string, AgentInfo>();
  for (const result of results) {
    for (const agent of result.value ?? []) {
      const base = merged.get(agent.name);
      if (!base) merged.set(agent.name, { ...agent });
      else {
        base.detected = base.detected || agent.detected;
        base.enabled = base.enabled || agent.enabled;
        base.extension_count += agent.extension_count;
      }
    }
  }
  return Array.from(merged.values());
}

function mergeStats(results: EnvironmentResult<DashboardStats>[]) {
  const total: Record<string, number> = {};
  for (const result of results) {
    for (const [key, value] of Object.entries(result.value ?? {})) {
      if (typeof value === "number") total[key] = (total[key] ?? 0) + value;
    }
  }
  return total as unknown as DashboardStats;
}

export function mergeResults(
  command: string,
  results: EnvironmentResult<unknown>[],
): unknown {
  switch (command) {
    case "list_extensions":
      return mergeExtensions(results as EnvironmentResult<Extension[]>[]);
    case "list_agents":
      return mergeAgents(results as EnvironmentResult<AgentInfo[]>[]);
    case "get_dashboard_stats":
      return mergeStats(results as EnvironmentResult<DashboardStats>[]);
    default:
      throw new Error(`Cannot merge ${command}`);
  }
}

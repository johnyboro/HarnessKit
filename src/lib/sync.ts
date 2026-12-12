/** What `library_items` reports. Mirrors `ItemsResponse` in hk-core. */
export type Mode = "untracked" | "subscribe" | "manual" | "automatic";
/** The modes a person picks between; "untracked" only remains in old settings. */
export const MODES: Mode[] = ["automatic", "manual", "subscribe"];

/** Settings that differ between machines, when all of them are shown. */
export type ModeShown = Mode | "mixed";

/** Which machines a combined status speaks for. */
export type Where = { names: string[]; all: boolean };

export type Share = {
  kind: "local" | "all" | "selected";
  machines?: string[];
};

export type Setup = {
  id: string;
  harness: string;
  profile: string | null;
  present: boolean;
  share: Share;
  mode: ModeShown;
};

export type SyncFile = {
  key: string;
  setup: string;
  path: string;
  absolute: string | null;
  size: number;
  own_share: boolean;
  share: Share;
  own_mode: ModeShown | null;
  mode: ModeShown;
  status: string;
  where?: Where;
  error?: string;
  library_profile: string | null;
  root: string;
  native_profile: string | null;
};

export type Builtin = "unchanged" | "edited";

export type SyncItem = {
  key: string;
  kind: "skill" | "mcp";
  agent: string;
  name: string;
  mode: ModeShown;
  status: string;
  where?: Where;
  installed: boolean;
  enabled: boolean;
  shared_enabled: boolean;
  local_override: boolean;
  builtin?: Builtin;
  error?: string;
};

export type Candidate = {
  key: string;
  kind: "skill" | "mcp";
  agent: string;
  name: string;
  status: "new" | "deleted_elsewhere";
  enabled?: boolean;
  builtin?: Builtin;
  error?: string;
};

export type Access = "allow" | "ask" | "deny";

export type AgentRules = {
  key: string;
  setup: string;
  path: string;
  name: string;
  description: string;
  mode: string;
  skills: Record<string, Access>;
  mcp: Record<string, Access>;
};

/** A skill or plugin of a named Hermes profile. */
export type ProfileExtension = {
  setup: string;
  kind: "skill" | "plugin";
  name: string;
  enabled: boolean | "mixed";
  builtin: boolean;
};

/** A skill kept from before it was removed or replaced. */
export type Backup = {
  id: string;
  key: string;
  agent: string;
  name: string;
  created: string;
  /** With all environments selected, where the copy is. */
  env?: string;
  machine?: string;
};

export type SyncReport = {
  items: SyncItem[];
  untracked: Candidate[];
  default_mode: ModeShown;
  remote: string | null;
  /** Machines without the remote copy that others have. */
  remote_missing?: string[];
  revision: string;
  machine: string | null;
  machines: { id: string; name: string }[];
  setups: Setup[];
  files: SyncFile[];
  agents: AgentRules[];
  builtin_plugins: string[];
  profile_extensions: ProfileExtension[];
  backups?: Backup[];
  peers: { name: string; error?: string }[];
};

/** The name of the machine the report is about. */
export const thisMachine = (report: SyncReport | undefined) =>
  report?.machines.find((machine) => machine.id === report.machine)?.name;

const ITEM_ATTENTION = [
  "new_from_library",
  "update_available",
  "changed_here",
  "conflict",
  "removed_here",
  "error",
];
const FILE_ATTENTION = [
  "ready_to_apply",
  "needs_trust",
  "needs_review",
  "merge_ready",
  "conflict",
  "error",
];

export function itemNeedsAttention(item: SyncItem | Candidate): boolean {
  if (item.status === "new") return !!item.error;
  if (item.status === "deleted_elsewhere") return true;
  return ITEM_ATTENTION.includes(item.status);
}

export function fileNeedsAttention(file: SyncFile): boolean {
  // A change made here only waits for someone when this file asks first.
  if (file.status === "local_change" || file.status === "not_sent") {
    return file.mode === "manual";
  }
  return FILE_ATTENTION.includes(file.status);
}

export const isAgentFile = (path: string) =>
  path.startsWith("agents/") || path.startsWith("agent/");

/** The setups that skills and MCP servers can follow. */
export function setupName(id: string): string {
  const [harness, profile] = id.split("@");
  const base =
    {
      claude: "Claude Code",
      codex: "Codex",
      opencode: "OpenCode",
      hermes: "Hermes",
      antigravity: "Antigravity",
    }[harness] ?? harness;
  return profile ? `${base} · ${profile}` : base;
}

/** Keys that can stand for one extension shown by these agents. */
export function itemKeys(
  kind: string,
  name: string,
  agents: string[],
): string[] {
  if (kind !== "skill" && kind !== "mcp" && kind !== "plugin") return [];
  const keys = agents.map((agent) => `${kind}/${agent}/${name}`);
  return kind === "skill" ? [...keys, `skill/shared/${name}`] : keys;
}

/** Came with the app and was never edited. */
export function isUntouchedBuiltin(
  report: SyncReport | undefined,
  keys: string[],
): boolean {
  if (!report) return false;
  if (report.builtin_plugins.some((key) => keys.includes(key))) return true;
  const found = [...report.items, ...report.untracked].filter((item) =>
    keys.includes(item.key),
  );
  return (
    found.length > 0 && found.every((item) => item.builtin === "unchanged")
  );
}

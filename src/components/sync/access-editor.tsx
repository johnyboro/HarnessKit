import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "@/components/ui/dropdown";
import { useSaving } from "@/hooks/use-saving";
import type { Access, AgentRules, SyncReport } from "@/lib/sync";
import { useSyncStore } from "@/stores/sync-store";

/** Names of the skills or MCP servers an agent of this setup can be given. */
function available(
  report: SyncReport,
  setup: string,
  kind: "skill" | "mcp",
  rules: Record<string, Access>,
): string[] {
  const names = new Set(
    [...report.items, ...report.untracked]
      .filter(
        (item) =>
          item.kind === kind &&
          (item.agent === setup || item.agent === "shared") &&
          (!("installed" in item) || item.installed),
      )
      .map((item) => item.name),
  );
  for (const name of Object.keys(rules)) if (name !== "*") names.add(name);
  return [...names].sort();
}

function AccessControl({
  label,
  codex,
  value,
  fallback,
  onChange,
}: {
  label: string;
  /** Codex can only switch a skill off. */
  codex: boolean;
  value: string;
  fallback: Access;
  onChange: (access: string) => Promise<unknown>;
}) {
  const { t } = useTranslation("environments");
  const [saving, track] = useSaving<string>();
  const shown = saving ? saving.value : value;
  const change = (access: string) => track(access, onChange(access));
  if (codex) {
    return (
      <span className="flex items-center gap-1.5">
        {saving && (
          <Loader2 size={12} aria-hidden="true" className="animate-spin" />
        )}
        <input
          type="checkbox"
          className="accent-primary"
          aria-label={label}
          disabled={!!saving}
          checked={shown !== "deny"}
          onChange={(event) => change(event.target.checked ? "" : "deny")}
        />
      </span>
    );
  }
  return (
    <Dropdown
      label={label}
      value={shown}
      saving={!!saving}
      options={[
        {
          value: "",
          label: t("share.access.default", {
            value: t(`share.access.${fallback}`),
          }),
        },
        ...(["allow", "ask", "deny"] as const).map((access) => ({
          value: access,
          label: t(`share.access.${access}`),
        })),
      ]}
      onChange={change}
    />
  );
}

/** What one agent may use, written to the agent's own file. */
export function AccessEditor({
  agent,
  report,
}: {
  agent: AgentRules;
  report: SyncReport;
}) {
  const { t } = useTranslation("environments");
  const send = useSyncStore((s) => s.send);
  const codex = agent.setup === "codex";
  const set = (target: "skill" | "mcp", name: string, access: string) =>
    send({
      kind: "set_access",
      setup: agent.setup,
      path: agent.path,
      target,
      name,
      access: access || null,
    });

  const list = (target: "skill" | "mcp") => {
    const rules = target === "skill" ? agent.skills : agent.mcp;
    const names = available(report, agent.setup, target, rules);
    return (
      <div>
        <p className="mb-1 text-xs font-medium">
          {t(`share.access.${target}`)}
        </p>
        {names.length === 0 ? (
          <p className="text-xs text-muted-foreground">
            {t("share.access.none")}
          </p>
        ) : (
          <ul className="max-h-56 space-y-0.5 overflow-y-auto">
            {names.map((name) => (
              <li
                key={name}
                className="flex items-center justify-between gap-3 py-0.5 text-xs"
              >
                <span className="min-w-0 truncate">{name}</span>
                <AccessControl
                  label={t("share.access.for", { name })}
                  codex={codex}
                  value={rules[name] ?? ""}
                  fallback={rules["*"] ?? "allow"}
                  onChange={(access) => set(target, name, access)}
                />
              </li>
            ))}
          </ul>
        )}
      </div>
    );
  };

  return (
    <div className="grid gap-4 sm:grid-cols-2">
      {list("skill")}
      {codex ? (
        <div>
          <p className="mb-1 text-xs font-medium">{t("share.access.mcp")}</p>
          <p className="text-xs text-muted-foreground">
            {t("share.access.inherited")}
          </p>
        </div>
      ) : (
        list("mcp")
      )}
    </div>
  );
}

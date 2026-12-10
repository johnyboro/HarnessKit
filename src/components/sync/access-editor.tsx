import { useTranslation } from "react-i18next";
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

/** What one agent may use, written to the agent's own file. */
export function AccessEditor({
  agent,
  report,
}: {
  agent: AgentRules;
  report: SyncReport;
}) {
  const { t } = useTranslation("environments");
  const busy = useSyncStore((s) => s.busy);
  const send = useSyncStore((s) => s.send);
  const codex = agent.setup === "codex";
  const set = (target: "skill" | "mcp", name: string, access: string) =>
    void send({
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
          <ul className="max-h-56 overflow-y-auto">
            {names.map((name) => (
              <li
                key={name}
                className="flex items-center justify-between gap-3 py-0.5 text-xs"
              >
                <span className="min-w-0 truncate">{name}</span>
                {codex ? (
                  <input
                    type="checkbox"
                    aria-label={t("share.access.for", { name })}
                    disabled={busy}
                    checked={rules[name] !== "deny"}
                    onChange={(event) =>
                      set(target, name, event.target.checked ? "" : "deny")
                    }
                  />
                ) : (
                  <select
                    className="rounded border border-border bg-background px-1 py-0.5 text-xs"
                    aria-label={t("share.access.for", { name })}
                    disabled={busy}
                    value={rules[name] ?? ""}
                    onChange={(event) => set(target, name, event.target.value)}
                  >
                    <option value="">
                      {t("share.access.default", {
                        value: t(`share.access.${rules["*"] ?? "allow"}`),
                      })}
                    </option>
                    {(["allow", "ask", "deny"] as const).map((access) => (
                      <option key={access} value={access}>
                        {t(`share.access.${access}`)}
                      </option>
                    ))}
                  </select>
                )}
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

import { RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  type AgentRules,
  isUntouchedBuiltin,
  itemKeys,
  itemNeedsAttention,
  setupName,
} from "@/lib/sync";
import type { GroupedExtension } from "@/lib/types";
import { useSyncStore } from "@/stores/sync-store";
import { ItemSync } from "./item-sync";
import { ItemMachines } from "./machine-table";

function useItems(group: GroupedExtension) {
  const report = useSyncStore((s) => s.report);
  // The library only covers global skills and MCP servers.
  const keys =
    group.scope.type === "global"
      ? itemKeys(group.kind, group.name, group.agents)
      : [];
  const found = report
    ? [...report.items, ...report.untracked].filter((item) =>
        keys.includes(item.key),
      )
    : [];
  return { report, keys, found };
}

/** A small sign beside a name: synced, waiting for you, or built in. */
export function SyncMark({ group }: { group: GroupedExtension }) {
  const { t } = useTranslation("environments");
  const { report, keys, found } = useItems(group);
  if (found.some(itemNeedsAttention)) {
    return (
      <span
        role="img"
        className="inline-block h-2 w-2 shrink-0 rounded-full bg-amber-500"
        aria-label={t("share.attention")}
        title={t("share.attention")}
      />
    );
  }
  if (isUntouchedBuiltin(report, keys)) {
    return (
      <span className="shrink-0 rounded-full bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">
        {t("share.builtin.unchanged")}
      </span>
    );
  }
  if (found.some((item) => "mode" in item)) {
    return (
      <span role="img" aria-label={t("share.synced")} title={t("share.synced")}>
        <RefreshCw size={11} className="shrink-0 text-muted-foreground/60" />
      </span>
    );
  }
  return null;
}

const blocks = (agent: AgentRules, kind: string, name: string) => {
  const rules = kind === "skill" ? agent.skills : agent.mcp;
  return (rules[name] ?? rules["*"]) === "deny";
};

/** The sync section of an extension's details. */
export function ExtensionSync({ group }: { group: GroupedExtension }) {
  const { t } = useTranslation("environments");
  const { report, keys, found } = useItems(group);
  const error = useSyncStore((s) => s.error);
  if (!report || keys.length === 0) return null;
  const blocked = report.agents
    .filter(
      (agent) =>
        group.agents.includes(agent.setup) &&
        blocks(agent, group.kind, group.name),
    )
    .map((agent) => agent.name);
  return (
    <div className="mt-4">
      <h4 className="mb-2 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
        {t("share.sync")}
      </h4>
      <ul className="space-y-2">
        {found.map((item) => (
          <li key={item.key} className="space-y-1">
            <p className="text-xs font-medium">
              {item.agent === "shared"
                ? t("share.sharedFolder")
                : setupName(item.agent)}
            </p>
            <ItemSync item={item} />
          </li>
        ))}
      </ul>
      <ItemMachines keys={keys} />
      {blocked.length > 0 && (
        <p className="mt-2 text-xs text-muted-foreground">
          {t("share.blockedFor", { names: blocked.join(", ") })}
        </p>
      )}
      {error && (
        <p role="alert" className="mt-1 text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

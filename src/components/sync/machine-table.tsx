import { useState } from "react";
import { useTranslation } from "react-i18next";
import { setupName } from "@/lib/sync";
import { useSyncStore } from "@/stores/sync-store";
import { button, StatusChip } from "./controls";
import { useOverview } from "./use-overview";

const heading =
  "mb-1 text-[11px] font-semibold uppercase tracking-wider text-muted-foreground";
const row = "flex flex-wrap items-center gap-2 px-3 py-1.5 text-xs";

const APPLY: Record<string, "install" | "reinstall" | "update" | "useShared"> =
  {
    new_from_library: "install",
    removed_here: "reinstall",
    update_available: "update",
    changed_here: "useShared",
    conflict: "useShared",
  };

/** A skill or MCP server, machine by machine. */
export function ItemMachines({ keys }: { keys: string[] }) {
  const { t } = useTranslation("environments");
  const machines = useOverview();
  const act = useSyncStore((s) => s.act);
  const [busy, setBusy] = useState<string>();
  const [error, setError] = useState<string>();
  if (machines.length < 2) return null;
  return (
    <div className="mt-3">
      <p className={heading}>{t("share.eachMachine")}</p>
      <ul className="divide-y divide-border/50 rounded-lg border border-border">
        {machines.map(({ env, name, report }) => {
          const found = [...report.items, ...report.untracked].filter((item) =>
            keys.includes(item.key),
          );
          return (
            <li key={env} className="px-3 py-1.5 text-xs">
              <p className="font-medium">{name}</p>
              {found.length === 0 && (
                <p className="text-muted-foreground">
                  {t("share.missingHere")}
                </p>
              )}
              {found.map((item) => {
                const here = !("installed" in item) || item.installed;
                const action = "mode" in item ? APPLY[item.status] : undefined;
                const id = `${env}:${item.key}`;
                return (
                  <div
                    key={item.key}
                    className="flex flex-wrap items-center gap-2 py-0.5"
                  >
                    <span className="text-muted-foreground">
                      {item.agent === "shared"
                        ? t("share.sharedFolder")
                        : setupName(item.agent)}
                    </span>
                    <span>
                      {!here
                        ? t("share.missingHere")
                        : item.enabled === undefined
                          ? t("share.installedState")
                          : item.enabled
                            ? t("share.enabled")
                            : t("share.disabled")}
                    </span>
                    <StatusChip status={item.status} on={name} />
                    {action && (
                      <button
                        type="button"
                        className={`${button} ml-auto`}
                        disabled={!!busy}
                        onClick={async () => {
                          setBusy(id);
                          setError(undefined);
                          try {
                            const done = await act([
                              {
                                env,
                                request: { kind: "apply", key: item.key },
                              },
                            ]);
                            if (!done) {
                              setError(useSyncStore.getState().error);
                            }
                          } finally {
                            setBusy(undefined);
                          }
                        }}
                      >
                        {busy === id ? t("share.saving") : t(`share.${action}`)}
                      </button>
                    )}
                  </div>
                );
              })}
            </li>
          );
        })}
      </ul>
      {error && (
        <p role="alert" className="mt-1 text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

/** A settings, instruction or agent file, machine by machine. */
export function FileMachines({ fileKey }: { fileKey: string }) {
  const { t } = useTranslation("environments");
  const machines = useOverview();
  if (machines.length < 2) return null;
  return (
    <div>
      <p className={heading}>{t("share.eachMachine")}</p>
      <ul className="divide-y divide-border/50 rounded-lg border border-border">
        {machines.map(({ env, name, report }) => {
          const file = report.files.find((entry) => entry.key === fileKey);
          return (
            <li key={env} className={row}>
              <span className="min-w-28 font-medium">{name}</span>
              {file ? (
                <>
                  <StatusChip status={file.status} on={name} />
                  <span className="text-muted-foreground">
                    {t(`share.mode.${file.mode}`)}
                  </span>
                </>
              ) : (
                <span className="text-muted-foreground">
                  {t("share.noFile")}
                </span>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

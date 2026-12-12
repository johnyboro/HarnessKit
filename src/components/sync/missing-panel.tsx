import { AlertTriangle } from "lucide-react";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { LOCAL_TARGET, setEnvironmentTarget } from "@/lib/environment-target";
import i18n from "@/lib/i18n";
import { type Missing, missing } from "@/lib/missing";
import { setupName } from "@/lib/sync";
import { invokeOn } from "@/lib/transport";
import type { Extension } from "@/lib/types";
import { failureMessage, useSyncStore } from "@/stores/sync-store";
import { button, primary } from "./controls";
import { useOverview } from "./use-overview";

const link = "text-primary underline underline-offset-2";

async function copyServer(entry: Missing, from: string, to: string) {
  const all = await invokeOn<Extension[]>(entry.env, "list_extensions", {});
  const server = all.find(
    (e) =>
      e.kind === "mcp" &&
      e.name === entry.name &&
      e.scope.type === "global" &&
      e.agents.includes(from),
  );
  if (!server)
    throw new Error(i18n.t("environments:errors.gone", { name: entry.name }));
  await invokeOn(entry.env, "install_to_agent", {
    extensionId: server.id,
    targetAgent: to,
    targetScope: { type: "global" },
    hermesCategory: null,
  });
}

/** Search the Marketplace with the machine that lacks it selected. */
function findFor(entry: Missing) {
  setEnvironmentTarget(entry.env === "local" ? LOCAL_TARGET : entry.env);
  window.location.hash = `#/marketplace?q=${encodeURIComponent(entry.name)}`;
  window.location.reload();
}

/** What a setup expects and a machine lacks, each with its fix. */
export function MissingPanel({ setupId }: { setupId: string }) {
  const { t } = useTranslation("environments");
  const machines = useOverview();
  const act = useSyncStore((s) => s.act);
  const reload = useSyncStore((s) => s.loadOverview);
  const [busy, setBusy] = useState<string>();
  const [error, setError] = useState<string | undefined>();
  const entries = useMemo(
    () => missing(machines, setupId),
    [machines, setupId],
  );
  if (entries.length === 0) return null;

  const run = async (id: string, work: () => Promise<unknown>) => {
    setBusy(id);
    setError(undefined);
    try {
      // `act` says it failed by answering false; the reason is in the store.
      if ((await work()) === false) {
        setError(useSyncStore.getState().error);
      }
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setBusy(undefined);
    }
  };

  const fix = (entry: Missing, id: string) => {
    const action = (label: string, work: () => Promise<unknown>) => (
      <button
        type="button"
        className={primary}
        disabled={!!busy}
        onClick={() => void run(id, work)}
      >
        {busy === id ? t("share.saving") : label}
      </button>
    );
    const apply = {
      env: entry.env,
      request: { kind: "apply", key: entry.key },
    };
    switch (entry.fix.type) {
      case "install":
        return action(t("share.missing.install"), () => act([apply]));
      case "share": {
        const { from, fromName } = entry.fix;
        return action(t("share.missing.share", { from: fromName }), () =>
          act([
            { env: from, request: { kind: "track", keys: [entry.key] } },
            apply,
          ]),
        );
      }
      case "copy": {
        const { agent } = entry.fix;
        return action(
          t("share.missing.copy", { agent: setupName(agent) }),
          async () => {
            await copyServer(entry, agent, setupId);
            await reload();
          },
        );
      }
      default:
        return (
          <span className="flex flex-wrap items-center gap-2">
            {entry.fix.type === "elsewhere" && (
              <span className="text-muted-foreground">
                {t("share.missing.onOther", {
                  from: entry.fix.fromName,
                  machine: entry.machine,
                })}
              </span>
            )}
            {entry.kind === "skill" ? (
              <button
                type="button"
                className={button}
                onClick={() => findFor(entry)}
              >
                {t("share.missing.marketplace")}
              </button>
            ) : (
              <a
                className={link}
                href={`https://smithery.ai/servers?q=${encodeURIComponent(entry.name)}`}
                target="_blank"
                rel="noreferrer"
              >
                {t("share.missing.smithery")}
              </a>
            )}
          </span>
        );
    }
  };

  return (
    <section className="space-y-2 rounded-lg border border-amber-500/40 bg-amber-500/5 p-3.5">
      <h3 className="flex items-center gap-2 text-xs font-semibold">
        <AlertTriangle
          size={14}
          aria-hidden="true"
          className="text-amber-500"
        />
        {t("share.missing.title")}
      </h3>
      <ul className="space-y-1.5">
        {entries.map((entry) => {
          const id = `${entry.env}:${entry.key}`;
          return (
            <li
              key={id}
              className="flex flex-wrap items-center justify-between gap-2 text-xs"
            >
              <span>
                {t(`share.missing.${entry.kind}`, {
                  machine: entry.machine,
                  name: entry.name,
                })}
              </span>
              {fix(entry, id)}
            </li>
          );
        })}
      </ul>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </section>
  );
}

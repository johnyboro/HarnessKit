import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";
import { SyncedFiles } from "./synced-files";
import { MODES, type Mode } from "./types";

type Status =
  | "current"
  | "off"
  | "not_installed"
  | "changed_here"
  | "update_available"
  | "new_from_library"
  | "removed_here"
  | "conflict"
  | "error";

export type SyncItem = {
  key: string;
  kind: "skill" | "mcp";
  agent: string;
  name: string;
  mode: Mode;
  status: Status;
  installed: boolean;
  enabled: boolean;
  shared_enabled: boolean;
  local_override: boolean;
  error?: string;
};

export type ItemsReport = {
  items: SyncItem[];
  untracked: {
    key: string;
    kind: "skill" | "mcp";
    agent: string;
    name: string;
  }[];
  default_mode: Mode;
  remote: string | null;
  revision: string;
  peers: { name: string; error?: string }[];
};

const card =
  "divide-y divide-border overflow-hidden rounded-xl border border-border bg-card";
const button =
  "rounded-lg border border-border px-3 py-1.5 text-xs hover:bg-muted disabled:opacity-50";
const primary =
  "rounded-lg bg-primary px-3 py-1.5 text-xs font-medium text-primary-foreground disabled:opacity-50";
const field =
  "rounded-lg border border-border bg-background px-2 py-1.5 text-xs";

type Send = (request: Record<string, unknown>) => Promise<void>;

function message(failure: unknown): string {
  const text = failure instanceof Error ? failure.message : String(failure);
  try {
    return (JSON.parse(text) as { message?: string }).message ?? text;
  } catch {
    return text;
  }
}

/** The buttons that resolve whatever differs between here and the library. */
function Actions({
  item,
  busy,
  send,
}: {
  item: SyncItem;
  busy: boolean;
  send: Send;
}) {
  const { t } = useTranslation("environments");
  const action = (kind: "apply" | "publish", label: string, main = false) => (
    <button
      type="button"
      className={main ? primary : button}
      disabled={busy}
      onClick={() => void send({ kind, key: item.key })}
    >
      {label}
    </button>
  );
  switch (item.status) {
    case "new_from_library":
      return action("apply", t("sync.install"), true);
    case "removed_here":
      return action("apply", t("sync.reinstall"));
    case "update_available":
      return action("apply", t("sync.update"), true);
    case "changed_here":
      return item.mode === "subscribe"
        ? action("apply", t("sync.useLibrary"))
        : action("publish", t("sync.share"), true);
    case "conflict":
      return (
        <>
          {action("apply", t("sync.useLibrary"))}
          {item.mode !== "subscribe" && action("publish", t("sync.useMine"))}
        </>
      );
    default:
      return null;
  }
}

function ItemRow({
  item,
  busy,
  send,
}: {
  item: SyncItem;
  busy: boolean;
  send: Send;
}) {
  const { t } = useTranslation("environments");
  const attention = !["current", "off", "not_installed"].includes(item.status);
  return (
    <li className="space-y-1 px-4 py-2.5">
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-40 flex-1">
          <p className="truncate text-sm font-medium">{item.name}</p>
          <p className="truncate text-xs text-muted-foreground">
            {t(`sync.kind.${item.kind}`)} · {item.agent}
            {item.local_override && ` · ${t("sync.localOnly")}`}
          </p>
        </div>
        <span
          className={`rounded-full px-2.5 py-0.5 text-xs ${attention ? "bg-amber-500/10 text-amber-700 dark:text-amber-400" : "bg-muted text-muted-foreground"}`}
        >
          {t(`sync.status.${item.status}`)}
        </span>
        <Actions item={item} busy={busy} send={send} />
        <select
          className={field}
          aria-label={t("sync.modeFor", { name: item.name })}
          value={item.mode}
          disabled={busy}
          onChange={(event) =>
            void send({
              kind: "set_mode",
              key: item.key,
              mode: event.target.value,
            })
          }
        >
          {MODES.map((mode) => (
            <option key={mode} value={mode}>
              {t(`synced.mode.${mode}`)}
            </option>
          ))}
        </select>
        <button
          type="button"
          role="switch"
          aria-checked={item.shared_enabled}
          aria-label={t("sync.everywhere", { name: item.name })}
          disabled={busy}
          onClick={() =>
            void send({
              kind: "set_enabled",
              key: item.key,
              enabled: !item.shared_enabled,
            })
          }
          className={`relative h-5 w-9 shrink-0 rounded-full transition-colors disabled:opacity-50 ${item.shared_enabled ? "bg-primary" : "bg-muted-foreground/30"}`}
        >
          <span
            className={`absolute top-0.5 left-0.5 h-4 w-4 rounded-full bg-white transition-transform ${item.shared_enabled ? "translate-x-4" : ""}`}
          />
        </button>
        <button
          type="button"
          className="text-xs text-muted-foreground hover:text-foreground"
          disabled={busy}
          onClick={() => void send({ kind: "untrack", key: item.key })}
        >
          {t("sync.stop")}
        </button>
      </div>
      {item.error && (
        <p role="alert" className="text-xs text-destructive">
          {item.error}
        </p>
      )}
    </li>
  );
}

function Remote({
  report,
  busy,
  send,
}: {
  report: ItemsReport;
  busy: boolean;
  send: Send;
}) {
  const { t } = useTranslation("environments");
  return (
    <section className="space-y-2">
      <h2 className="text-lg font-semibold">{t("sync.remoteTitle")}</h2>
      <p className="text-sm text-muted-foreground">{t("sync.remoteHelp")}</p>
      {report.remote ? (
        <div className="flex flex-wrap items-center gap-3 rounded-xl border border-border bg-card px-4 py-3">
          <code className="min-w-0 flex-1 truncate text-xs">
            {report.remote}
          </code>
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() => void send({ kind: "set_remote", url: null })}
          >
            {t("sync.disconnect")}
          </button>
        </div>
      ) : (
        <form
          className="flex flex-wrap items-end gap-2 rounded-xl border border-border bg-card px-4 py-3"
          onSubmit={(event) => {
            event.preventDefault();
            const input = new FormData(event.currentTarget);
            void send({
              kind: "set_remote",
              url: String(input.get("url")).trim(),
              branch: String(input.get("branch")).trim(),
            });
          }}
        >
          <label className="min-w-60 flex-1 space-y-1 text-xs">
            <span>{t("synced.remote")}</span>
            <input
              className={`${field} w-full`}
              name="url"
              required
              placeholder="git@github.com:you/harnesskit-library.git"
            />
          </label>
          <label className="space-y-1 text-xs">
            <span>{t("synced.branch")}</span>
            <input
              className={`${field} w-28`}
              name="branch"
              defaultValue="main"
              required
            />
          </label>
          <button type="submit" className={primary} disabled={busy}>
            {t("synced.connect")}
          </button>
        </form>
      )}
    </section>
  );
}

/** Everything kept in step between machines. `files` is off while comparing all
 *  environments, because file contents belong to one machine at a time. */
export function SyncPanel({ files = true }: { files?: boolean }) {
  const { t } = useTranslation("environments");
  const [report, setReport] = useState<ItemsReport>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [round, setRound] = useState(0);

  const send = useCallback<Send>(async (request) => {
    setBusy(true);
    setError(undefined);
    try {
      setReport(await transport<ItemsReport>("library_items", { request }));
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    // The first sync also creates the local library on a new machine.
    void send({ kind: "sync" });
  }, [send]);

  if (!report) {
    return error ? (
      <p role="alert" className="text-sm text-destructive">
        {error}
      </p>
    ) : (
      <p role="status" className="text-sm text-muted-foreground">
        {t("loading")}
      </p>
    );
  }

  const failedPeers = report.peers.filter((peer) => peer.error);
  const skills = report.untracked.filter((item) => item.kind === "skill");
  return (
    <>
      <section className="space-y-3">
        <header className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <h2 className="text-lg font-semibold">{t("sync.title")}</h2>
            <p className="text-sm text-muted-foreground">{t("sync.help")}</p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <label className="flex items-center gap-2 text-xs">
              {t("sync.newItems")}
              <select
                className={field}
                value={report.default_mode}
                disabled={busy}
                onChange={(event) =>
                  void send({
                    kind: "set_default_mode",
                    mode: event.target.value,
                  })
                }
              >
                {MODES.map((mode) => (
                  <option key={mode} value={mode}>
                    {t(`synced.mode.${mode}`)}
                  </option>
                ))}
              </select>
            </label>
            <button
              type="button"
              className={`${button} flex items-center gap-2`}
              disabled={busy}
              onClick={() => {
                setRound((value) => value + 1);
                void send({ kind: "sync" });
              }}
            >
              <RefreshCw
                size={14}
                aria-hidden="true"
                className={busy ? "animate-spin" : undefined}
              />
              {busy ? t("synced.syncing") : t("synced.syncNow")}
            </button>
          </div>
        </header>
        {failedPeers.map((peer) => (
          <p
            key={peer.name}
            className="rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-700 dark:text-amber-400"
          >
            {t("sync.peerFailed", { name: peer.name, reason: peer.error })}
          </p>
        ))}
        {error && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}
        {report.items.length > 0 ? (
          <ul className={card}>
            {report.items.map((item) => (
              <ItemRow key={item.key} item={item} busy={busy} send={send} />
            ))}
          </ul>
        ) : (
          <p className="text-sm text-muted-foreground">{t("sync.empty")}</p>
        )}
        {report.untracked.length > 0 && (
          <details className="rounded-xl border border-border bg-card">
            <summary className="cursor-pointer px-4 py-3 text-sm font-medium">
              {t("sync.available", { count: report.untracked.length })}
            </summary>
            {skills.length > 1 && (
              <div className="border-t border-border px-4 py-2">
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  onClick={() =>
                    void send({
                      kind: "track",
                      keys: skills.map((item) => item.key),
                    })
                  }
                >
                  {t("sync.addAllSkills", { count: skills.length })}
                </button>
              </div>
            )}
            <ul className="divide-y divide-border border-t border-border">
              {report.untracked.map((item) => (
                <li
                  key={item.key}
                  className="flex items-center gap-3 px-4 py-2"
                >
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-sm">{item.name}</p>
                    <p className="truncate text-xs text-muted-foreground">
                      {t(`sync.kind.${item.kind}`)} · {item.agent}
                    </p>
                  </div>
                  <button
                    type="button"
                    className={button}
                    disabled={busy}
                    onClick={() =>
                      void send({ kind: "track", keys: [item.key] })
                    }
                  >
                    {t("sync.add")}
                  </button>
                </li>
              ))}
            </ul>
          </details>
        )}
      </section>
      {files && <SyncedFiles key={round} />}
      <Remote report={report} busy={busy} send={send} />
    </>
  );
}

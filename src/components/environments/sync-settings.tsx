import { RefreshCw } from "lucide-react";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { button, ModeSelect, primary } from "@/components/sync/controls";
import { useSyncStore } from "@/stores/sync-store";

const field =
  "rounded-lg border border-border bg-background px-2 py-1.5 text-xs";
const row =
  "flex flex-wrap items-center gap-3 rounded-xl border border-border bg-card px-4 py-3";

/** Settings that apply to this machine as a whole. */
export function SyncSettings() {
  const { t } = useTranslation("environments");
  const report = useSyncStore((s) => s.report);
  const busy = useSyncStore((s) => s.busy);
  const error = useSyncStore((s) => s.error);
  const send = useSyncStore((s) => s.send);

  useEffect(() => {
    // The first sync also creates the local library on a new machine.
    void send({ kind: "sync" });
  }, [send]);

  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          className={`${button} flex items-center gap-2`}
          disabled={busy}
          onClick={() => void send({ kind: "sync" })}
        >
          <RefreshCw
            size={14}
            aria-hidden="true"
            className={busy ? "animate-spin" : undefined}
          />
          {busy ? t("settings.syncing") : t("settings.syncNow")}
        </button>
        {report?.peers
          .filter((peer) => peer.error)
          .map((peer) => (
            <p
              key={peer.name}
              className="rounded-lg bg-amber-500/10 px-3 py-1.5 text-xs text-amber-700 dark:text-amber-400"
            >
              {t("settings.peerFailed", {
                name: peer.name,
                reason: peer.error,
              })}
            </p>
          ))}
      </div>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      {report && (
        <>
          <section className="space-y-2">
            <h2 className="text-lg font-semibold">
              {t("settings.defaultsTitle")}
            </h2>
            <div className={row}>
              <p className="min-w-60 flex-1 text-sm text-muted-foreground">
                {t("settings.defaultsHelp")}
              </p>
              <ModeSelect
                label={t("settings.defaultsLabel")}
                value={report.default_mode}
                disabled={busy}
                onChange={(mode) =>
                  void send({ kind: "set_default_mode", mode })
                }
              />
            </div>
          </section>
          <section className="space-y-2">
            <h2 className="text-lg font-semibold">
              {t("settings.remoteTitle")}
            </h2>
            <p className="text-sm text-muted-foreground">
              {t("settings.remoteHelp")}
            </p>
            {report.remote ? (
              <div className={row}>
                <code className="min-w-0 flex-1 truncate text-xs">
                  {report.remote}
                </code>
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  onClick={() => void send({ kind: "set_remote", url: null })}
                >
                  {t("settings.disconnect")}
                </button>
              </div>
            ) : (
              <form
                className={`${row} items-end`}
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
                  <span>{t("settings.remote")}</span>
                  <input
                    className={`${field} w-full`}
                    name="url"
                    required
                    placeholder="git@github.com:you/harnesskit-library.git"
                  />
                </label>
                <label className="space-y-1 text-xs">
                  <span>{t("settings.branch")}</span>
                  <input
                    className={`${field} w-28`}
                    name="branch"
                    defaultValue="main"
                    required
                  />
                </label>
                <button type="submit" className={primary} disabled={busy}>
                  {t("settings.connect")}
                </button>
              </form>
            )}
          </section>
        </>
      )}
    </>
  );
}

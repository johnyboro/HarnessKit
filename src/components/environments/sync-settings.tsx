import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Backups } from "@/components/sync/backups";
import {
  button,
  ModeSelect,
  primary,
  ShareSelect,
  SyncLoading,
} from "@/components/sync/controls";
import { AppSelect } from "@/components/ui/app-select";
import { useSaving } from "@/hooks/use-saving";
import { getEnvironmentTarget, LOCAL_TARGET } from "@/lib/environment-target";
import { isDesktop, transport } from "@/lib/transport";
import { everywhere, useSyncStore } from "@/stores/sync-store";

const field =
  "rounded-lg border border-border bg-background px-2 py-1.5 text-xs";
const row =
  "flex flex-wrap items-center gap-3 rounded-xl border border-border bg-card px-4 py-3";

const levels = ["full", "read_only", "disabled"] as const;
type Access = (typeof levels)[number];

function RemoteManagement() {
  const { t } = useTranslation("environments");
  const [access, setAccess] = useState<Access>();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    transport<Access>("get_remote_access", {})
      .then((value) => {
        if (live && levels.includes(value)) setAccess(value);
      })
      .catch(() => {
        if (live) setFailed(true);
      });
    return () => {
      live = false;
    };
  }, []);
  const save = async (value: string) => {
    setBusy(true);
    setFailed(false);
    try {
      setAccess(
        await transport<Access>("set_remote_access", { access: value }),
      );
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="space-y-2">
      <h2 className="text-lg font-semibold">{t("management.title")}</h2>
      <div className={row}>
        <p className="min-w-60 flex-1 text-sm text-muted-foreground">
          {t("management.help")}
        </p>
        {access && (
          <AppSelect
            label={t("management.title")}
            value={access}
            saving={busy}
            options={levels.map((value) => ({
              value,
              label: t(`management.${value}`),
            }))}
            onChange={save}
          />
        )}
      </div>
      {failed && (
        <p role="alert" className="text-sm text-destructive">
          {t("management.error")}
        </p>
      )}
    </section>
  );
}

/** Settings that apply to this machine as a whole. */
export function SyncSettings() {
  const { t } = useTranslation("environments");
  const report = useSyncStore((s) => s.report);
  const [saving, track] = useSaving<"sync" | "remote">();
  const syncing = saving?.value === "sync";
  const busy = !!saving;
  const error = useSyncStore((s) => s.error);
  const send = useSyncStore((s) => s.send);
  const load = useSyncStore((s) => s.load);

  useEffect(() => {
    // Reading also creates the local library on a new machine.
    void load();
  }, [load]);

  return (
    <>
      {!isDesktop() && getEnvironmentTarget() === LOCAL_TARGET && (
        <RemoteManagement />
      )}
      <div className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          className={`${button} flex items-center gap-2`}
          disabled={busy}
          onClick={() => track("sync", send({ kind: "sync" }))}
        >
          <RefreshCw
            size={14}
            aria-hidden="true"
            className={syncing ? "animate-spin" : undefined}
          />
          {syncing ? t("settings.syncing") : t("settings.syncNow")}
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
      {!report && !error && <SyncLoading />}
      {report && (
        <>
          <section className="space-y-2">
            <h2 className="text-lg font-semibold">
              {everywhere()
                ? t("settings.defaultsTitleAll")
                : t("settings.defaultsTitle")}
            </h2>
            <div className={row}>
              <p className="min-w-60 flex-1 text-sm text-muted-foreground">
                {everywhere()
                  ? t("settings.defaultsHelpAll")
                  : t("settings.defaultsHelp")}
              </p>
              <span className="inline-flex items-center gap-2 text-xs">
                {t("share.shareWith")}
                <ShareSelect
                  label={t("share.shareWith")}
                  share={
                    report.default_share && report.default_share !== "mixed"
                      ? report.default_share
                      : { kind: "local" }
                  }
                  mixed={report.default_share === "mixed"}
                  report={report}
                  onChange={(share, machines) =>
                    send({ kind: "set_default_share", share, machines })
                  }
                />
              </span>
              <ModeSelect
                label={t("settings.defaultsLabel")}
                value={report.default_mode}
                onChange={(mode) => send({ kind: "set_default_mode", mode })}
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
            {report.remote && !!report.remote_missing?.length && (
              <p className="flex flex-wrap items-center gap-2 text-xs">
                {t("settings.remoteMissing", {
                  names: report.remote_missing.join(", "),
                })}
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  onClick={() =>
                    track(
                      "remote",
                      send({ kind: "set_remote", url: report.remote }),
                    )
                  }
                >
                  {t("settings.connect")}
                </button>
              </p>
            )}
            {report.remote ? (
              <div className={row}>
                <code className="min-w-0 flex-1 truncate text-xs">
                  {report.remote}
                </code>
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  onClick={() =>
                    track("remote", send({ kind: "set_remote", url: null }))
                  }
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
                  track(
                    "remote",
                    send({
                      kind: "set_remote",
                      url: String(input.get("url")).trim(),
                      branch: String(input.get("branch")).trim(),
                    }),
                  );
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
                  {saving?.value === "remote"
                    ? t("share.saving")
                    : t("settings.connect")}
                </button>
              </form>
            )}
          </section>
          <Backups />
        </>
      )}
    </>
  );
}

import { ChevronRight } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { AccessEditor } from "@/components/sync/access-editor";
import {
  ModeSelect,
  ShareSelect,
  StatusChip,
} from "@/components/sync/controls";
import { FileSync } from "@/components/sync/file-sync";
import { ItemList } from "@/components/sync/item-sync";
import {
  type AgentRules,
  isAgentFile,
  type Setup,
  type SyncReport,
  setupName,
} from "@/lib/sync";
import { useSyncStore } from "@/stores/sync-store";

const heading =
  "text-xs font-semibold uppercase tracking-wider text-muted-foreground";
const card = "overflow-hidden rounded-xl border border-border bg-card";

function AgentRow({
  path,
  rules,
  report,
  setup,
}: {
  path: string;
  rules?: AgentRules;
  report: SyncReport;
  setup: Setup;
}) {
  const [open, setOpen] = useState(false);
  const file = report.files.find(
    (entry) => entry.setup === setup.id && entry.path === path,
  );
  const name = rules?.name ?? path.replace(/^.*\/|\.[^.]+$/g, "");
  return (
    <li className="border-b border-border last:border-b-0">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-accent/30"
      >
        <ChevronRight
          size={14}
          className={`shrink-0 text-muted-foreground transition-transform ${open ? "rotate-90" : ""}`}
        />
        <span className="text-[13px] font-medium">{name}</span>
        {rules && (
          <span className="rounded-full bg-muted px-2 py-0.5 text-[11px] text-muted-foreground">
            {rules.mode}
          </span>
        )}
        <span className="min-w-0 flex-1 truncate text-[11px] text-muted-foreground">
          {rules?.description}
        </span>
        {file && <StatusChip status={file.status} />}
      </button>
      {open && (
        <div className="space-y-3 border-t border-border/50 bg-muted/20 px-3 py-3">
          {file && <FileSync file={file} report={report} />}
          {rules && <AccessEditor agent={rules} report={report} />}
        </div>
      )}
    </li>
  );
}

/** Who a setup is shared with and how this machine follows it. */
export function SetupSharing({
  setup,
  report,
}: {
  setup: Setup;
  report: SyncReport;
}) {
  const { t } = useTranslation("environments");
  const busy = useSyncStore((s) => s.busy);
  const send = useSyncStore((s) => s.send);
  const error = useSyncStore((s) => s.error);
  const name = setupName(setup.id);
  return (
    <section className={`${card} space-y-2 p-3`}>
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2 text-xs">
        <span className="flex flex-wrap items-center gap-2">
          {t("share.shareWith")}
          <ShareSelect
            label={t("share.shareWithFor", { name })}
            share={setup.share}
            report={report}
            disabled={busy}
            onChange={(share, machines) => {
              if (
                share === "local" &&
                !window.confirm(t("share.confirmStop", { name }))
              )
                return;
              void send({
                kind: "share_setup",
                setup: setup.id,
                share,
                machines,
              });
            }}
          />
        </span>
        <span className="flex items-center gap-2">
          {t("share.thisMachine")}
          <ModeSelect
            label={t("share.modeFor", { name })}
            value={setup.mode}
            disabled={busy}
            onChange={(mode) =>
              void send({ kind: "set_setup_mode", setup: setup.id, mode })
            }
          />
        </span>
      </div>
      <p className="text-xs text-muted-foreground">
        {setup.share.kind === "local"
          ? t("share.setupLocal", { name })
          : t(`share.modeHelp.${setup.mode}`)}
      </p>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </section>
  );
}

/** The sharing controls and agents of one setup. */
export function SetupPanel({
  setupId,
  listed,
}: {
  setupId: string;
  /** Files shown further down the page, which carry their own controls. */
  listed?: Set<string>;
}) {
  const { t } = useTranslation("environments");
  const report = useSyncStore((s) => s.report);
  const setup = report?.setups.find((entry) => entry.id === setupId);
  if (!report || !setup) return null;
  const agents = report.files.filter(
    (file) =>
      file.setup === setupId &&
      isAgentFile(file.path) &&
      !(file.absolute && listed?.has(file.absolute)),
  );
  return (
    <div className="mb-6 space-y-4">
      <SetupSharing setup={setup} report={report} />
      {agents.length > 0 && (
        <section className="space-y-2">
          <h3 className={heading}>{t("share.elsewhere")}</h3>
          <ul className={card}>
            {agents.map((file) => (
              <AgentRow
                key={file.key}
                path={file.path}
                rules={report.agents.find((entry) => entry.key === file.key)}
                report={report}
                setup={setup}
              />
            ))}
          </ul>
        </section>
      )}
      {setup.harness === "hermes" && (
        <p className="text-xs text-muted-foreground">{t("share.hermesNote")}</p>
      )}
    </div>
  );
}

/** A named Hermes profile: its own sharing, files and skills. */
export function ProfileDetail({ setupId }: { setupId: string }) {
  const { t } = useTranslation("environments");
  const report = useSyncStore((s) => s.report);
  const setup = report?.setups.find((entry) => entry.id === setupId);
  if (!report || !setup) return null;
  const files = report.files.filter((file) => file.setup === setupId);
  const items = [...report.items, ...report.untracked].filter(
    (item) => item.agent === setupId,
  );
  const own = items.filter((item) => item.builtin !== "unchanged");
  const bundled = items.length - own.length;
  return (
    <div className="flex-1 space-y-5 overflow-y-auto overscroll-contain p-5">
      <h2 className="text-2xl font-bold tracking-tight">
        {setupName(setupId)}
      </h2>
      {!setup.present && (
        <p className="text-sm text-muted-foreground">
          {t("share.noProfile", { name: setup.profile })}
        </p>
      )}
      <SetupSharing setup={setup} report={report} />
      <section className="space-y-2">
        <h3 className={heading}>{t("share.files")}</h3>
        <ul className={card}>
          {files.map((file) => (
            <li
              key={file.key}
              className="space-y-2 border-b border-border px-3 py-2 last:border-b-0"
            >
              <p className="text-[13px] font-medium">{file.path}</p>
              <FileSync file={file} report={report} />
            </li>
          ))}
        </ul>
      </section>
      <section className="space-y-2">
        <h3 className={heading}>{t("share.skills")}</h3>
        {own.length > 0 && <ItemList items={own} />}
        {bundled > 0 && (
          <p className="text-xs text-muted-foreground">
            {t("share.bundled", { count: bundled })}
          </p>
        )}
      </section>
    </div>
  );
}

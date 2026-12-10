import { ChevronRight, Package } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { AccessEditor } from "@/components/sync/access-editor";
import {
  ModeSelect,
  ShareSelect,
  StatusChip,
  SyncLoading,
} from "@/components/sync/controls";
import { FileSync } from "@/components/sync/file-sync";
import { ItemList } from "@/components/sync/item-sync";
import {
  type AgentRules,
  isAgentFile,
  type Setup,
  type SyncFile,
  type SyncReport,
  setupName,
} from "@/lib/sync";
import {
  type AgentConfigFile,
  CONFIG_CATEGORY_ORDER,
  type ConfigCategory,
} from "@/lib/types";
import { useSyncStore } from "@/stores/sync-store";
import { ConfigSection } from "./config-section";
import { SectionAnchorRail } from "./section-anchor-rail";

const heading =
  "text-[11px] font-semibold uppercase tracking-wider text-muted-foreground";
const card = "overflow-hidden rounded-lg border border-border";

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
  const send = useSyncStore((s) => s.send);
  const error = useSyncStore((s) => s.error);
  const name = setupName(setup.id);
  return (
    <section className={`${card} space-y-2 p-3.5`}>
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2 text-xs">
        <span className="flex flex-wrap items-center gap-2">
          {t("share.shareWith")}
          <ShareSelect
            label={t("share.shareWithFor", { name })}
            share={setup.share}
            report={report}
            onChange={(share, machines) => {
              if (
                share === "local" &&
                !window.confirm(t("share.confirmStop", { name }))
              )
                return;
              return send({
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
            onChange={(mode) =>
              send({ kind: "set_setup_mode", setup: setup.id, mode })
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
  if (!report) {
    return (
      <div className="mb-6">
        <SyncLoading />
      </div>
    );
  }
  if (!setup) return null;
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

/** Where a profile's file belongs among the sections of an agent page. */
const categoryOf = (path: string): ConfigCategory =>
  isAgentFile(path)
    ? "subagents"
    : path === "config.yaml"
      ? "settings"
      : "rules";

function asConfigFile(file: SyncFile): AgentConfigFile {
  return {
    // A file another machine has is listed under its library key.
    path: file.absolute ?? file.key,
    agent: "hermes",
    category: categoryOf(file.path),
    scope: { type: "global" },
    file_name: file.path.slice(file.path.lastIndexOf("/") + 1),
    size_bytes: file.size,
    modified_at: null,
    is_dir: false,
    exists: !!file.absolute,
  };
}

/** A named Hermes profile, laid out like the page of an agent. */
export function ProfileDetail({ setupId }: { setupId: string }) {
  const { t } = useTranslation("environments");
  const { t: ta } = useTranslation("agents");
  const report = useSyncStore((s) => s.report);
  const setup = report?.setups.find((entry) => entry.id === setupId);
  const files = (report?.files ?? [])
    .filter((file) => file.setup === setupId)
    .map(asConfigFile);
  const items = [...(report?.items ?? []), ...(report?.untracked ?? [])].filter(
    (item) => item.agent === setupId,
  );
  const skills = items.filter((item) => item.kind === "skill").length;
  const mcp = items.length - skills;
  const own = items.filter((item) => item.builtin !== "unchanged");
  const bundled = items.length - own.length;
  return (
    <div className="flex-1 overflow-y-auto overscroll-contain p-5">
      <h2 className="mb-6 text-2xl font-bold tracking-tight">
        {setupName(setupId)}
      </h2>
      {!report && <SyncLoading />}
      {report && setup && (
        <>
          {!setup.present && (
            <p className="mb-4 text-sm text-muted-foreground">
              {t("share.noProfile", { name: setup.profile })}
            </p>
          )}
          <div className="mb-6">
            <SetupSharing setup={setup} report={report} />
          </div>
          {CONFIG_CATEGORY_ORDER.map((category) => (
            <ConfigSection
              key={category}
              category={category}
              files={files.filter((file) => file.category === category)}
              agentName={setupId}
            />
          ))}
          {items.length > 0 && (
            <div className="mb-5" id="section-extensions">
              <div className="mb-2 flex items-center gap-2 px-1">
                <Package size={14} className="text-muted-foreground" />
                <span className={heading}>{ta("summary.title")}</span>
                <span className="rounded-full bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">
                  {items.length}
                </span>
              </div>
              <div className="mb-2 rounded-lg border border-border p-3.5">
                <p className="flex gap-4 text-[13px]">
                  {skills > 0 && (
                    <span>
                      <strong>{skills}</strong>{" "}
                      <span className="text-muted-foreground">
                        {ta("summary.skill")}
                      </span>
                    </span>
                  )}
                  {mcp > 0 && (
                    <span>
                      <strong>{mcp}</strong>{" "}
                      <span className="text-muted-foreground">
                        {ta("summary.mcp")}
                      </span>
                    </span>
                  )}
                </p>
                {bundled > 0 && (
                  <p className="mt-1 text-xs text-muted-foreground">
                    {t("share.bundled", { count: bundled })}
                  </p>
                )}
              </div>
              {own.length > 0 && <ItemList items={own} />}
            </div>
          )}
          <SectionAnchorRail
            revisionKey={`${setupId}|${files.length}|${items.length}`}
          />
        </>
      )}
    </div>
  );
}

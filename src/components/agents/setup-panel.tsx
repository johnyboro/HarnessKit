import { ChevronRight, Monitor } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { AccessEditor } from "@/components/sync/access-editor";
import {
  ModeSelect,
  ShareSelect,
  StatusChip,
  SyncLoading,
  useOnMachine,
} from "@/components/sync/controls";
import { FileSync } from "@/components/sync/file-sync";
import { ItemSync } from "@/components/sync/item-sync";
import { MissingPanel } from "@/components/sync/missing-panel";
import { useSaving } from "@/hooks/use-saving";
import {
  type AgentRules,
  isAgentFile,
  type Setup,
  type SyncFile,
  type SyncReport,
  setupName,
  thisMachine,
} from "@/lib/sync";
import {
  type AgentConfigFile,
  CONFIG_CATEGORY_ORDER,
  type ConfigCategory,
} from "@/lib/types";
import { everywhere, useSyncStore } from "@/stores/sync-store";
import { ConfigSection } from "./config-section";
import { ExtensionsSummaryCard } from "./extensions-summary-card";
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
        {file && <StatusChip status={file.status} where={file.where} />}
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
  const onMachine = useOnMachine(report);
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
          {onMachine}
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
          ? t(everywhere() ? "share.setupNotShared" : "share.setupLocal", {
              name,
              machine: thisMachine(report) ?? t("share.thisComputer"),
            })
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
      <MissingPanel setupId={setupId} />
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

/** Says whose files these are, once there is more than one machine. */
export function ViewingMachine() {
  const { t } = useTranslation("environments");
  const report = useSyncStore((s) => s.report);
  const machine = thisMachine(report);
  if (!machine || (report?.machines.length ?? 0) < 2) return null;
  return (
    <p className="mt-1 flex items-center gap-1.5 text-xs text-muted-foreground">
      <Monitor size={12} aria-hidden="true" className="shrink-0" />
      {everywhere()
        ? t("share.viewingAll", { machine })
        : t("share.viewing", { machine })}
    </p>
  );
}

/** The skills and plugins of a named profile, each with its own switch. */
function ProfileExtensions({
  setupId,
  report,
}: {
  setupId: string;
  report: SyncReport;
}) {
  const { t } = useTranslation("environments");
  const showBuiltin = useSyncStore((s) => s.showBuiltin);
  const setShowBuiltin = useSyncStore((s) => s.setShowBuiltin);
  const send = useSyncStore((s) => s.send);
  const [open, setOpen] = useState(false);
  const [saving, track] = useSaving<string>();
  const installed = report.profile_extensions.filter(
    (entry) => entry.setup === setupId,
  );
  const items = [...report.items, ...report.untracked].filter(
    (item) => item.agent === setupId,
  );
  const key = (kind: string, name: string) => `${kind}/${setupId}/${name}`;
  // What is here, and what other machines have that is not.
  const rows = [
    ...installed.map((entry) => ({
      key: key(entry.kind, entry.name),
      kind: entry.kind,
      name: entry.name,
      builtin: entry.builtin,
      entry,
    })),
    ...items
      .filter(
        (item) =>
          !installed.some((entry) => key(entry.kind, entry.name) === item.key),
      )
      .map((item) => ({
        key: item.key,
        kind: item.kind,
        name: item.name,
        builtin: false,
        entry: undefined,
      })),
  ].sort((a, b) => a.name.localeCompare(b.name));
  if (rows.length === 0) return null;
  const count = (kind: string) =>
    rows.filter((row) => row.kind === kind).length;
  const shown = rows.filter((row) => showBuiltin || !row.builtin);
  return (
    <>
      <ExtensionsSummaryCard
        counts={{
          skill: count("skill"),
          mcp: count("mcp"),
          plugin: count("plugin"),
          hook: 0,
          cli: 0,
        }}
        agentName={setupId}
        list={{
          label: open ? t("share.hideList") : t("share.manage"),
          open,
          toggle: () => setOpen(!open),
        }}
      />
      {open && (
        <div className="-mt-3 mb-5 space-y-2">
          {rows.some((row) => row.builtin) && (
            <button
              type="button"
              aria-pressed={showBuiltin}
              onClick={() => setShowBuiltin(!showBuiltin)}
              className={`rounded-md px-2 py-0.5 text-xs transition-colors ${showBuiltin ? "bg-primary/10 text-primary hover:bg-primary/20" : "bg-muted/60 text-muted-foreground hover:bg-muted hover:text-foreground"}`}
            >
              {t("share.showBuiltin")}
            </button>
          )}
          {shown.length === 0 ? (
            <p className="text-xs text-muted-foreground">
              {t("share.allBuiltin")}
            </p>
          ) : (
            <ul className={`${card} divide-y divide-border/50`}>
              {shown.map((row) => {
                const item = items.find((entry) => entry.key === row.key);
                const { entry } = row;
                const state =
                  saving?.value === `${row.key}:off`
                    ? false
                    : saving?.value === `${row.key}:on`
                      ? true
                      : entry?.enabled;
                // Machines that differ are switched on first.
                const on = state === true;
                return (
                  <li
                    key={row.key}
                    className="flex flex-wrap items-center gap-2 px-4 py-2"
                  >
                    <span className="text-[13px] font-medium">{row.name}</span>
                    <span className="text-[11px] text-muted-foreground">
                      {t(`share.kind.${row.kind}`)}
                    </span>
                    {row.builtin && (
                      <span className="rounded-full bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">
                        {t("share.builtin.unchanged")}
                      </span>
                    )}
                    <span className="ml-auto flex flex-wrap items-center gap-2">
                      {item && !row.builtin && <ItemSync item={item} />}
                      {entry && (
                        <button
                          type="button"
                          aria-pressed={on}
                          aria-label={t("share.toggle", { name: row.name })}
                          disabled={!!saving}
                          onClick={() =>
                            track(
                              `${row.key}:${on ? "off" : "on"}`,
                              send({
                                kind: "set_profile_extension",
                                setup: setupId,
                                target: entry.kind,
                                name: entry.name,
                                enabled: !on,
                              }),
                            )
                          }
                          className={`rounded-full px-2.5 py-0.5 text-xs font-medium transition-colors ${on ? "bg-primary/15 text-primary hover:bg-primary/20" : "bg-muted text-muted-foreground hover:bg-muted/80"}`}
                        >
                          {state === "mixed"
                            ? t("share.mode.mixed")
                            : on
                              ? t("share.enabled")
                              : t("share.disabled")}
                        </button>
                      )}
                    </span>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      )}
    </>
  );
}

/** A named Hermes profile, laid out like the page of an agent. */
export function ProfileDetail({ setupId }: { setupId: string }) {
  const { t } = useTranslation("environments");
  const report = useSyncStore((s) => s.report);
  const setup = report?.setups.find((entry) => entry.id === setupId);
  const files = (report?.files ?? [])
    .filter((file) => file.setup === setupId)
    .map(asConfigFile);
  return (
    <div className="flex-1 overflow-y-auto overscroll-contain p-5">
      <div className="mb-6">
        <h2 className="text-2xl font-bold tracking-tight">
          {setupName(setupId)}
        </h2>
        <ViewingMachine />
      </div>
      {!report && <SyncLoading />}
      {report && setup && (
        <>
          {!setup.present && (
            <p className="mb-4 text-sm text-muted-foreground">
              {t("share.noProfile", { name: setup.profile })}
            </p>
          )}
          <div className="mb-6 space-y-4">
            <SetupSharing setup={setup} report={report} />
            <MissingPanel setupId={setupId} />
          </div>
          {CONFIG_CATEGORY_ORDER.map((category) => (
            <ConfigSection
              key={category}
              category={category}
              files={files.filter((file) => file.category === category)}
              agentName={setupId}
            />
          ))}
          <ProfileExtensions setupId={setupId} report={report} />
          <SectionAnchorRail revisionKey={`${setupId}|${files.length}`} />
        </>
      )}
    </div>
  );
}

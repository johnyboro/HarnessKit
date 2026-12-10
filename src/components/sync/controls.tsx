import { useState } from "react";
import { useTranslation } from "react-i18next";
import { MODES, type Mode, type Share, type SyncReport } from "@/lib/sync";

export const field =
  "rounded-lg border border-border bg-background px-2 py-1 text-xs disabled:opacity-50";
export const button =
  "rounded-lg border border-border px-2.5 py-1 text-xs hover:bg-muted disabled:opacity-50";
export const primary =
  "rounded-lg bg-primary px-2.5 py-1 text-xs font-medium text-primary-foreground disabled:opacity-50";

const TONES: Record<string, string> = {
  current: "ok",
  applied: "ok",
  published: "ok",
  merged: "ok",
  update_available: "info",
  ready_to_apply: "info",
  merge_ready: "info",
  new_from_library: "info",
  changed_here: "warn",
  local_change: "warn",
  removed_here: "warn",
  needs_trust: "warn",
  needs_review: "warn",
  deleted_elsewhere: "warn",
  conflict: "bad",
  error: "bad",
};
const TONE: Record<string, string> = {
  ok: "bg-primary/15 text-primary",
  info: "bg-sky-500/15 text-sky-700 dark:text-sky-400",
  warn: "bg-amber-500/15 text-amber-700 dark:text-amber-400",
  bad: "bg-destructive/15 text-destructive",
  muted: "bg-muted text-muted-foreground",
};

export function StatusChip({ status }: { status: string }) {
  const { t } = useTranslation("environments");
  return (
    <span
      className={`shrink-0 whitespace-nowrap rounded-full px-2 py-0.5 text-[11px] font-medium ${TONE[TONES[status] ?? "muted"]}`}
    >
      {t(`share.status.${status}` as "share.status.current")}
    </span>
  );
}

export function ModeSelect({
  label,
  value,
  inherited,
  disabled,
  onChange,
}: {
  label: string;
  value: Mode | null;
  /** When set, an extra choice follows this setup's mode. */
  inherited?: { setup: string; mode: Mode };
  disabled?: boolean;
  onChange: (mode: Mode | null) => void;
}) {
  const { t } = useTranslation("environments");
  return (
    <select
      className={field}
      aria-label={label}
      value={value ?? ""}
      disabled={disabled}
      onChange={(event) => onChange((event.target.value || null) as Mode)}
    >
      {inherited && (
        <option value="">
          {t("share.sameAs", {
            setup: inherited.setup,
            value: t(`share.mode.${inherited.mode}`),
          })}
        </option>
      )}
      {value === "untracked" && (
        <option value="untracked">{t("share.mode.untracked")}</option>
      )}
      {MODES.map((mode) => (
        <option key={mode} value={mode}>
          {t(`share.mode.${mode}`)}
        </option>
      ))}
    </select>
  );
}

/** Who gets something: every machine, some of them, or only this one. */
export function ShareSelect({
  label,
  share,
  report,
  inherited,
  disabled,
  onChange,
}: {
  label: string;
  share: Share;
  report: SyncReport;
  /** When set, an extra choice follows the setup; `own` says if it is off. */
  inherited?: { setup: string; own: boolean };
  disabled?: boolean;
  onChange: (kind: Share["kind"] | null, machines: string[]) => void;
}) {
  const { t } = useTranslation("environments");
  // Choosing "selected" does nothing until the machines are ticked.
  const [choosing, setChoosing] = useState(false);
  const follows = inherited && !inherited.own;
  const kind = choosing ? "selected" : follows ? "" : share.kind;
  const chosen =
    share.kind === "selected"
      ? (share.machines ?? [])
      : report.machine
        ? [report.machine]
        : [];
  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <select
        className={field}
        aria-label={label}
        value={kind}
        disabled={disabled}
        onChange={(event) => {
          const next = event.target.value as Share["kind"] | "";
          if (next === "selected") {
            setChoosing(true);
            return;
          }
          setChoosing(false);
          onChange(next || null, []);
        }}
      >
        {inherited && (
          <option value="">
            {t("share.followSetup", { setup: inherited.setup })}
          </option>
        )}
        <option value="all">{t("share.all")}</option>
        <option value="selected">{t("share.selected")}</option>
        <option value="local">{t("share.local")}</option>
      </select>
      {kind === "selected" &&
        report.machines.map((machine) => (
          <label key={machine.id} className="flex items-center gap-1 text-xs">
            <input
              type="checkbox"
              disabled={disabled}
              checked={!choosing && chosen.includes(machine.id)}
              onChange={(event) => {
                const start = choosing ? [] : chosen;
                const next = event.target.checked
                  ? [...start, machine.id]
                  : start.filter((id) => id !== machine.id);
                if (next.length === 0) return;
                setChoosing(false);
                onChange("selected", next);
              }}
            />
            {machine.name}
          </label>
        ))}
    </span>
  );
}

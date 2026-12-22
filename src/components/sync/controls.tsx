import { Loader2 } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { AppSelect } from "@/components/ui/app-select";
import { useSaving } from "@/hooks/use-saving";
import {
  MODES,
  type Mode,
  type ModeShown,
  type Share,
  type SyncReport,
  thisMachine,
  type Where,
} from "@/lib/sync";
import { everywhere, useSyncStore } from "@/stores/sync-store";
import { MachinePicker } from "./machine-picker";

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
  not_sent: "warn",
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

export function StatusChip({
  status,
  where,
  on,
}: {
  status: string;
  /** Set when the status speaks for several machines. */
  where?: Where;
  /** The one machine the status is about, in a list that names them. */
  on?: string;
}) {
  const { t } = useTranslation("environments");
  // Only the name matters, so the chip is not drawn again for every new report.
  const here = useSyncStore((s) => thisMachine(s.report));
  // "Here" means nothing while several machines are on screen, so name it.
  const machine = on
    ? on
    : where
      ? where.all
        ? t("share.allMachines")
        : where.names.join(", ")
      : (here ?? t("share.thisComputer"));
  let label: string =
    everywhere() && (status === "local" || status === "new")
      ? t("share.notShared")
      : t(`share.status.${status}` as "share.status.current", { machine });
  // Say which machines when only some are in this state.
  if (where && !where.all && !label.includes(machine) && TONES[status]) {
    if (TONES[status] !== "ok") label = `${label} · ${machine}`;
  }
  return (
    <span
      className={`shrink-0 whitespace-nowrap rounded-full px-2 py-0.5 text-[11px] font-medium ${TONE[TONES[status] ?? "muted"]}`}
    >
      {label}
    </span>
  );
}

/** What a setting kept by each machine is for: one of them, or all. */
export function useOnMachine(report: SyncReport | undefined) {
  const { t } = useTranslation("environments");
  return everywhere()
    ? t("share.onAll")
    : t("share.onMachine", {
        machine: thisMachine(report) ?? t("share.thisComputer"),
      });
}

/** Space that is kept while the library is read for the first time. */
export function SyncLoading() {
  const { t } = useTranslation("environments");
  return (
    <p
      role="status"
      className="flex items-center gap-2 rounded-lg border border-border p-3.5 text-xs text-muted-foreground"
    >
      <Loader2 size={14} aria-hidden="true" className="animate-spin" />
      {t("share.loading")}
    </p>
  );
}

function Saving() {
  const { t } = useTranslation("environments");
  return (
    <span role="status" className="text-[11px] text-muted-foreground">
      {t("share.saving")}
    </span>
  );
}

/** Changes are shown at once; return the request to say it is still going. */
type Change<T> = (value: T) => unknown;

export function ModeSelect({
  label,
  value,
  inherited,
  disabled,
  onChange,
}: {
  label: string;
  value: ModeShown | null;
  /** When set, an extra choice follows this setup's mode. */
  inherited?: { setup: string; mode: ModeShown };
  disabled?: boolean;
  onChange: Change<Mode | null>;
}) {
  const { t } = useTranslation("environments");
  const [saving, track] = useSaving<ModeShown | null>();
  const shown = saving ? saving.value : value;
  const options = [
    ...(inherited
      ? [
          {
            value: "",
            label: t("share.sameAs", {
              setup: inherited.setup,
              value: t(`share.mode.${inherited.mode}`),
            }),
          },
        ]
      : []),
    // The machines disagree; picking anything else settles it.
    ...(value === "mixed"
      ? [{ value: "mixed", label: t("share.mode.mixed") }]
      : []),
    ...MODES.map((mode) => ({ value: mode, label: t(`share.mode.${mode}`) })),
  ];
  return (
    <span className="inline-flex items-center gap-2">
      <AppSelect
        label={label}
        value={shown ?? ""}
        options={options}
        disabled={disabled}
        saving={!!saving}
        onChange={(next) => {
          if (next === "mixed") return;
          const mode = (next || null) as Mode | null;
          track(mode, onChange(mode));
        }}
      />
      {saving && <Saving />}
    </span>
  );
}

type Choice = { kind: Share["kind"] | null; machines: string[] };

/** Who gets something: every machine, some of them, or only this one. */
export function ShareSelect({
  label,
  share,
  mixed = false,
  report,
  inherited,
  onChange,
}: {
  label: string;
  share: Share;
  mixed?: boolean;
  report: SyncReport;
  /** When set, an extra choice follows the setup; `own` says if it is off. */
  inherited?: { setup: string; own: boolean };
  onChange: (kind: Share["kind"] | null, machines: string[]) => unknown;
}) {
  const { t } = useTranslation("environments");
  // Choosing "selected" does nothing until the machines are picked.
  const [choosing, setChoosing] = useState(false);
  const [picking, setPicking] = useState(false);
  const [saving, track] = useSaving<Choice>();
  const current = inherited && !inherited.own ? null : share.kind;
  const kind = saving ? saving.value.kind : choosing ? "selected" : current;
  const chosen = saving
    ? saving.value.machines
    : share.kind === "selected"
      ? (share.machines ?? [])
      : share.kind === "all"
        ? report.machines.map((machine) => machine.id)
        : report.machine
          ? [report.machine]
          : [];
  const change = (next: Share["kind"] | null, machines: string[]) =>
    track({ kind: next, machines }, onChange(next, machines));
  const close = (machines: string[] | null) => {
    setPicking(false);
    setChoosing(false);
    if (!machines) return;
    // Closing the menu without changing a tick changes nothing.
    if (
      !mixed &&
      share.kind === "selected" &&
      [...machines].sort().join() === [...chosen].sort().join()
    )
      return;
    change("selected", machines);
  };
  const options = [
    ...(inherited
      ? [
          {
            value: "",
            label: t("share.followSetup", { setup: inherited.setup }),
          },
        ]
      : []),
    ...(mixed ? [{ value: "mixed", label: t("share.mode.mixed") }] : []),
    { value: "all", label: t("share.all") },
    { value: "selected", label: t("share.selected") },
    {
      value: "local",
      label: everywhere()
        ? t("share.notShared")
        : t("share.local", {
            machine: thisMachine(report) ?? t("share.thisComputer"),
          }),
    },
  ];
  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <AppSelect
        label={label}
        value={mixed && !choosing && !saving ? "mixed" : (kind ?? "")}
        options={options}
        saving={!!saving}
        onChange={(value) => {
          if (value === "mixed") return;
          const next = value as Share["kind"] | "";
          if (next === "selected") {
            setChoosing(true);
            setPicking(true);
            return;
          }
          setChoosing(false);
          change(next || null, []);
        }}
      />
      {kind === "selected" && (
        <MachinePicker
          label={t("share.machinesFor", { name: label })}
          machines={report.machines}
          chosen={chosen}
          open={picking}
          disabled={!!saving}
          onOpen={() => setPicking(true)}
          onClose={close}
        />
      )}
      {saving && <Saving />}
    </span>
  );
}

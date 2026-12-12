import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSaving } from "@/hooks/use-saving";
import {
  type Candidate,
  type SyncItem,
  type SyncReport,
  setupName,
} from "@/lib/sync";
import { everywhere, useSyncStore } from "@/stores/sync-store";
import { button, ModeSelect, primary, StatusChip } from "./controls";

const isTracked = (item: SyncItem | Candidate): item is SyncItem =>
  "mode" in item;

/** One skill or MCP server: where it stands and what can be done about it. */
export function ItemSync({ item }: { item: SyncItem | Candidate }) {
  const { t } = useTranslation("environments");
  const [saving, track] = useSaving<string>();
  const send = useSyncStore((s) => s.send);

  // Every agent reads the shared skills folder, so it is never synced.
  if (item.agent === "shared" && !isTracked(item)) {
    return (
      <p className="text-xs text-muted-foreground">
        {t("share.sharedFolderLocal")}
      </p>
    );
  }

  const action = (
    kind: "apply" | "publish" | "delete" | "untrack" | "track",
    label: string,
    main = false,
  ) => (
    <button
      type="button"
      className={`${main ? primary : button} inline-flex items-center gap-1.5`}
      disabled={!!saving}
      onClick={() => {
        const question =
          kind === "delete"
            ? t("share.confirmDelete", { name: item.name })
            : kind === "untrack"
              ? t("share.confirmUntrack", { name: item.name })
              : undefined;
        if (question && !window.confirm(question)) return;
        track(
          kind,
          send(
            kind === "track"
              ? { kind, keys: [item.key] }
              : kind === "delete"
                ? { kind, keys: [item.key] }
                : { kind, key: item.key },
          ),
        );
      }}
    >
      {saving?.value === kind && (
        <Loader2 size={12} aria-hidden="true" className="animate-spin" />
      )}
      {label}
    </button>
  );

  // Only one machine's copy can become the shared one.
  const oneSource =
    !("where" in item) || !item.where || item.where.names.length === 1;

  const actions = () => {
    if (!isTracked(item)) {
      return item.status === "deleted_elsewhere" ? (
        <>
          {action(
            "delete",
            everywhere() ? t("share.deleteEverywhere") : t("share.deleteHere"),
          )}
          {action("track", t("share.keepShared"), true)}
        </>
      ) : (
        action("track", t("share.shareItem"))
      );
    }
    switch (item.status) {
      case "new_from_library":
        return action("apply", t("share.install"), true);
      case "removed_here":
        return (
          <>
            {action("apply", t("share.reinstall"), true)}
            {action("delete", t("share.deleteEverywhere"))}
          </>
        );
      case "update_available":
        return action("apply", t("share.update"), true);
      case "changed_here":
        return (
          <>
            {action("apply", t("share.useShared"))}
            {item.mode !== "subscribe" &&
              oneSource &&
              action("publish", t("share.shareMine"), true)}
          </>
        );
      case "conflict":
        return (
          <>
            {action("apply", t("share.useShared"))}
            {item.mode !== "subscribe" &&
              oneSource &&
              action("publish", t("share.keepMine"))}
          </>
        );
      default:
        return null;
    }
  };

  return (
    <div className="space-y-1">
      <div className="flex flex-wrap items-center gap-2">
        <StatusChip
          status={item.status}
          where={"where" in item ? item.where : undefined}
        />
        {item.builtin && (
          <span className="rounded-full bg-muted px-2 py-0.5 text-[11px] text-muted-foreground">
            {t(`share.builtin.${item.builtin}`)}
          </span>
        )}
        {actions()}
        {isTracked(item) && (
          <>
            <ModeSelect
              label={t("share.modeFor", { name: item.name })}
              value={item.mode}
              disabled={!!saving}
              onChange={(mode) =>
                send({ kind: "set_mode", key: item.key, mode })
              }
            />
            {action("untrack", t("share.stop"))}
          </>
        )}
      </div>
      {item.error && (
        <p role="alert" className="text-xs text-destructive">
          {item.error}
        </p>
      )}
    </div>
  );
}

export function ItemList({ items }: { items: (SyncItem | Candidate)[] }) {
  const { t } = useTranslation("environments");
  return (
    <ul className="divide-y divide-border overflow-hidden rounded-lg border border-border">
      {items.map((item) => (
        <li
          key={item.key}
          className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
        >
          <div className="min-w-0">
            <p className="truncate text-[13px] font-medium">{item.name}</p>
            <p className="text-[11px] text-muted-foreground">
              {t(`share.kind.${item.kind}`)} ·{" "}
              {item.agent === "shared"
                ? t("share.sharedFolder")
                : setupName(item.agent)}
            </p>
          </div>
          <ItemSync item={item} />
        </li>
      ))}
    </ul>
  );
}

/** Things other machines have that need a decision here, and failed sync. */
export function PendingItems({ report }: { report: SyncReport }) {
  const { t } = useTranslation("environments");
  const leaving = useSyncStore((s) => s.leaving);
  const waiting = [
    ...report.items.filter((item) =>
      ["new_from_library", "removed_here"].includes(item.status),
    ),
    ...report.untracked.filter(
      (item) => item.status === "deleted_elsewhere" || item.error,
    ),
  ].filter((item) => !leaving.has(item.key));
  if (waiting.length === 0) return null;
  return (
    <details className="rounded-xl border border-sky-500/30 bg-sky-500/5">
      <summary className="cursor-pointer px-3 py-2 text-sm font-medium">
        {t("share.waiting", { count: waiting.length })}
      </summary>
      <div className="max-h-64 overflow-y-auto p-2 pt-0">
        <ItemList items={waiting} />
      </div>
    </details>
  );
}

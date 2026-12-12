import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { type Backup, setupName } from "@/lib/sync";
import { everywhere, useSyncStore } from "@/stores/sync-store";
import { button } from "./controls";

const SHOWN = 8;

/** The newest copy of each skill on each machine, grouped by skill. */
function bySkill(backups: Backup[]): Backup[][] {
  const found = new Map<string, Backup[]>();
  for (const backup of backups) {
    const copies = found.get(backup.key) ?? [];
    if (!copies.some((c) => c.env === backup.env)) copies.push(backup);
    found.set(backup.key, copies);
  }
  return [...found.values()];
}

async function restore(copies: Backup[]) {
  const { act, send } = useSyncStore.getState();
  const [{ key, id }] = copies;
  if (!everywhere()) {
    await send({ kind: "restore", id });
    return;
  }
  const done = await act(
    copies.map((copy) => ({
      env: copy.env ?? "local",
      request: { kind: "restore", id: copy.id },
    })),
  );
  // Machines that never had a copy of their own get it from the library.
  const item = useSyncStore
    .getState()
    .report?.items.find((entry) => entry.key === key);
  if (
    done &&
    item &&
    ["new_from_library", "removed_here"].includes(item.status)
  ) {
    await send({ kind: "apply", key });
  }
}

/** Throw away copies, on each machine that holds them. */
async function clear(copies: Backup[], everything: boolean) {
  const { act, send } = useSyncStore.getState();
  if (!everywhere()) {
    await send({
      kind: "clear_backups",
      ids: everything ? null : copies.map((c) => c.id),
    });
    return;
  }
  const machines = [...new Set(copies.map((c) => c.env ?? "local"))];
  await act(
    machines.map((env) => ({
      env,
      request: {
        kind: "clear_backups",
        ids: everything
          ? null
          : copies.filter((c) => (c.env ?? "local") === env).map((c) => c.id),
      },
    })),
  );
}

export function Backups() {
  const { t, i18n } = useTranslation("environments");
  const backups = useSyncStore((s) => s.report?.backups);
  const [all, setAll] = useState(false);
  const [busy, setBusy] = useState<string>();
  const skills = useMemo(() => bySkill(backups ?? []), [backups]);
  /** Busy while `work` runs, and not stuck if it fails. */
  const working = async (id: string, work: () => Promise<void>) => {
    setBusy(id);
    try {
      await work();
    } finally {
      setBusy(undefined);
    }
  };
  return (
    <section className="space-y-2">
      <h2 className="text-lg font-semibold">{t("backups.title")}</h2>
      <p className="text-sm text-muted-foreground">
        {skills.length ? t("backups.help") : t("backups.none")}
      </p>
      {skills.length > 0 && (
        <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-card">
          {(all ? skills : skills.slice(0, SHOWN)).map((copies) => {
            const [newest] = copies;
            const machines = copies.flatMap((c) => c.machine ?? []);
            return (
              <li
                key={newest.key}
                className="flex flex-wrap items-center gap-2 px-4 py-2 text-xs"
              >
                <span className="text-[13px] font-medium">{newest.name}</span>
                <span className="text-muted-foreground">
                  {newest.agent === "shared"
                    ? t("share.sharedFolder")
                    : setupName(newest.agent)}
                  {machines.length > 0 && ` · ${machines.join(", ")}`}
                  {" · "}
                  {new Date(newest.created).toLocaleString(i18n.language)}
                </span>
                <button
                  type="button"
                  className={`${button} ml-auto`}
                  disabled={!!busy}
                  onClick={async () => {
                    if (
                      !window.confirm(
                        t("backups.confirmDelete", { name: newest.name }),
                      )
                    )
                      return;
                    await working(newest.key, () =>
                      clear(
                        (backups ?? []).filter((b) => b.key === newest.key),
                        false,
                      ),
                    );
                  }}
                >
                  {t("backups.delete")}
                </button>
                <button
                  type="button"
                  className={button}
                  disabled={!!busy}
                  onClick={async () => {
                    if (
                      !window.confirm(
                        t("backups.confirm", { name: newest.name }),
                      )
                    )
                      return;
                    await working(newest.key, () => restore(copies));
                  }}
                >
                  {busy === newest.key
                    ? t("backups.restoring")
                    : t("backups.restore")}
                </button>
              </li>
            );
          })}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        {skills.length > SHOWN && (
          <button type="button" className={button} onClick={() => setAll(!all)}>
            {all
              ? t("backups.showFewer")
              : t("backups.showAll", { count: skills.length })}
          </button>
        )}
        {skills.length > 0 && (
          <button
            type="button"
            className={button}
            disabled={!!busy}
            onClick={async () => {
              if (!window.confirm(t("backups.confirmClear"))) return;
              await working("all", () => clear(backups ?? [], true));
            }}
          >
            {busy === "all" ? t("backups.clearing") : t("backups.clear")}
          </button>
        )}
      </div>
    </section>
  );
}

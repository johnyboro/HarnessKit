import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  type SyncFile,
  type SyncReport,
  setupName,
  thisMachine,
} from "@/lib/sync";
import { invokeOn, transport } from "@/lib/transport";
import { everywhere, failureMessage, useSyncStore } from "@/stores/sync-store";
import {
  button,
  ModeSelect,
  primary,
  ShareSelect,
  StatusChip,
  useOnMachine,
} from "./controls";
import { FileMachines } from "./machine-table";

type Review = {
  status: string;
  content?: string;
  local_sha256: string | null;
  incoming_sha256: string | null;
  merge_sha256?: string;
};

type Views = { mine: Review; shared?: Review; merge?: Review };

const COMPARABLE = [
  "local_change",
  "not_sent",
  "ready_to_apply",
  "needs_trust",
  "needs_review",
  "merge_ready",
  "conflict",
];

/** States where applying the shared version loses nothing made on a machine. */
const INCOMING = ["ready_to_apply", "needs_trust", "needs_review"];

/** Review one machine's copy; no `env` means the one being browsed. */
function reviewOn(
  env: string | undefined,
  file: SyncFile,
  kind: string,
  sha256?: string | null,
) {
  const request = {
    profile: file.library_profile,
    path: file.path,
    root: file.root,
    native_profile: file.native_profile,
    action: { kind, sha256 },
  };
  // The library is locked for each request, so wait behind the others.
  return useSyncStore
    .getState()
    .queued(() =>
      env
        ? invokeOn<Review>(env, "review_library_document", { request })
        : transport<Review>("review_library_document", { request }),
    );
}

/** After one machine settled on a version, bring the others waiting for it. */
async function applyElsewhere(key: string, done: string | undefined) {
  const failed: string[] = [];
  for (const machine of useSyncStore.getState().machines ?? []) {
    const file = machine.report.files.find((entry) => entry.key === key);
    if (machine.env === done || !file || !INCOMING.includes(file.status)) {
      continue;
    }
    try {
      const shown = await reviewOn(machine.env, file, "show_local");
      await reviewOn(machine.env, file, "apply", shown.incoming_sha256);
    } catch (failure) {
      failed.push(`${machine.name}: ${failureMessage(failure)}`);
    }
  }
  if (failed.length) throw new Error(failed.join("\n"));
}

function Version({ title, text }: { title: string; text: string }) {
  return (
    <div className="min-w-0">
      <p className="mb-1 text-xs font-medium text-muted-foreground">{title}</p>
      <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-2 text-[11px]">
        {text}
      </pre>
    </div>
  );
}

/** Both versions of a file side by side, with the choices between them. */
function Compare({
  file,
  env,
  machine,
}: {
  file: SyncFile;
  /** With all environments selected, the machine whose copy is reviewed. */
  env?: string;
  machine: string;
}) {
  const { t } = useTranslation("environments");
  const send = useSyncStore((s) => s.send);
  const [views, setViews] = useState<Views>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();

  const review = (kind: string, sha256?: string | null) =>
    reviewOn(env, file, kind, sha256);

  async function guarded(work: () => Promise<void>) {
    setBusy(true);
    setError(undefined);
    try {
      await work();
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setBusy(false);
    }
  }

  const open = () =>
    guarded(async () => {
      // One at a time: the library is locked for each request.
      const mine = await review("show_local");
      const shared = mine.incoming_sha256
        ? await review("show_incoming")
        : undefined;
      const merge =
        mine.status === "conflict"
          ? await review("show_merge").catch(() => undefined)
          : undefined;
      setViews({
        mine,
        shared,
        merge: merge?.status === "merge_ready" ? merge : undefined,
      });
    });

  const act = (kind: string, sha256: string | null | undefined) =>
    guarded(async () => {
      await review(kind, sha256);
      setViews(undefined);
      await send({ kind: "sync" });
      if (everywhere()) {
        await applyElsewhere(file.key, env);
        await send({ kind: "list" });
      }
    });

  if (!views) {
    return (
      <div className="space-y-1">
        <button
          type="button"
          className={button}
          disabled={busy}
          onClick={() => void open()}
        >
          {file.status === "not_sent"
            ? t("share.reviewToShare")
            : t("share.compare")}
        </button>
        {error && (
          <p role="alert" className="text-xs text-destructive">
            {error}
          </p>
        )}
      </div>
    );
  }

  const conflict = file.status === "conflict";
  const canShare = file.mode !== "subscribe";
  const { mine, shared, merge } = views;
  return (
    <div className="space-y-2">
      <div className="grid gap-2 lg:grid-cols-2">
        <Version
          title={t("share.mine", { machine })}
          text={mine.content ?? t("share.notOnMachine", { machine })}
        />
        <Version
          title={t("share.theirs")}
          text={shared?.content ?? t("share.nothingShared")}
        />
      </div>
      {merge && (
        <Version title={t("share.merged")} text={merge.content ?? ""} />
      )}
      <div className="flex flex-wrap gap-2">
        {shared && (
          <button
            type="button"
            className={primary}
            disabled={busy}
            onClick={() =>
              void act(conflict ? "use_shared" : "apply", mine.incoming_sha256)
            }
          >
            {t("share.useShared")}
          </button>
        )}
        {canShare && mine.local_sha256 && (
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() =>
              void act(conflict ? "use_mine" : "publish", mine.local_sha256)
            }
          >
            {t("share.shareMine")}
          </button>
        )}
        {merge?.merge_sha256 && (
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() => void act("apply_merge", merge.merge_sha256)}
          >
            {t("share.applyMerge")}
          </button>
        )}
        <button
          type="button"
          className={button}
          onClick={() => setViews(undefined)}
        >
          {t("share.hide")}
        </button>
      </div>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

/** Sharing and syncing for one settings, instruction or agent file. */
export function FileSync({
  file,
  report,
}: {
  file: SyncFile;
  report: SyncReport;
}) {
  const { t } = useTranslation("environments");
  const send = useSyncStore((s) => s.send);
  const setup = report.setups.find((entry) => entry.id === file.setup);
  const name = setupName(file.setup);
  const target = { setup: file.setup, path: file.path };
  const onMachine = useOnMachine(report);
  const machines = useSyncStore((s) => s.machines);
  // The copy to compare: this machine's if it is waiting, else the first that is.
  const waiting = everywhere()
    ? machines
        ?.map((machine) => ({
          env: machine.env,
          name: machine.name,
          file: machine.report.files.find((entry) => entry.key === file.key),
        }))
        .find((entry) => entry.file && COMPARABLE.includes(entry.file.status))
    : undefined;
  const reviewed = everywhere() ? waiting?.file : file;
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs">
        <StatusChip status={file.status} where={file.where} />
        <span className="flex flex-wrap items-center gap-2">
          {t("share.shareWith")}
          <ShareSelect
            label={t("share.shareWithFor", { name: file.path })}
            share={file.share}
            report={report}
            inherited={{ setup: name, own: file.own_share }}
            onChange={(share, machines) =>
              send({ kind: "share_file", ...target, share, machines })
            }
          />
        </span>
        {file.library_profile && setup && (
          <span className="flex items-center gap-2">
            {onMachine}
            <ModeSelect
              label={t("share.modeFor", { name: file.path })}
              value={file.own_mode}
              inherited={{ setup: name, mode: setup.mode }}
              onChange={(mode) =>
                send({ kind: "set_file_mode", ...target, mode })
              }
            />
          </span>
        )}
      </div>
      <FileMachines fileKey={file.key} />
      {file.error && (
        <p role="alert" className="text-xs text-destructive">
          {file.error}
        </p>
      )}
      {reviewed?.library_profile && COMPARABLE.includes(reviewed.status) && (
        <Compare
          key={`${reviewed.key}:${reviewed.status}:${waiting?.env}`}
          file={reviewed}
          env={waiting?.env}
          machine={
            waiting?.name ?? thisMachine(report) ?? t("share.thisComputer")
          }
        />
      )}
    </div>
  );
}

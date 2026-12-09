import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";
import { useServerInfo } from "@/lib/use-server-info";
import type { LibrarySnapshot, LocalRoot, Profile } from "./library-editor";
import type { LocalBinding } from "./local-sync";

type Identity = { id: string; name: string } | null;
export type Overview = {
  local: Identity;
  roots: LocalRoot[];
  library: LibrarySnapshot | null;
  bindings?: Record<string, LocalBinding>;
};

type Report = {
  status: string;
  policy: string;
  local_sha256: string | null;
  incoming_sha256: string | null;
  merge_sha256?: string;
  content?: string;
  automatic_publication_needs_trust?: boolean;
};
type Reconciliation = {
  fetched_revision: string;
  fetch_error?: string;
  profiles: {
    profile: string;
    pending_binding: boolean;
    documents?: Record<string, { Ok?: Report; Err?: string }>;
  }[];
};

type Mode = "untracked" | "subscribe" | "manual" | "automatic";
const MODES: Mode[] = ["untracked", "subscribe", "manual", "automatic"];

const button =
  "rounded-lg border border-border px-2.5 py-1 text-xs hover:bg-muted disabled:opacity-50";
const primary =
  "rounded-lg bg-primary px-2.5 py-1 text-xs text-primary-foreground disabled:opacity-50";
const field =
  "w-full rounded-lg border border-border bg-background px-3 py-2 text-sm outline-none focus:border-primary";

function message(failure: unknown): string {
  const text = String(failure);
  try {
    return (JSON.parse(text) as { message?: string }).message ?? text;
  } catch {
    return text;
  }
}

const HARNESS_LABEL: Record<string, string> = {
  codex: "Codex",
  opencode: "OpenCode",
  hermes: "Hermes",
};

/** Library profiles are an implementation detail: one per harness (and named
 *  Hermes profile), so the same file on two machines shares one identity. */
function profileName(root: LocalRoot["selector"]): string {
  const base = HARNESS_LABEL[root.harness] ?? root.harness;
  return root.native_profile ? `${base} · ${root.native_profile}` : base;
}

function rootKey(selector: LocalRoot["selector"]): string {
  return `${selector.harness}\u0000${selector.root}\u0000${selector.native_profile ?? ""}`;
}

const CHIP: Record<string, { text: string; tone: string }> = {
  current: { text: "inSync", tone: "ok" },
  applied: { text: "inSync", tone: "ok" },
  published: { text: "inSync", tone: "ok" },
  local_change: { text: "localChange", tone: "warn" },
  ready_to_apply: { text: "updateAvailable", tone: "info" },
  needs_trust: { text: "needsApproval", tone: "warn" },
  needs_review: { text: "needsApproval", tone: "warn" },
  merge_ready: { text: "mergeReady", tone: "info" },
  merged: { text: "inSync", tone: "ok" },
  conflict: { text: "conflict", tone: "bad" },
  missing_document: { text: "missingFile", tone: "muted" },
  nothing_to_share: { text: "nothingToShare", tone: "muted" },
  missing_root: { text: "missingRoot", tone: "muted" },
  withdrawn: { text: "withdrawn", tone: "muted" },
  untracked: { text: "notSynced", tone: "muted" },
};
const TONE: Record<string, string> = {
  ok: "bg-primary/15 text-primary",
  warn: "bg-amber-500/15 text-amber-700 dark:text-amber-400",
  info: "bg-sky-500/15 text-sky-700 dark:text-sky-400",
  bad: "bg-destructive/15 text-destructive",
  muted: "bg-muted text-muted-foreground",
};

function Chip({ status }: { status: string }) {
  const { t } = useTranslation("environments");
  const chip = CHIP[status] ?? { text: "unknown", tone: "muted" };
  return (
    <span
      className={`rounded-full px-2.5 py-0.5 text-xs font-medium ${TONE[chip.tone]}`}
    >
      {t(`synced.status.${chip.text}` as "synced.status.inSync")}
    </span>
  );
}

function ConnectLibrary({ onConnected }: { onConnected: () => void }) {
  const { t } = useTranslation("environments");
  const server = useServerInfo();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  return (
    <form
      className="max-w-xl space-y-3 rounded-xl border border-border bg-card p-5"
      onSubmit={async (event) => {
        event.preventDefault();
        const form = new FormData(event.currentTarget);
        setBusy(true);
        setError(undefined);
        try {
          const current = await transport<Overview>("environment_overview");
          if (!current.local) {
            await transport("setup_library", {
              setup: {
                kind: "initialize",
                name: String(form.get("name")).trim(),
              },
            });
          }
          await transport("setup_library", {
            setup: {
              kind: "connect",
              remote: String(form.get("remote")).trim(),
              branch: String(form.get("branch")).trim() || "main",
            },
          });
          onConnected();
        } catch (failure) {
          setError(message(failure));
        } finally {
          setBusy(false);
        }
      }}
    >
      <p className="text-sm text-muted-foreground">{t("synced.connectHelp")}</p>
      <label className="block space-y-1 text-sm">
        <span>{t("synced.remote")}</span>
        <input
          className={field}
          name="remote"
          required
          placeholder="https://github.com/you/harnesskit-library.git"
        />
      </label>
      <div className="grid grid-cols-2 gap-3">
        <label className="block space-y-1 text-sm">
          <span>{t("synced.branch")}</span>
          <input className={field} name="branch" defaultValue="main" />
        </label>
        <label className="block space-y-1 text-sm">
          <span>{t("synced.thisEnvironmentName")}</span>
          <input
            className={field}
            name="name"
            required
            defaultValue={server?.nodeName ?? ""}
            key={server?.nodeName}
          />
        </label>
      </div>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      <button type="submit" disabled={busy} className={primary}>
        {busy ? t("synced.connecting") : t("synced.connect")}
      </button>
    </form>
  );
}

type Row = {
  key: string;
  profileId: string;
  profile: Profile;
  root: LocalRoot["selector"];
  path: string;
  report?: Report;
  error?: string;
};

function FileRow({
  row,
  overview,
  refresh,
}: {
  row: Row;
  overview: Overview;
  refresh: () => Promise<void>;
}) {
  const { t } = useTranslation("environments");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [views, setViews] = useState<{
    mine?: string;
    shared?: string;
    merge?: string;
  }>();
  const { report } = row;
  const library = overview.library as LibrarySnapshot;
  const mode = (row.profile.documents?.[row.path] ??
    row.profile.policy ??
    library.manifest.default_policy ??
    "manual") as Mode;
  const binding = overview.bindings?.[row.profileId];

  const request = useCallback(
    (kind: string, sha256?: string) =>
      transport<Report>("review_library_document", {
        request: {
          profile: row.profileId,
          path: row.path,
          root: row.root.root,
          native_profile: row.root.native_profile,
          action: { kind, sha256 },
        },
      }),
    [row],
  );

  async function guarded(work: () => Promise<void>) {
    setBusy(true);
    setError(undefined);
    try {
      await work();
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }

  async function review() {
    await guarded(async () => {
      // One at a time: the library is locked per request, and a failure here
      // must be shown rather than reported as "nothing shared".
      const mine = await request("show_local");
      const shared =
        report?.incoming_sha256 || report?.status === "conflict"
          ? await request("show_incoming")
          : undefined;
      const merge =
        report?.status === "conflict"
          ? await request("show_merge").catch(() => undefined)
          : undefined;
      setViews({
        mine: mine.content,
        shared: shared?.content,
        merge: merge?.status === "merge_ready" ? merge.content : undefined,
      });
      setOpen(true);
    });
  }

  async function act(kind: string, sha256: string | null | undefined) {
    if (!sha256) return;
    await guarded(async () => {
      await request(kind, sha256);
      setOpen(false);
      setViews(undefined);
      await refresh();
    });
  }

  async function trust() {
    // Trust is a local decision for this one file; it is what lets sensitive
    // files (hooks, MCP, permissions) update without asking every time.
    await guarded(async () => {
      await transport("bind_library_profile", {
        binding: {
          profile: row.profileId,
          root: row.root.root,
          native_profile: row.root.native_profile,
          trusted_documents: Array.from(
            new Set([...(binding?.trusted_documents ?? []), row.path]),
          ),
          publish_documents: binding?.publish_documents ?? [],
          trusted_skills: binding?.trusted_skills ?? [],
        },
      });
      await refresh();
    });
  }

  async function changeMode(next: Mode) {
    await guarded(async () => {
      await transport("edit_library", {
        edit: {
          expected_revision: library.revision,
          change: {
            kind: "profile",
            id: row.profileId,
            name: row.profile.name,
            harness: row.profile.harness,
            policy: row.profile.policy ?? null,
            documents: Object.keys(row.profile.documents ?? {}),
            reasoning_effort: Boolean(
              row.profile.assets?.includes("codex_reasoning_effort"),
            ),
            document_policies: { [row.path]: next },
          },
        },
      });
      if (next === "automatic") {
        // Choosing Auto sync is the explicit grant to publish this file.
        await transport("bind_library_profile", {
          binding: {
            profile: row.profileId,
            root: row.root.root,
            native_profile: row.root.native_profile,
            trusted_documents: binding?.trusted_documents ?? [],
            publish_documents: Array.from(
              new Set([...(binding?.publish_documents ?? []), row.path]),
            ),
            trusted_skills: binding?.trusted_skills ?? [],
          },
        });
      }
      await refresh();
    });
  }

  const status = report?.status ?? "unknown";
  const publishable =
    status === "local_change" && (mode === "manual" || mode === "automatic");
  const applicable = ["ready_to_apply", "needs_trust", "needs_review"].includes(
    status,
  );

  return (
    <li className="space-y-3 px-4 py-3">
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium">{row.path}</p>
          <p className="truncate text-xs text-muted-foreground">
            {profileName(row.root)}
          </p>
        </div>
        {row.error ? (
          <span className="text-xs text-destructive" title={row.error}>
            {t("synced.error")}
          </span>
        ) : (
          <Chip status={status} />
        )}
        <select
          aria-label={t("synced.modeFor", { path: row.path })}
          value={mode}
          disabled={busy}
          onChange={(event) => void changeMode(event.target.value as Mode)}
          className="rounded-lg border border-border bg-background px-2 py-1 text-xs"
        >
          {MODES.map((value) => (
            <option key={value} value={value}>
              {t(`synced.mode.${value}` as "synced.mode.manual")}
            </option>
          ))}
        </select>
        {(publishable || applicable || status === "conflict") && (
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() => (open ? setOpen(false) : void review())}
          >
            {open ? t("synced.hide") : t("synced.review")}
          </button>
        )}
      </div>
      {open && views && (
        <div className="space-y-3">
          <div className="grid gap-3 md:grid-cols-2">
            <div>
              <p className="mb-1 text-xs font-medium text-muted-foreground">
                {t("synced.mine")}
              </p>
              <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">
                {views.mine ?? ""}
              </pre>
            </div>
            <div>
              <p className="mb-1 text-xs font-medium text-muted-foreground">
                {t("synced.shared")}
              </p>
              <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">
                {views.shared ?? t("synced.nothingShared")}
              </pre>
            </div>
          </div>
          {status === "conflict" && (
            <p className="text-xs text-muted-foreground">
              {t("synced.conflictHelp")}
            </p>
          )}
          {views.merge !== undefined && (
            <div>
              <p className="mb-1 text-xs font-medium text-muted-foreground">
                {t("synced.merged")}
              </p>
              <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">
                {views.merge}
              </pre>
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            {publishable && (
              <button
                type="button"
                className={primary}
                disabled={busy}
                onClick={() => void act("publish", report?.local_sha256)}
              >
                {t("synced.publish")}
              </button>
            )}
            {applicable && (
              <button
                type="button"
                className={primary}
                disabled={busy}
                onClick={() => void act("apply", report?.incoming_sha256)}
              >
                {t("synced.apply")}
              </button>
            )}
            {status === "conflict" && (
              <>
                <button
                  type="button"
                  className={primary}
                  disabled={busy}
                  onClick={() =>
                    void act("use_shared", report?.incoming_sha256)
                  }
                >
                  {t("synced.useShared")}
                </button>
                {(mode === "manual" || mode === "automatic") && (
                  <button
                    type="button"
                    className={button}
                    disabled={busy}
                    onClick={() => void act("use_mine", report?.local_sha256)}
                  >
                    {t("synced.useMine")}
                  </button>
                )}
              </>
            )}
            {status === "needs_trust" && (
              <button
                type="button"
                className={button}
                disabled={busy}
                onClick={() => void trust()}
              >
                {t("synced.alwaysTrust")}
              </button>
            )}
            {views.merge !== undefined && report?.merge_sha256 && (
              <button
                type="button"
                className={primary}
                disabled={busy}
                onClick={() => void act("apply_merge", report.merge_sha256)}
              >
                {t("synced.applyMerge")}
              </button>
            )}
          </div>
        </div>
      )}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </li>
  );
}

export function SyncedFiles() {
  const { t } = useTranslation("environments");
  const [overview, setOverview] = useState<Overview>();
  const [sync, setSync] = useState<Reconciliation>();
  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);
  const [error, setError] = useState<string>();
  const [tracking, setTracking] = useState<string>();

  const load = useCallback(async (runSync: boolean) => {
    setError(undefined);
    try {
      const next = await transport<Overview>("environment_overview");
      setOverview(next);
      // Show what is known right away; the Git fetch can take a moment.
      setLoading(false);
      if (next.library && next.local && runSync) {
        setSyncing(true);
        try {
          setSync(await transport<Reconciliation>("sync_library"));
          setOverview(await transport<Overview>("environment_overview"));
        } finally {
          setSyncing(false);
        }
      }
    } catch (failure) {
      setError(message(failure));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load(true);
  }, [load]);

  const library = overview?.library ?? null;
  const local = overview?.local ?? null;

  const rows = useMemo<Row[]>(() => {
    if (!library || !overview || !sync) return [];
    const out: Row[] = [];
    for (const entry of sync.profiles) {
      const binding = overview.bindings?.[entry.profile];
      const profile = library.manifest.profiles[entry.profile];
      if (!binding || !profile) continue;
      for (const [path, result] of Object.entries(entry.documents ?? {})) {
        out.push({
          key: `${entry.profile}:${path}`,
          profileId: entry.profile,
          profile,
          root: binding.selector,
          path,
          report: result.Ok,
          error: result.Err,
        });
      }
    }
    return out;
  }, [library, overview, sync]);

  /** Files that exist here, are supported, and are not synced yet. */
  const trackable = useMemo(() => {
    if (!overview || !library) return [];
    const synced = new Set(
      rows.map((r) => `${rootKey(r.root)}\u0000${r.path}`),
    );
    return overview.roots.flatMap((root) =>
      root.assets
        .filter((a) => a.trackable_document)
        .map((a) => ({
          root,
          path: a.relative_path.replaceAll("\\", "/"),
        }))
        .filter(
          (item) => !synced.has(`${rootKey(root.selector)}\u0000${item.path}`),
        ),
    );
  }, [overview, library, rows]);

  async function track(root: LocalRoot, path: string) {
    if (!library || !local) return;
    const id = `${rootKey(root.selector)}:${path}`;
    setTracking(id);
    setError(undefined);
    try {
      let snapshot = library;
      if (!snapshot.manifest.environments[local.id]) {
        snapshot = await transport<LibrarySnapshot>("edit_library", {
          edit: {
            expected_revision: snapshot.revision,
            change: { kind: "enroll_local" },
          },
        });
      }
      const name = profileName(root.selector);
      // Prefer the profile already bound to this folder: only one profile can
      // own a destination, whatever it happens to be called.
      const bound = Object.entries(overview?.bindings ?? {}).find(
        ([id, entry]) =>
          snapshot.manifest.profiles[id] &&
          rootKey(entry.selector) === rootKey(root.selector),
      )?.[0];
      const existing = Object.entries(snapshot.manifest.profiles).find(
        ([id, p]) =>
          bound
            ? id === bound
            : p.name === name && p.harness === root.selector.harness,
      );
      const documents = new Set(Object.keys(existing?.[1].documents ?? {}));
      documents.add(path);
      snapshot = await transport<LibrarySnapshot>("edit_library", {
        edit: {
          expected_revision: snapshot.revision,
          change: {
            kind: "profile",
            id: existing?.[0] ?? null,
            name,
            harness: root.selector.harness,
            policy: existing?.[1].policy ?? null,
            documents: Array.from(documents),
            reasoning_effort: Boolean(
              existing?.[1].assets?.includes("codex_reasoning_effort"),
            ),
          },
        },
      });
      const profileId =
        existing?.[0] ??
        Object.entries(snapshot.manifest.profiles).find(
          ([, p]) => p.name === name && p.harness === root.selector.harness,
        )?.[0];
      if (!profileId) throw new Error("The profile was not saved");
      const environment = snapshot.manifest.environments[local.id];
      if (!environment.profiles.includes(profileId)) {
        snapshot = await transport<LibrarySnapshot>(
          "update_environment_assignments",
          {
            change: {
              expected_revision: snapshot.revision,
              environment: local.id,
              profiles: [...environment.profiles, profileId],
              skill_groups: environment.skills?.groups ?? [],
            },
          },
        );
      }
      const binding = overview?.bindings?.[profileId];
      await transport("bind_library_profile", {
        binding: {
          profile: profileId,
          root: root.selector.root,
          native_profile: root.selector.native_profile,
          trusted_documents: binding?.trusted_documents ?? [],
          publish_documents: binding?.publish_documents ?? [],
          trusted_skills: binding?.trusted_skills ?? [],
        },
      });
      await load(true);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setTracking(undefined);
    }
  }

  if (loading) {
    return (
      <p role="status" className="text-sm text-muted-foreground">
        {t("loading")}
      </p>
    );
  }
  if (!library || !local) {
    return (
      <section className="space-y-3">
        <h2 className="text-lg font-semibold">{t("synced.title")}</h2>
        <ConnectLibrary onConnected={() => void load(true)} />
        {error && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}
      </section>
    );
  }

  return (
    <section className="space-y-4">
      <header className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <h2 className="text-lg font-semibold">{t("synced.title")}</h2>
          <p className="text-sm text-muted-foreground">
            {t("synced.connectedAs", {
              name: local.name,
              revision: library.revision.slice(0, 7),
            })}
          </p>
        </div>
        <button
          type="button"
          className="flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm hover:bg-muted disabled:opacity-50"
          disabled={syncing}
          onClick={() => void load(true)}
        >
          <RefreshCw
            size={14}
            aria-hidden="true"
            className={syncing ? "animate-spin" : undefined}
          />
          {syncing ? t("synced.syncing") : t("synced.syncNow")}
        </button>
      </header>
      {sync?.fetch_error && (
        <p className="rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-700 dark:text-amber-400">
          {t("synced.offline")}
        </p>
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      {rows.length > 0 ? (
        <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-card">
          {rows.map((row) => (
            <FileRow
              key={row.key}
              row={row}
              overview={overview as Overview}
              refresh={() => load(true)}
            />
          ))}
        </ul>
      ) : (
        <p className="text-sm text-muted-foreground">{t("synced.empty")}</p>
      )}
      {trackable.length > 0 && (
        <div className="space-y-2">
          <h3 className="text-sm font-medium">{t("synced.trackTitle")}</h3>
          <p className="text-xs text-muted-foreground">
            {t("synced.trackHelp")}
          </p>
          <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-card">
            {trackable.map(({ root, path }) => {
              const id = `${rootKey(root.selector)}:${path}`;
              return (
                <li key={id} className="flex items-center gap-3 px-4 py-2.5">
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-sm">{path}</p>
                    <p className="truncate text-xs text-muted-foreground">
                      {profileName(root.selector)}
                    </p>
                  </div>
                  <button
                    type="button"
                    className={button}
                    disabled={tracking !== undefined}
                    onClick={() => void track(root, path)}
                  >
                    {tracking === id ? t("synced.tracking") : t("synced.track")}
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </section>
  );
}

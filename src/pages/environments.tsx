import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { AssignmentHistory } from "@/components/environments/assignment-history";
import { DocumentReview } from "@/components/environments/document-review";
import { EnvironmentList } from "@/components/environments/environment-list";
import {
  LibraryEditor,
  type LibrarySnapshot,
  type LocalRoot,
} from "@/components/environments/library-editor";
import {
  type LocalBinding,
  LocalSync,
} from "@/components/environments/local-sync";
import { PeerStatusPanel } from "@/components/environments/peer-status";
import {
  type RegisteredRoot,
  RootRegistry,
} from "@/components/environments/root-registry";
import { SyncedFiles } from "@/components/environments/synced-files";
import { ALL_TARGET, getEnvironmentTarget } from "@/lib/environment-target";
import { transport } from "@/lib/transport";

type EnvironmentOverview = {
  local: { id: string; name: string } | null;
  roots: LocalRoot[];
  library: LibrarySnapshot | null;
  bindings?: Record<string, LocalBinding>;
  registered_roots?: RegisteredRoot[];
};

const card = "space-y-3 rounded-xl border border-border bg-card p-5";

function SetupForm({
  kind,
  saved,
}: {
  kind: "initialize" | "connect";
  saved: (overview: EnvironmentOverview) => void;
}) {
  const { t } = useTranslation("environments");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const field = "rounded-lg border border-border bg-background px-2 py-1";
  return (
    <form
      className="space-y-2 text-sm"
      onSubmit={async (event) => {
        event.preventDefault();
        const input = new FormData(event.currentTarget);
        setBusy(true);
        setError(undefined);
        const setup =
          kind === "initialize"
            ? { kind, name: String(input.get("name")).trim() }
            : {
                kind,
                remote: String(input.get("remote")).trim(),
                branch: String(input.get("branch")).trim(),
              };
        try {
          saved(
            await transport<EnvironmentOverview>("setup_library", { setup }),
          );
        } catch (failure) {
          setError(String(failure));
        } finally {
          setBusy(false);
        }
      }}
    >
      <fieldset disabled={busy} className="space-y-2">
        <legend className="sr-only">
          {kind === "initialize"
            ? t("initializeIdentity")
            : t("connectLibrary")}
        </legend>
        {kind === "initialize" ? (
          <label className="flex flex-col gap-1">
            {t("environmentName")}
            <input className={field} name="name" required />
          </label>
        ) : (
          <>
            <label className="flex flex-col gap-1">
              {t("libraryRemote")}
              <input className={field} name="remote" required />
            </label>
            <label className="flex flex-col gap-1">
              {t("libraryBranch")}
              <input
                className={field}
                name="branch"
                defaultValue="main"
                required
              />
            </label>
          </>
        )}
        <button
          type="submit"
          className="rounded-lg border border-border px-3 py-1.5 hover:bg-muted"
        >
          {kind === "initialize"
            ? t("initializeIdentity")
            : t("connectLibrary")}
        </button>
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </form>
  );
}

function AssignmentEditor({
  library,
  environment,
  saved,
}: {
  library: LibrarySnapshot;
  environment: string;
  saved: (library: LibrarySnapshot) => void;
}) {
  const { t } = useTranslation("environments");
  const current = library.manifest.environments[environment];
  const [profiles, setProfiles] = useState(current.profiles);
  const [groups, setGroups] = useState(current.skills?.groups ?? []);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();

  function toggle(selection: string[], id: string, checked: boolean) {
    return checked
      ? [...selection, id]
      : selection.filter((item) => item !== id);
  }

  async function save() {
    setSaving(true);
    setError(undefined);
    try {
      saved(
        await transport<LibrarySnapshot>("update_environment_assignments", {
          change: {
            expected_revision: library.revision,
            environment,
            profiles,
            skill_groups: groups,
          },
        }),
      );
    } catch (failure) {
      setError(String(failure));
    } finally {
      setSaving(false);
    }
  }

  const profileOptions = Object.entries(library.manifest.profiles);
  const groupOptions = Object.entries(library.manifest.skill_groups ?? {});
  return (
    <details className="space-y-3 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t("editAssignments")}
      </summary>
      <fieldset disabled={saving} className="space-y-3">
        <legend className="sr-only">{t("editAssignments")}</legend>
        <p className="font-medium">{t("profiles")}</p>
        {profileOptions.map(([id, profile]) => (
          <label key={id} className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={profiles.includes(id)}
              onChange={(event) =>
                setProfiles(toggle(profiles, id, event.target.checked))
              }
            />
            {profile.name} · {profile.harness}
          </label>
        ))}
        <p className="font-medium">{t("skillGroups")}</p>
        {groupOptions.map(([id, group]) => (
          <label key={id} className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={groups.includes(id)}
              onChange={(event) =>
                setGroups(toggle(groups, id, event.target.checked))
              }
            />
            {group.name}
          </label>
        ))}
        {groupOptions.length === 0 && <p>{t("noGroups")}</p>}
        <button
          type="button"
          className="rounded-lg bg-primary px-3 py-2 text-primary-foreground disabled:opacity-60"
          onClick={() => void save()}
        >
          {saving ? t("publishing") : t("publishAssignments")}
        </button>
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

export function SharedLibrary() {
  const { t } = useTranslation("environments");
  const [overview, setOverview] = useState<EnvironmentOverview>();
  const [error, setError] = useState<string>();
  const [selected, setSelected] = useState("");
  const [reload, setReload] = useState(0);

  // biome-ignore lint/correctness/useExhaustiveDependencies: Reload intentionally starts a new read.
  useEffect(() => {
    let active = true;
    transport<EnvironmentOverview>("environment_overview").then(
      (result) => {
        if (active) setOverview(result);
      },
      (failure: unknown) => {
        if (active) setError(String(failure));
      },
    );
    return () => {
      active = false;
    };
  }, [reload]);

  const library = overview?.library;
  const environments = library?.manifest.environments ?? {};
  const ids = Object.keys(environments);
  const selectedId =
    (environments[selected] && selected) ||
    (overview?.local && environments[overview.local.id] && overview.local.id) ||
    ids[0] ||
    "";
  const environment = environments[selectedId];
  const documents =
    library && overview && selectedId === overview.local?.id
      ? Array.from(new Set(environment.profiles)).flatMap((id) => {
          const profile = library.manifest.profiles[id];
          return overview.roots
            .filter(({ selector }) => selector.harness === profile.harness)
            .flatMap(({ selector }) =>
              Object.keys(profile.documents ?? {}).map((path) => ({
                id: JSON.stringify([
                  id,
                  path,
                  selector.root,
                  selector.native_profile,
                ]),
                profile: id,
                profileName: profile.name,
                path,
                root: selector.root,
                nativeProfile: selector.native_profile,
              })),
            );
        })
      : [];

  return (
    <div className="space-y-4">
      <header className="flex items-start justify-between gap-4">
        <div>
          <p className="text-sm text-muted-foreground">
            {t("library.description")}
          </p>
        </div>
        <button
          type="button"
          className="flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm hover:bg-muted"
          onClick={() => {
            setOverview(undefined);
            setError(undefined);
            setReload((count) => count + 1);
          }}
        >
          <RefreshCw size={14} aria-hidden="true" />
          {t("reload")}
        </button>
      </header>
      {error && <p role="alert">{error}</p>}
      {!overview && !error && <p role="status">{t("loading")}</p>}
      {overview && (
        <div className="grid gap-4 lg:grid-cols-2">
          <section className={card}>
            <h2 className="font-semibold">{t("local")}</h2>
            <p className="text-sm text-muted-foreground">
              {overview.local?.name ?? t("noIdentity")}
            </p>
            {!overview.local && (
              <SetupForm kind="initialize" saved={setOverview} />
            )}
            <RootRegistry
              roots={overview.registered_roots ?? []}
              change={async (setup) => {
                setOverview(
                  await transport<EnvironmentOverview>("setup_library", {
                    setup,
                  }),
                );
              }}
            />
            {overview.roots.length === 0 && <p>{t("noRoots")}</p>}
            {overview.roots.map(({ selector, path, assets }) => (
              <details
                key={`${selector.harness}:${path}`}
                className="rounded-lg border border-border p-3 text-sm"
              >
                <summary className="cursor-pointer">
                  {selector.harness} · {selector.root}
                  {selector.native_profile && ` · ${selector.native_profile}`}
                </summary>
                <p className="break-all font-mono text-xs text-muted-foreground">
                  {path}
                </p>
                <p>{t("candidates", { count: assets.length })}</p>
                <ul className="space-y-1">
                  {assets.map((asset) => (
                    <li key={asset.relative_path} className="break-all">
                      {asset.relative_path}
                    </li>
                  ))}
                </ul>
              </details>
            ))}
          </section>
          <section className={card}>
            <h2 className="font-semibold">{t("desired")}</h2>
            {!library ? (
              <>
                <p>{t("noLibrary")}</p>
                <SetupForm kind="connect" saved={setOverview} />
              </>
            ) : (
              <>
                <p className="text-sm text-muted-foreground">
                  {t("revision")}:{" "}
                  <code title={library.revision}>
                    {library.revision.slice(0, 12)}
                  </code>
                </p>
                {ids.length === 0 && <p>{t("noEnvironments")}</p>}
                {environment && (
                  <>
                    <label className="flex items-center gap-2 text-sm">
                      {t("select")}
                      <select
                        className="rounded-lg border border-border bg-background px-2 py-1"
                        value={selectedId}
                        onChange={(event) => setSelected(event.target.value)}
                      >
                        {ids.map((id) => (
                          <option key={id} value={id}>
                            {environments[id].name}
                          </option>
                        ))}
                      </select>
                    </label>
                    {selectedId === overview.local?.id ? (
                      <p className="text-sm text-muted-foreground">
                        {t("localState")}
                      </p>
                    ) : (
                      <PeerStatusPanel
                        key={selectedId}
                        environment={selectedId}
                        library={library.manifest.id}
                      />
                    )}
                    {environment.profiles.length === 0 && (
                      <p>{t("noProfiles")}</p>
                    )}
                    <ul className="space-y-2 text-sm">
                      {Array.from(new Set(environment.profiles)).map((id) => {
                        const profile = library.manifest.profiles[id];
                        return (
                          <li
                            key={id}
                            className="rounded-lg border border-border p-3"
                          >
                            {profile.name} · {profile.harness}
                          </li>
                        );
                      })}
                    </ul>
                    {(environment.skills?.groups ?? []).map((id) => (
                      <p key={id} className="text-sm">
                        {t("skillGroup")}:{" "}
                        {library.manifest.skill_groups?.[id]?.name}
                      </p>
                    ))}
                    <AssignmentEditor
                      key={`${library.revision}:${selectedId}`}
                      library={library}
                      environment={selectedId}
                      saved={(updated) =>
                        setOverview(
                          (current) =>
                            current && { ...current, library: updated },
                        )
                      }
                    />
                    <DocumentReview
                      key={`${selectedId}:${library.revision}`}
                      choices={documents}
                    />
                    {selectedId === overview.local?.id && (
                      <LocalSync
                        assigned={environment.profiles}
                        profiles={library.manifest.profiles}
                        roots={overview.roots}
                        bindings={overview.bindings ?? {}}
                        saved={(binding) =>
                          setOverview(
                            (current) =>
                              current && {
                                ...current,
                                bindings: {
                                  ...current.bindings,
                                  [binding.profile]: binding,
                                },
                              },
                          )
                        }
                      />
                    )}
                  </>
                )}
                <AssignmentHistory key={library.revision} />
                <LibraryEditor
                  key={library.revision}
                  library={library}
                  roots={overview.roots}
                  localId={overview.local?.id}
                  saved={(updated) =>
                    setOverview(
                      (current) => current && { ...current, library: updated },
                    )
                  }
                />
              </>
            )}
          </section>
        </div>
      )}
    </div>
  );
}

export default function EnvironmentsPage() {
  const { t } = useTranslation("environments");
  const { t: navigation } = useTranslation("navigation");
  const all = getEnvironmentTarget() === ALL_TARGET;
  return (
    <div className="space-y-8 p-6">
      <header>
        <h1 className="text-2xl font-semibold">{navigation("environments")}</h1>
        <p className="text-sm text-muted-foreground">{t("description")}</p>
      </header>
      <EnvironmentList />
      {all ? (
        <p className="text-sm text-muted-foreground">{t("library.pickOne")}</p>
      ) : (
        <>
          <SyncedFiles />
          <details className="rounded-xl border border-border p-4">
            <summary className="cursor-pointer text-sm font-medium">
              {t("library.title")}
            </summary>
            <div className="mt-4">
              <SharedLibrary />
            </div>
          </details>
        </>
      )}
    </div>
  );
}

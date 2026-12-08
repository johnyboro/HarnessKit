import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";

type EnvironmentOverview = {
  local: { id: string; name: string } | null;
  roots: {
    selector: {
      harness: string;
      root: string;
      native_profile: string | null;
    };
    path: string;
    assets: { kind: string; relative_path: string }[];
  }[];
  library: {
    revision: string;
    manifest: {
      profiles: Record<string, { name: string; harness: string }>;
      environments: Record<string, { name: string; profiles: string[] }>;
    };
  } | null;
};

const card = "space-y-3 rounded-xl border border-border bg-card p-5";

export default function EnvironmentsPage() {
  const { t } = useTranslation("environments");
  const { t: navigation } = useTranslation("navigation");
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

  return (
    <div className="space-y-5 p-6">
      <header className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-2xl font-semibold">
            {navigation("environments")}
          </h1>
          <p className="text-sm text-muted-foreground">{t("description")}</p>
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
              <p>{t("noLibrary")}</p>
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
                    <p className="text-sm text-muted-foreground">
                      {t(
                        selectedId === overview.local?.id
                          ? "localState"
                          : "remoteState",
                      )}
                    </p>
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
                  </>
                )}
              </>
            )}
          </section>
        </div>
      )}
    </div>
  );
}

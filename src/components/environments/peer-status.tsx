import { useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";

type PeerStatus = {
  node_name: string;
  observed_at: string;
  environment: { id: string } | null;
  library_id: string | null;
  roots: { harness: string; root: string; native_profile: string | null }[];
  accepted_revision: string | null;
  last_sync: {
    completed_at: string;
    fetched_revision: string;
    offline: boolean;
    profiles: {
      profile: string;
      current: number;
      pending: number;
      conflicts: number;
      errors: number;
    }[];
  } | null;
};

export function PeerStatusPanel({
  environment,
  library,
}: {
  environment: string;
  library?: string;
}) {
  const { t } = useTranslation("environments");
  const [status, setStatus] = useState<PeerStatus>();
  const [error, setError] = useState<string>();
  const [loading, setLoading] = useState(false);
  const field = "rounded-lg border border-border bg-background px-2 py-1";
  return (
    <>
      {!status && (
        <p className="text-sm text-muted-foreground">{t("remoteState")}</p>
      )}
      <details className="space-y-3 rounded-lg border border-border p-3 text-sm">
        <summary className="cursor-pointer font-medium">
          {t("peerStatus")}
        </summary>
        <form
          className="space-y-2"
          onSubmit={async (event) => {
            event.preventDefault();
            const form = event.currentTarget;
            const values = new FormData(form);
            const token = String(values.get("peerToken")).trim();
            const tokenInput = form.elements.namedItem("peerToken");
            if (tokenInput instanceof HTMLInputElement) tokenInput.value = "";
            setStatus(undefined);
            setError(undefined);
            setLoading(true);
            try {
              const result = await transport<PeerStatus>("query_peer_status", {
                query: { url: String(values.get("peerUrl")).trim(), token },
              });
              if (
                result.environment?.id !== environment ||
                (library && result.library_id !== library)
              ) {
                setError(t("peerMismatch"));
                return;
              }
              setStatus(result);
            } catch (failure) {
              setError(String(failure));
            } finally {
              setLoading(false);
            }
          }}
        >
          <fieldset disabled={loading} className="space-y-2">
            <legend className="sr-only">{t("peerStatus")}</legend>
            <label className="flex flex-col gap-1">
              {t("peerUrl")}
              <input type="url" name="peerUrl" className={field} required />
            </label>
            <label className="flex flex-col gap-1">
              {t("peerToken")}
              <input
                type="password"
                name="peerToken"
                className={field}
                autoComplete="off"
                required
              />
            </label>
            <button
              type="submit"
              className="rounded-lg border border-border px-3 py-1.5 hover:bg-muted"
            >
              {t("queryPeer")}
            </button>
          </fieldset>
        </form>
        {error && <p role="alert">{error}</p>}
        {status && (
          <div className="space-y-1" aria-live="polite">
            <p>
              {t("peerObserved", {
                name: status.node_name,
                time: new Date(status.observed_at).toLocaleString(),
              })}
            </p>
            {status.roots.map(({ harness, root, native_profile }) => (
              <p key={`${harness}:${root}:${native_profile}`}>
                {harness} · {root}
                {native_profile && ` / ${native_profile}`}
              </p>
            ))}
            {status.last_sync ? (
              <>
                <p>
                  {t("peerLastSync", {
                    time: new Date(
                      status.last_sync.completed_at,
                    ).toLocaleString(),
                  })}
                </p>
                {status.last_sync.offline && <p>{t("peerWasOffline")}</p>}
                {status.accepted_revision !==
                  status.last_sync.fetched_revision && (
                  <p>{t("peerStaleReport")}</p>
                )}
                {status.last_sync.profiles.map(
                  ({ profile, current, pending, conflicts, errors }) => (
                    <p key={profile}>
                      {t("peerProfileCounts", {
                        current,
                        pending,
                        conflicts,
                        errors,
                      })}
                    </p>
                  ),
                )}
              </>
            ) : (
              <p>{t("peerNoSync")}</p>
            )}
          </div>
        )}
      </details>
    </>
  );
}

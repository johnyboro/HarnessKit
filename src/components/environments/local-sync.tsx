import { useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";
import type { LocalRoot, Profile } from "./library-editor";
import { SkillReview } from "./skill-review";

type Selector = LocalRoot["selector"];
export type LocalBinding = {
  modes?: Record<string, "untracked" | "subscribe" | "manual" | "automatic">;
  profile: string;
  selector: Selector;
  trusted_documents?: string[];
  publish_documents?: string[];
  trusted_skills?: { repository: string; path: string }[];
};

type ResultStatus = {
  Ok?: { status: string; automatic_publication_needs_trust?: boolean };
  Err?: string;
};
type SyncResult = {
  fetch_error?: string;
  profiles: {
    profile: string;
    pending_binding: boolean;
    preference?: ResultStatus;
    documents?: Record<string, ResultStatus>;
    skills?: {
      Ok?: {
        items: {
          skill: { path: string; repository: string };
          status: string;
        }[];
      };
      Err?: string;
    };
  }[];
};

const field = "rounded-lg border border-border bg-background px-2 py-1";
const button = "rounded-lg border border-border px-3 py-1.5 hover:bg-muted";

function BindingForm({
  profileId,
  profile,
  roots,
  binding,
  saved,
}: {
  profileId: string;
  profile: Profile;
  roots: LocalRoot[];
  binding?: LocalBinding;
  saved: (binding: LocalBinding) => void;
}) {
  const { t } = useTranslation("environments");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const rootOptions = new Map<string, Selector>();
  const choiceKey = (selector: Selector) =>
    `${selector.root}:${selector.native_profile ?? ""}`;
  for (const { selector } of roots) {
    if (selector.harness === profile.harness)
      rootOptions.set(choiceKey(selector), selector);
  }
  if (binding) rootOptions.set(choiceKey(binding.selector), binding.selector);
  if (!rootOptions.size) {
    const root = {
      harness: profile.harness,
      root: "default",
      native_profile: profile.harness === "hermes" ? "default" : null,
    };
    rootOptions.set(choiceKey(root), root);
  }
  const paths = Object.keys(profile.documents ?? {});
  return (
    <form
      className="space-y-2"
      onSubmit={async (event) => {
        event.preventDefault();
        const values = new FormData(event.currentTarget);
        const root = rootOptions.get(String(values.get("root")));
        if (!root) return;
        setBusy(true);
        setError(undefined);
        try {
          saved(
            await transport<LocalBinding>("bind_library_profile", {
              binding: {
                profile: profileId,
                root: root.root,
                native_profile: root.native_profile,
                trusted_documents: values.getAll("download"),
                publish_documents: values.getAll("publish"),
                trusted_skills: binding?.trusted_skills ?? [],
              },
            }),
          );
        } catch (failure) {
          setError(String(failure));
        } finally {
          setBusy(false);
        }
      }}
    >
      <fieldset disabled={busy} className="space-y-2">
        <legend className="sr-only">{t("binding")}</legend>
        <label className="flex flex-col gap-1">
          {t("localRoot")}
          <select
            className={field}
            name="root"
            defaultValue={binding && choiceKey(binding.selector)}
          >
            {Array.from(rootOptions, ([key, root]) => (
              <option key={key} value={key}>
                {root.root}
                {root.native_profile && ` / ${root.native_profile}`}
              </option>
            ))}
          </select>
        </label>
        {paths.length > 0 && (
          <p className="text-muted-foreground">{t("trustDescription")}</p>
        )}
        {paths.map((path) => (
          <fieldset
            key={path}
            className="space-y-1 rounded-lg border border-border p-2"
          >
            <legend>
              <code>{path}</code>
            </legend>
            <label className="flex gap-2">
              <input
                type="checkbox"
                name="download"
                value={path}
                defaultChecked={binding?.trusted_documents?.includes(path)}
              />
              {t("trustDownload")}
            </label>
            <label className="flex gap-2">
              <input
                type="checkbox"
                name="publish"
                value={path}
                defaultChecked={binding?.publish_documents?.includes(path)}
              />
              {t("trustPublish")}
            </label>
          </fieldset>
        ))}
        <button type="submit" className={button}>
          {t("saveBinding")}
        </button>
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </form>
  );
}

export function LocalSync({
  assigned,
  profiles,
  roots,
  bindings,
  saved,
}: {
  assigned: string[];
  profiles: Record<string, Profile>;
  roots: LocalRoot[];
  bindings: Record<string, LocalBinding>;
  saved: (binding: LocalBinding) => void;
}) {
  const { t } = useTranslation("environments");
  const [selected, setSelected] = useState("");
  const [result, setResult] = useState<SyncResult>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const profile = assigned.includes(selected) ? selected : assigned[0];
  if (!profile) return null;

  async function sync() {
    setBusy(true);
    setResult(undefined);
    setError(undefined);
    try {
      setResult(await transport<SyncResult>("sync_library"));
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="space-y-3 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">{t("localSync")}</summary>
      <label className="flex flex-col gap-1">
        {t("profile")}
        <select
          className={field}
          value={profile}
          onChange={(event) => setSelected(event.target.value)}
        >
          {Array.from(new Set(assigned)).map((id) => (
            <option key={id} value={id}>
              {profiles[id].name}
            </option>
          ))}
        </select>
      </label>
      <BindingForm
        key={profile}
        profileId={profile}
        profile={profiles[profile]}
        roots={roots}
        binding={bindings[profile]}
        saved={saved}
      />
      {bindings[profile] && (
        <SkillReview
          key={`${profile}:${bindings[profile].selector.root}:${bindings[profile].selector.native_profile ?? ""}`}
          binding={bindings[profile]}
        />
      )}
      <button
        type="button"
        className={button}
        disabled={busy}
        onClick={() => void sync()}
      >
        {t("syncNow")}
      </button>
      {error && <p role="alert">{error}</p>}
      {result && (
        <div className="space-y-2" aria-live="polite">
          {result.fetch_error && <p>{result.fetch_error}</p>}
          {result.profiles.map((entry) => (
            <div
              key={entry.profile}
              className="rounded-lg border border-border p-2"
            >
              <p className="font-medium">
                {profiles[entry.profile]?.name ?? entry.profile}
              </p>
              {entry.pending_binding && <p>{t("pendingBinding")}</p>}
              {entry.preference && (
                <p>
                  {t("reasoningEffort")}:{" "}
                  {entry.preference.Ok?.status.replaceAll("_", " ") ??
                    entry.preference.Err}
                </p>
              )}
              {Object.entries(entry.documents ?? {}).map(([path, value]) => (
                <p key={path}>
                  <code>{path}</code>:{" "}
                  {value.Ok?.status.replaceAll("_", " ") ?? value.Err}
                  {value.Ok?.automatic_publication_needs_trust &&
                    ` · ${t("publishTrustRequired")}`}
                </p>
              ))}
              {entry.skills?.Err && <p>{entry.skills.Err}</p>}
              {entry.skills?.Ok?.items.map((item) => (
                <p key={`${item.skill.repository}#${item.skill.path}`}>
                  <code>{item.skill.path}</code>:{" "}
                  {item.status.replaceAll("_", " ")}
                </p>
              ))}
            </div>
          ))}
        </div>
      )}
    </details>
  );
}

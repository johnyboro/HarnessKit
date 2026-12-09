import { useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";

type Member = { repository: string; path: string };
type Group = { name: string; members?: Member[] };
export type Profile = {
  name: string;
  harness: string;
  policy?: string;
  assets?: string[];
  asset_policies?: Record<string, string>;
  documents?: Record<string, string | null>;
};

export type LibrarySnapshot = {
  revision: string;
  manifest: {
    id?: string;
    profiles: Record<string, Profile>;
    environments: Record<
      string,
      { name: string; profiles: string[]; skills?: { groups?: string[] } }
    >;
    skill_groups?: Record<string, Group>;
    default_policy?: string;
  };
};

export type LocalRoot = {
  selector: { harness: string; root: string; native_profile: string | null };
  path: string;
  assets: {
    kind: string;
    relative_path: string;
    trackable_document?: boolean;
  }[];
};

const field = "min-w-0 rounded-lg border border-border bg-background px-2 py-1";
const button = "rounded-lg border border-border px-3 py-1.5 hover:bg-muted";

function ModeSelect({
  name,
  label,
  value,
  inherit = true,
}: {
  name: string;
  label: string;
  value?: string | null;
  inherit?: boolean;
}) {
  const { t } = useTranslation("environments");
  return (
    <select
      className={field}
      name={name}
      aria-label={label}
      defaultValue={value ?? (inherit ? "" : "manual")}
    >
      {inherit && <option value="">{t("inheritMode")}</option>}
      <option value="untracked">{t("modeUntracked")}</option>
      <option value="subscribe">{t("modeSubscribe")}</option>
      <option value="manual">{t("modeManual")}</option>
      <option value="automatic">{t("modeAutomatic")}</option>
    </select>
  );
}

export function LibraryEditor({
  library,
  roots,
  localId,
  saved,
}: {
  library: LibrarySnapshot;
  roots: LocalRoot[];
  localId?: string;
  saved: (library: LibrarySnapshot) => void;
}) {
  const { t } = useTranslation("environments");
  const [kind, setKind] = useState("profile");
  const [id, setId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const groups = library.manifest.skill_groups ?? {};
  const options = kind === "profile" ? library.manifest.profiles : groups;

  async function save(change: Record<string, unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      saved(
        await transport<LibrarySnapshot>("edit_library", {
          edit: { expected_revision: library.revision, change },
        }),
      );
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="space-y-3 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t("manageLibrary")}
      </summary>
      <fieldset disabled={busy} className="space-y-3">
        <legend className="sr-only">{t("libraryEditor")}</legend>
        {localId && !library.manifest.environments[localId] && (
          <button
            type="button"
            className={button}
            onClick={() => void save({ kind: "enroll_local" })}
          >
            {t("enrollLocal")}
          </button>
        )}
        <div className="flex flex-wrap gap-2">
          <select
            className={field}
            aria-label={t("libraryItemType")}
            value={kind}
            onChange={(event) => {
              setKind(event.target.value);
              setId("");
            }}
          >
            <option value="profile">{t("profile")}</option>
            <option value="skill_group">{t("skillGroup")}</option>
            <option value="default_policy">{t("libraryMode")}</option>
          </select>
          {kind !== "default_policy" && (
            <select
              className={field}
              aria-label={t("libraryItem")}
              value={id}
              onChange={(event) => setId(event.target.value)}
            >
              <option value="">{t("newItem")}</option>
              {Object.entries(options).map(([id, entry]) => (
                <option key={id} value={id}>
                  {entry.name}
                </option>
              ))}
            </select>
          )}
        </div>
        {kind === "profile" ? (
          <ProfileEditor
            key={id}
            id={id}
            profile={library.manifest.profiles[id]}
            roots={roots}
            save={save}
          />
        ) : kind === "skill_group" ? (
          <GroupEditor key={id} id={id} group={groups[id]} save={save} />
        ) : (
          <form
            className="flex flex-wrap gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              const values = new FormData(event.currentTarget);
              void save({
                kind: "default_policy",
                policy: values.get("policy"),
              });
            }}
          >
            <ModeSelect
              name="policy"
              label={t("libraryMode")}
              value={library.manifest.default_policy}
              inherit={false}
            />
            <button type="submit" className={button}>
              {t("publishLibraryItem")}
            </button>
          </form>
        )}
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

function ProfileEditor({
  id,
  profile,
  roots,
  save,
}: {
  id: string;
  profile?: Profile;
  roots: LocalRoot[];
  save: (change: Record<string, unknown>) => void;
}) {
  const { t } = useTranslation("environments");
  const [harness, setHarness] = useState(profile?.harness ?? "codex");
  const candidates = Array.from(
    new Set([
      ...Object.keys(profile?.documents ?? {}),
      ...roots
        .filter((root) => root.selector.harness === harness)
        .flatMap((root) => root.assets)
        .filter((asset) => asset.trackable_document)
        .map((asset) => asset.relative_path.replaceAll("\\", "/")),
    ]),
  ).sort();
  return (
    <form
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault();
        const values = new FormData(event.currentTarget);
        const extra = String(values.get("extra")).trim();
        const documents = values.getAll("document").map(String);
        if (extra) documents.push(extra);
        const effort = harness === "codex" && values.has("effort");
        const effortMode = values.get("effortMode");
        save({
          kind: "profile",
          id: id || null,
          name: values.get("name"),
          harness,
          policy: values.get("policy") || null,
          documents,
          reasoning_effort: effort,
          document_policies: Object.fromEntries(
            documents.map((path) => [path, values.get(`mode:${path}`) || null]),
          ),
          asset_policies:
            effort && effortMode ? { codex_reasoning_effort: effortMode } : {},
        });
      }}
    >
      <label className="flex flex-col gap-1">
        {t("itemName")}
        <input
          className={field}
          name="name"
          defaultValue={profile?.name}
          required
        />
      </label>
      <label className="flex flex-col gap-1">
        {t("harness")}
        <select
          className={field}
          value={harness}
          disabled={!!profile}
          onChange={(event) => setHarness(event.target.value)}
        >
          <option value="codex">Codex</option>
          <option value="opencode">OpenCode</option>
          <option value="hermes">Hermes</option>
        </select>
      </label>
      <label className="flex flex-col gap-1">
        {t("profilePolicy")}
        <ModeSelect
          name="policy"
          label={t("profilePolicy")}
          value={profile?.policy}
        />
      </label>
      {harness === "codex" && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <label className="flex gap-2">
            <input
              type="checkbox"
              name="effort"
              defaultChecked={profile?.assets?.includes(
                "codex_reasoning_effort",
              )}
            />
            {t("reasoningEffort")}
          </label>
          <ModeSelect
            name="effortMode"
            label={t("assetMode", { path: t("reasoningEffort") })}
            value={profile?.asset_policies?.codex_reasoning_effort}
          />
        </div>
      )}
      {candidates.map((path) => (
        <div
          key={`${harness}:${path}`}
          className="flex flex-wrap items-center justify-between gap-2"
        >
          <label className="flex gap-2">
            <input
              type="checkbox"
              name="document"
              value={path}
              defaultChecked={path in (profile?.documents ?? {})}
            />
            <code>{path}</code>
          </label>
          <ModeSelect
            name={`mode:${path}`}
            label={t("assetMode", { path })}
            value={profile?.documents?.[path]}
          />
        </div>
      ))}
      <label className="flex flex-col gap-1">
        {t("additionalPath")}
        <input className={field} name="extra" />
      </label>
      <button type="submit" className={button}>
        {t("publishLibraryItem")}
      </button>
    </form>
  );
}

function GroupEditor({
  id,
  group,
  save,
}: {
  id: string;
  group?: Group;
  save: (change: Record<string, unknown>) => void;
}) {
  const { t } = useTranslation("environments");
  const [editor, setEditor] = useState({
    next: group?.members?.length ?? 0,
    rows: (group?.members ?? []).map((member, key) => ({ ...member, key })),
  });
  return (
    <form
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault();
        const values = new FormData(event.currentTarget);
        const paths = values.getAll("path");
        save({
          kind: "skill_group",
          id: id || null,
          name: values.get("name"),
          members: values.getAll("repository").map((repository, index) => ({
            repository: String(repository).trim(),
            path: String(paths[index]).trim(),
          })),
        });
      }}
    >
      <label className="flex flex-col gap-1">
        {t("itemName")}
        <input
          className={field}
          name="name"
          defaultValue={group?.name}
          required
        />
      </label>
      {editor.rows.map((member) => (
        <div className="flex flex-wrap gap-2" key={member.key}>
          <input
            className={field}
            name="repository"
            aria-label={t("skillRepository")}
            placeholder={t("skillRepository")}
            defaultValue={member.repository}
            required
          />
          <input
            className={field}
            name="path"
            aria-label={t("skillPath")}
            placeholder={t("skillPath")}
            defaultValue={member.path}
            required
          />
          <button
            className={button}
            type="button"
            onClick={() =>
              setEditor((current) => ({
                ...current,
                rows: current.rows.filter((row) => row.key !== member.key),
              }))
            }
          >
            {t("removeMember")}
          </button>
        </div>
      ))}
      <div className="flex flex-wrap gap-2">
        <button
          className={button}
          type="button"
          onClick={() =>
            setEditor(({ rows, next }) => ({
              rows: [...rows, { key: next, repository: "", path: "" }],
              next: next + 1,
            }))
          }
        >
          {t("addMember")}
        </button>
        <button className={button} type="submit">
          {t("publishLibraryItem")}
        </button>
      </div>
    </form>
  );
}

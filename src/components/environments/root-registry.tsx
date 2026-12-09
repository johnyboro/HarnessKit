import { useState } from "react";
import { useTranslation } from "react-i18next";

export type RegisteredRoot = { harness: string; name: string; path: string };
export type RootChange =
  | { kind: "register_root"; root: RegisteredRoot }
  | { kind: "unregister_root"; harness: string; name: string };

export function RootRegistry({
  roots,
  change,
}: {
  roots: RegisteredRoot[];
  change: (change: RootChange) => Promise<void>;
}) {
  const { t } = useTranslation("environments");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const field = "rounded-lg border border-border bg-background px-2 py-1";

  async function save(changeRequest: RootChange) {
    setBusy(true);
    setError(undefined);
    try {
      await change(changeRequest);
      return true;
    } catch (failure) {
      setError(String(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="space-y-2 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t("additionalRoots")}
      </summary>
      {roots.map(({ harness, name, path }) => (
        <div key={`${harness}:${name}`} className="space-y-1">
          <p>
            {harness} · {name}
          </p>
          <code className="block break-all">{path}</code>
          <button
            type="button"
            className="underline"
            disabled={busy}
            onClick={() =>
              void save({ kind: "unregister_root", harness, name })
            }
          >
            {t("forgetRoot")}
          </button>
        </div>
      ))}
      <form
        className="space-y-2"
        onSubmit={async (event) => {
          event.preventDefault();
          const form = event.currentTarget;
          const values = new FormData(form);
          const didSave = await save({
            kind: "register_root",
            root: {
              harness: String(values.get("harness")),
              name: String(values.get("name")).trim(),
              path: String(values.get("path")).trim(),
            },
          });
          if (didSave) form.reset();
        }}
      >
        <fieldset disabled={busy} className="space-y-2">
          <legend className="sr-only">{t("registerRoot")}</legend>
          <label className="flex flex-col gap-1">
            {t("harness")}
            <select className={field} name="harness">
              <option value="codex">Codex</option>
              <option value="opencode">OpenCode</option>
              <option value="hermes">Hermes</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            {t("rootName")}
            <input className={field} name="name" required />
          </label>
          <label className="flex flex-col gap-1">
            {t("rootPath")}
            <input className={field} name="path" required />
          </label>
          <button
            type="submit"
            className="rounded-lg border border-border px-3 py-1.5 hover:bg-muted"
          >
            {t("registerRoot")}
          </button>
        </fieldset>
      </form>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

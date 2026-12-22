import { Monitor, Pencil, Plus, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getEnvironmentTarget, LOCAL_TARGET } from "@/lib/environment-target";
import { useServerInfo } from "@/lib/use-server-info";
import {
  type EnvironmentNode,
  useEnvironmentStore,
} from "@/stores/environment-store";
import { failureMessage } from "@/stores/sync-store";
import { toast } from "@/stores/toast-store";

const field =
  "w-full rounded-lg border border-border bg-background px-3 py-2 text-sm outline-none focus:border-primary";

function StatusDot({ online }: { online?: boolean }) {
  const { t } = useTranslation("environments");
  if (online === undefined) {
    return <span className="text-xs text-muted-foreground">…</span>;
  }
  return (
    <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
      <span
        className={`h-1.5 w-1.5 rounded-full ${online ? "bg-emerald-500" : "bg-muted-foreground/40"}`}
      />
      {online ? t("switcher.online") : t("switcher.offline")}
    </span>
  );
}

function EnvironmentForm({
  node,
  onDone,
}: {
  node?: EnvironmentNode;
  onDone: () => void;
}) {
  const { t } = useTranslation("environments");
  const rename = useEnvironmentStore((s) => s.rename);
  const add = useEnvironmentStore((s) => s.add);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  return (
    <form
      className="space-y-3 rounded-xl border border-border bg-card p-5"
      onSubmit={async (event) => {
        event.preventDefault();
        const form = new FormData(event.currentTarget);
        setBusy(true);
        setError(undefined);
        try {
          const name = String(form.get("name")).trim();
          if (node) await rename(node.id, name);
          else
            await add({
              name,
              url: String(form.get("url")).trim(),
              token: String(form.get("token")).trim(),
            });
          onDone();
        } catch (failure) {
          setError(failureMessage(failure));
        } finally {
          setBusy(false);
        }
      }}
    >
      <h3 className="font-medium">
        {node ? t("nodes.edit", { name: node.name }) : t("nodes.addTitle")}
      </h3>
      <label className="block space-y-1 text-sm">
        <span>{t("nodes.name")}</span>
        <input
          className={field}
          name="name"
          defaultValue={node?.name}
          required
          pattern=".*\S.*"
          placeholder="MiniPC"
        />
      </label>
      {node ? (
        <p className="text-xs text-muted-foreground">{t("nodes.renameHelp")}</p>
      ) : (
        <>
          <label className="block space-y-1 text-sm">
            <span>{t("nodes.url")}</span>
            <input
              className={field}
              name="url"
              required
              placeholder="http://100.x.y.z:7070"
            />
          </label>
          <label className="block space-y-1 text-sm">
            <span>{t("nodes.token")}</span>
            <input
              className={field}
              name="token"
              type="password"
              autoComplete="off"
              required
            />
            <span className="block text-xs text-muted-foreground">
              {t("nodes.tokenHelp")}
            </span>
          </label>
        </>
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      <div className="flex gap-2">
        <button
          type="submit"
          disabled={busy}
          className="rounded-lg bg-primary px-3 py-2 text-sm text-primary-foreground disabled:opacity-60"
        >
          {node
            ? t("nodes.save")
            : busy
              ? t("nodes.connecting")
              : t("nodes.connect")}
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={onDone}
          className="rounded-lg border border-border px-3 py-2 text-sm hover:bg-muted"
        >
          {t("nodes.cancel")}
        </button>
      </div>
    </form>
  );
}

export function EnvironmentList() {
  const { t } = useTranslation("environments");
  const nodes = useEnvironmentStore((s) => s.nodes);
  const status = useEnvironmentStore((s) => s.status);
  const load = useEnvironmentStore((s) => s.load);
  const checkStatus = useEnvironmentStore((s) => s.checkStatus);
  const remove = useEnvironmentStore((s) => s.remove);
  const select = useEnvironmentStore((s) => s.select);
  const serverInfo = useServerInfo();
  const [editing, setEditing] = useState<EnvironmentNode | "new" | null>(null);
  const target = getEnvironmentTarget();

  useEffect(() => {
    load()
      .then(() => checkStatus())
      .catch((failure) => toast.error(failureMessage(failure)));
  }, [load, checkStatus]);

  return (
    <section className="space-y-3">
      <header className="flex items-start justify-between gap-4">
        <div>
          <h2 className="text-lg font-semibold">{t("nodes.title")}</h2>
          <p className="text-sm text-muted-foreground">
            {t("nodes.description")}
          </p>
        </div>
        {!editing && (
          <button
            type="button"
            onClick={() => setEditing("new")}
            className="flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm hover:bg-muted"
          >
            <Plus size={14} aria-hidden="true" />
            {t("nodes.add")}
          </button>
        )}
      </header>
      {editing && (
        <EnvironmentForm
          node={editing === "new" ? undefined : editing}
          onDone={() => setEditing(null)}
        />
      )}
      <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-card">
        <li className="flex items-center gap-3 px-4 py-3">
          <Monitor size={16} className="shrink-0 text-muted-foreground" />
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">
              {serverInfo?.nodeName || t("nodes.thisMachine")}
            </p>
            <p className="text-xs text-muted-foreground">
              {t("nodes.thisMachine")}
            </p>
          </div>
          <StatusDot online />
          {target !== LOCAL_TARGET && (
            <button
              type="button"
              onClick={() => select(LOCAL_TARGET)}
              className="rounded-lg border border-border px-2.5 py-1 text-xs hover:bg-muted"
            >
              {t("nodes.view")}
            </button>
          )}
        </li>
        {nodes.map((node) => (
          <li key={node.id} className="flex items-center gap-3 px-4 py-3">
            <Monitor size={16} className="shrink-0 text-muted-foreground" />
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm font-medium">{node.name}</p>
              <p className="truncate text-xs text-muted-foreground">
                {status[node.id]?.error && !status[node.id].online
                  ? status[node.id].error
                  : node.url}
              </p>
            </div>
            <StatusDot online={status[node.id]?.online} />
            {target !== node.id && (
              <button
                type="button"
                onClick={() => select(node.id)}
                className="rounded-lg border border-border px-2.5 py-1 text-xs hover:bg-muted"
              >
                {t("nodes.view")}
              </button>
            )}
            <button
              type="button"
              disabled={!!editing}
              aria-label={t("nodes.edit", { name: node.name })}
              title={t("nodes.edit", { name: node.name })}
              onClick={() => setEditing(node)}
              className="rounded-lg p-1.5 text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-50"
            >
              <Pencil size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              disabled={!!editing}
              aria-label={t("nodes.remove", { name: node.name })}
              onClick={() => {
                if (
                  window.confirm(t("nodes.confirmRemove", { name: node.name }))
                )
                  remove(node.id).catch((failure) =>
                    toast.error(failureMessage(failure)),
                  );
              }}
              className="rounded-lg p-1.5 text-muted-foreground hover:bg-muted hover:text-foreground"
            >
              <Trash2 size={14} aria-hidden="true" />
            </button>
          </li>
        ))}
      </ul>
      {nodes.length === 0 && !editing && (
        <p className="text-sm text-muted-foreground">{t("nodes.empty")}</p>
      )}
    </section>
  );
}

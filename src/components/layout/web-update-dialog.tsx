import { Download, X } from "lucide-react";
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { useEscape } from "@/hooks/use-escape";
import { useFocusTrap } from "@/hooks/use-focus-trap";
import { localizeChangelog } from "@/lib/i18n/changelog";
import { toast } from "@/stores/toast-store";
import { useWebUpdateStore } from "@/stores/web-update-store";
import { ChangelogMarkdown } from "./changelog-markdown";

export function WebUpdateDialog() {
  const { t, i18n } = useTranslation("update");
  const available = useWebUpdateStore((s) => s.available);
  const showDialog = useWebUpdateStore((s) => s.showDialog);
  const dismissDialog = useWebUpdateStore((s) => s.dismissDialog);
  const dismissUpdate = useWebUpdateStore((s) => s.dismissUpdate);
  const installing = useWebUpdateStore((s) => s.installing);
  const install = useWebUpdateStore((s) => s.install);

  const open = showDialog && available !== null;
  const dlgRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dlgRef, open);
  useEscape(dismissDialog, open);

  if (!open) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center">
      {/* Backdrop — left as plain chrome so pressing the dimmed area outside the
          dialog drags the window (handled by the app-shell drag listener, since
          it's outside <main>). Dismiss via the header ✕ or "Close". */}
      <div className="absolute inset-0 bg-black/40 backdrop-blur-sm" />

      <div
        ref={dlgRef}
        role="dialog"
        aria-modal="true"
        className="relative w-[420px] max-h-[70vh] flex flex-col rounded-xl border border-border bg-background shadow-xl"
      >
        <div className="flex items-center justify-between border-b border-border px-5 py-4">
          <h3 className="text-base font-semibold">
            {t("titleRelease", { version: available.version })}
          </h3>
          <button
            onClick={dismissDialog}
            className="text-muted-foreground hover:text-foreground transition-colors"
          >
            <X size={16} />
          </button>
        </div>

        <div className="flex-1 overflow-y-auto px-5 py-4">
          <ChangelogMarkdown
            body={localizeChangelog(available.body, i18n.language)}
          />
        </div>

        <div className="flex items-center justify-end gap-3 border-t border-border px-5 py-4">
          <button
            onClick={dismissUpdate}
            className="rounded-lg border border-border px-4 py-2 text-xs font-medium text-muted-foreground hover:text-foreground hover:bg-muted transition-colors"
          >
            {t("close")}
          </button>
          <button
            type="button"
            disabled={installing}
            onClick={async () => {
              try {
                await install();
                toast.success(t("restartNote"));
              } catch (e) {
                toast.error(String(e instanceof Error ? e.message : e));
              }
            }}
            className="flex items-center gap-1.5 rounded-lg bg-primary px-4 py-2 text-xs font-medium text-primary-foreground shadow-sm transition-colors hover:bg-primary/90 disabled:opacity-50"
          >
            <Download size={12} />
            {installing ? t("updating") : t("updateNow")}
          </button>
        </div>
      </div>
    </div>
  );
}

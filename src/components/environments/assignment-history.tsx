import { useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";

type HistoryEntry = { revision: string; date: string; subject: string };
type AssignmentDiff = { revision: string; text: string; truncated: boolean };

export function AssignmentHistory() {
  const { t } = useTranslation("environments");
  const [history, setHistory] = useState<HistoryEntry[]>();
  const [diff, setDiff] = useState<AssignmentDiff>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();

  async function load(revision?: string) {
    setBusy(true);
    setError(undefined);
    setDiff(undefined);
    try {
      if (revision) {
        setDiff(
          await transport<AssignmentDiff>("library_assignment_diff", {
            revision,
          }),
        );
      } else {
        setHistory(
          await transport<HistoryEntry[]>("library_assignment_history"),
        );
      }
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="space-y-3 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t("assignmentHistory")}
      </summary>
      <button
        type="button"
        className="rounded-lg border border-border px-3 py-1.5 hover:bg-muted"
        disabled={busy}
        onClick={() => void load()}
      >
        {t("loadHistory")}
      </button>
      {history && (
        <ul className="space-y-1">
          {history.map((entry) => (
            <li key={entry.revision}>
              <button
                type="button"
                className="text-left hover:underline"
                title={entry.date}
                disabled={busy}
                onClick={() => void load(entry.revision)}
              >
                <code>{entry.revision.slice(0, 8)}</code> {entry.subject}
              </button>
            </li>
          ))}
        </ul>
      )}
      {diff && (
        <>
          <pre className="max-h-80 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">
            {diff.text}
          </pre>
          {diff.truncated && <p>{t("truncatedDiff")}</p>}
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

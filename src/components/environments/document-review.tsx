import { useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";

type DocumentChoice = {
  id: string;
  profile: string;
  profileName: string;
  path: string;
  root: string;
  nativeProfile: string | null;
};

type Action =
  | "summary"
  | "show_local"
  | "show_incoming"
  | "show_merge"
  | "apply"
  | "apply_merge"
  | "publish";

type Report = {
  status: string;
  policy: string;
  local_sha256: string | null;
  incoming_sha256: string | null;
  merge_sha256?: string;
  asset?: { kind: string };
  content?: string;
};

export function DocumentReview({ choices }: { choices: DocumentChoice[] }) {
  const { t } = useTranslation("environments");
  const [selected, setSelected] = useState("");
  const [report, setReport] = useState<Report>();
  const [reviewedSide, setReviewedSide] = useState<Action>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const choice = choices.find((item) => item.id === selected) ?? choices[0];
  if (!choice) return null;

  async function run(action: Action, sha256?: string) {
    setBusy(true);
    setError(undefined);
    setReport(undefined);
    setReviewedSide(undefined);
    try {
      const result = await transport<Report>("review_library_document", {
        request: {
          profile: choice.profile,
          path: choice.path,
          root: choice.root,
          native_profile: choice.nativeProfile,
          action: { kind: action, sha256 },
        },
      });
      setReviewedSide(action);
      setReport(result);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  const canApply =
    reviewedSide === "show_incoming" &&
    report?.content !== undefined &&
    (report.status === "ready_to_apply" || report.status === "current");
  const canPublish =
    reviewedSide === "show_local" &&
    report?.content !== undefined &&
    report.policy !== "subscribe" &&
    report.status === "local_change";
  const button = "rounded-lg border border-border px-3 py-1.5 hover:bg-muted";

  return (
    <details className="space-y-3 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t("trackedDocuments")}
      </summary>
      <fieldset disabled={busy} className="space-y-3">
        <legend className="sr-only">{t("documentReview")}</legend>
        <label className="flex flex-col gap-1">
          {t("documentDestination")}
          <select
            className="rounded-lg border border-border bg-background px-2 py-1"
            value={choice.id}
            onChange={(event) => {
              setSelected(event.target.value);
              setReport(undefined);
              setReviewedSide(undefined);
              setError(undefined);
            }}
          >
            {choices.map((item) => (
              <option key={item.id} value={item.id}>
                {item.profileName} · {item.path} · {item.root}
                {item.nativeProfile && ` / ${item.nativeProfile}`}
              </option>
            ))}
          </select>
        </label>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className={button}
            onClick={() => void run("summary")}
          >
            {t("checkStatus")}
          </button>
          <button
            type="button"
            className={button}
            onClick={() => void run("show_local")}
          >
            {t("reviewLocal")}
          </button>
          <button
            type="button"
            className={button}
            onClick={() => void run("show_incoming")}
          >
            {t("reviewIncoming")}
          </button>
          {report?.status === "conflict" &&
            report.asset?.kind === "instructions" && (
              <button
                type="button"
                className={button}
                onClick={() => void run("show_merge")}
              >
                {t("reviewMerge")}
              </button>
            )}
        </div>
        {report && (
          <div className="space-y-2" aria-live="polite">
            <p>
              {t("documentStatus")}:{" "}
              <code>{report.status.replaceAll("_", " ")}</code>
            </p>
            {report.content !== undefined && (
              <pre className="max-h-80 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">
                {report.content}
              </pre>
            )}
            {canApply && report.incoming_sha256 && (
              <button
                type="button"
                className={button}
                onClick={() =>
                  void run("apply", report.incoming_sha256 ?? undefined)
                }
              >
                {t("applyReviewed")}
              </button>
            )}
            {canPublish && report.local_sha256 && (
              <button
                type="button"
                className={button}
                onClick={() =>
                  void run("publish", report.local_sha256 ?? undefined)
                }
              >
                {t("publishReviewed")}
              </button>
            )}
            {reviewedSide === "show_merge" &&
              report.status === "merge_ready" &&
              report.merge_sha256 && (
                <button
                  type="button"
                  className={button}
                  onClick={() => void run("apply_merge", report.merge_sha256)}
                >
                  {t("applyMerge")}
                </button>
              )}
          </div>
        )}
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

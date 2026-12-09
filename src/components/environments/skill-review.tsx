import { useState } from "react";
import { useTranslation } from "react-i18next";
import { transport } from "@/lib/transport";
import type { LocalBinding } from "./local-sync";

type Skill = { repository: string; path: string };
type SkillItem = {
  skill: Skill;
  status: string;
  sha256: string | null;
  repository_revision: string | null;
  files?: {
    path: string;
    sha256: string;
    bytes: number;
    executable: boolean;
  }[];
  reviewed_file?: string;
  executable_content: boolean;
  content?: string;
  findings?: { severity: string; message: string; location: string }[];
  error?: string;
};
type SkillPlan = { shared_directory: boolean; items: SkillItem[] };
type Action =
  | { kind: "plan" }
  | { kind: "show"; skill: Skill }
  | { kind: "show_file"; skill: Skill; file: string }
  | { kind: "approve"; skill: Skill; sha256: string };

const keyOf = (skill: Skill) => `${skill.repository}#${skill.path}`;
const button = "rounded-lg border border-border px-3 py-1.5 hover:bg-muted";

export function SkillReview({ binding }: { binding: LocalBinding }) {
  const { t } = useTranslation("environments");
  const [plan, setPlan] = useState<SkillPlan>();
  const [selected, setSelected] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const item = plan?.items.find(({ skill }) => keyOf(skill) === selected);

  async function run(action: Action) {
    setBusy(true);
    setError(undefined);
    try {
      const report = await transport<SkillPlan>("review_library_skills", {
        request: {
          profile: binding.profile,
          root: binding.selector.root,
          native_profile: binding.selector.native_profile,
          action,
        },
      });
      setSelected(action.kind === "plan" ? "" : keyOf(action.skill));
      setPlan(report);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="space-y-2 rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t("reviewSkills")}
      </summary>
      <fieldset disabled={busy} className="space-y-2">
        <legend className="sr-only">{t("skillReview")}</legend>
        <button
          type="button"
          className={button}
          onClick={() => void run({ kind: "plan" })}
        >
          {t("loadSkills")}
        </button>
        {plan?.shared_directory && (
          <p className="text-muted-foreground">{t("sharedSkills")}</p>
        )}
        {plan?.items.length === 0 && <p>{t("noDesiredSkills")}</p>}
        {plan?.items.map(({ skill, status }) => (
          <div key={keyOf(skill)} className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              className={button}
              title={skill.repository}
              onClick={() => void run({ kind: "show", skill })}
            >
              {skill.path}
            </button>
            <code>{status.replaceAll("_", " ")}</code>
          </div>
        ))}
        {item && (
          <div
            className="space-y-2 rounded-lg border border-border p-3"
            aria-live="polite"
          >
            <p className="break-all">{item.skill.repository}</p>
            {item.repository_revision && (
              <p>
                <code>{item.repository_revision}</code>
              </p>
            )}
            {item.error && <p role="alert">{item.error}</p>}
            {item.executable_content && <p>{t("activeSkill")}</p>}
            {(item.files ?? []).map((file) => (
              <button
                type="button"
                className="mr-2 font-mono hover:underline"
                key={file.path}
                title={file.sha256}
                onClick={() =>
                  void run({
                    kind: "show_file",
                    skill: item.skill,
                    file: file.path,
                  })
                }
              >
                {file.path}
                {file.executable && " *"}
              </button>
            ))}
            {item.reviewed_file && (
              <div>
                <p className="font-medium">{item.reviewed_file}</p>
                <pre className="max-h-80 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-xs">
                  {item.content ?? t("previewUnavailable")}
                </pre>
              </div>
            )}
            {item.findings?.map(({ severity, location, message }) => (
              <p key={`${location}:${message}`}>
                <strong>{severity}:</strong> {message} ({location})
              </p>
            ))}
            {item.files && item.status === "needs_approval" && item.sha256 && (
              <button
                type="button"
                className={button}
                onClick={() => {
                  if (item.sha256)
                    void run({
                      kind: "approve",
                      skill: item.skill,
                      sha256: item.sha256,
                    });
                }}
              >
                {t("approveSkill")}
              </button>
            )}
          </div>
        )}
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

import { useTranslation } from "react-i18next";
import { EnvironmentList } from "@/components/environments/environment-list";
import { SyncPanel } from "@/components/environments/sync-panel";
import { ALL_TARGET, getEnvironmentTarget } from "@/lib/environment-target";

export default function EnvironmentsPage() {
  const { t } = useTranslation("environments");
  const { t: navigation } = useTranslation("navigation");
  const all = getEnvironmentTarget() === ALL_TARGET;
  return (
    <div className="space-y-8 p-6">
      <header>
        <h1 className="text-2xl font-semibold">{navigation("environments")}</h1>
        <p className="text-sm text-muted-foreground">{t("description")}</p>
      </header>
      <EnvironmentList />
      <SyncPanel files={!all} />
    </div>
  );
}

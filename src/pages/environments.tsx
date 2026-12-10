import { useTranslation } from "react-i18next";
import { EnvironmentList } from "@/components/environments/environment-list";
import { SyncSettings } from "@/components/environments/sync-settings";

export default function EnvironmentsPage() {
  const { t } = useTranslation("environments");
  const { t: navigation } = useTranslation("navigation");
  return (
    <div className="h-full space-y-8 overflow-y-auto p-6">
      <header>
        <h1 className="text-2xl font-semibold">{navigation("environments")}</h1>
        <p className="text-sm text-muted-foreground">{t("description")}</p>
      </header>
      <EnvironmentList />
      <SyncSettings />
    </div>
  );
}

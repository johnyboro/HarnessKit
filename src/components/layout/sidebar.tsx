import { clsx } from "clsx";
import {
  Blocks,
  Bot,
  LayoutDashboard,
  Network,
  Package,
  Settings,
  Shield,
  ShoppingBag,
} from "lucide-react";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { NavLink } from "react-router-dom";
import { fileNeedsAttention, itemNeedsAttention } from "@/lib/sync";
import { isDesktop } from "@/lib/transport";
import { useServerInfo } from "@/lib/use-server-info";
import { pollDelay, useSyncStore } from "@/stores/sync-store";
import { EnvironmentSwitcher } from "./environment-switcher";
import { ScopeSwitcher } from "./scope-switcher";
import { UpdateCard } from "./update-card";
import { WebUpdateCard } from "./web-update-card";

const mainNavItems = [
  { to: "/", icon: LayoutDashboard, labelKey: "overview" },
  { to: "/agents", icon: Bot, labelKey: "agents" },
  { to: "/extensions", icon: Blocks, labelKey: "extensions" },
  { to: "/kits", icon: Package, labelKey: "kits" },
  { to: "/environments", icon: Network, labelKey: "environments" },
  { to: "/audit", icon: Shield, labelKey: "audit" },
  { to: "/marketplace", icon: ShoppingBag, labelKey: "marketplace" },
] as const;

const utilityNavItems = [
  { to: "/settings", icon: Settings, labelKey: "settings" },
] as const;

function SidebarLink({
  to,
  icon: Icon,
  label,
  count = 0,
}: {
  to: string;
  icon: React.ElementType;
  label: string;
  /** Things on that page waiting for a decision. */
  count?: number;
}) {
  return (
    <NavLink
      key={to}
      to={to}
      end={to === "/"}
      className={({ isActive }) =>
        clsx(
          "group relative flex items-center gap-3 rounded-xl px-3 py-2.5 text-[14px] font-medium transition-colors duration-150 ease-out",
          isActive
            ? "bg-sidebar-accent/90 text-sidebar-accent-foreground font-semibold"
            : "text-sidebar-foreground/60 hover:bg-sidebar-accent/50 hover:text-sidebar-foreground",
        )
      }
    >
      {({ isActive }) => (
        <>
          <Icon
            size={20}
            strokeWidth={1.75}
            aria-hidden="true"
            className={clsx(
              "transition-colors duration-200",
              isActive && "text-sidebar-primary",
            )}
          />
          {label}
          {count > 0 && (
            <span className="ml-auto rounded-full bg-amber-500/20 px-1.5 text-[11px] text-amber-700 dark:text-amber-400">
              {count}
            </span>
          )}
        </>
      )}
    </NavLink>
  );
}

export function Sidebar() {
  const { t } = useTranslation("navigation");
  const serverInfo = useServerInfo();
  const report = useSyncStore((s) => s.report);
  const load = useSyncStore((s) => s.load);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    let stopped = false;
    const next = () => {
      if (!stopped) timer = setTimeout(() => void tick(), pollDelay());
    };
    // Other machines can change things at any time; nobody sees a hidden
    // window, and a machine that keeps failing is asked less often.
    const tick = async () => {
      if (!document.hidden) await load();
      next();
    };
    void load().then(next);
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [load]);
  // Skills of a named Hermes profile are handled on the Agents page.
  const items = report && [...report.items, ...report.untracked];
  const pending = items?.filter(itemNeedsAttention) ?? [];
  const profiles = pending.filter((item) => item.agent.includes("@")).length;
  const files = report?.files.filter(fileNeedsAttention).length ?? 0;
  const waiting: Partial<Record<string, number>> = {
    "/agents": files + profiles,
    "/extensions": pending.length - profiles,
  };
  return (
    <aside className="flex h-full w-48 shrink-0 flex-col px-3 pb-5 select-none">
      {/* Top spacer for traffic lights */}
      <div className="h-12 shrink-0" />

      <div className="mb-6 px-3">
        <h1 className="text-lg font-bold tracking-tight text-sidebar-foreground">
          HarnessKit
        </h1>
        {!isDesktop() && (
          <EnvironmentSwitcher localName={serverInfo?.nodeName ?? ""} />
        )}
      </div>

      {/* Branding divider */}
      <div className="mx-3 mb-2 border-t border-sidebar-border/50" />

      <nav className="flex flex-1 flex-col gap-0.5">
        {mainNavItems.map((item) => (
          <SidebarLink
            key={item.to}
            to={item.to}
            icon={item.icon}
            label={t(item.labelKey)}
            count={waiting[item.to]}
          />
        ))}

        {/* Settings separator */}
        <div className="mt-auto mx-3 mb-1 border-t border-sidebar-border/40" />

        {isDesktop() ? <UpdateCard /> : <WebUpdateCard />}

        <ScopeSwitcher />

        {utilityNavItems.map((item) => (
          <SidebarLink
            key={item.to}
            to={item.to}
            icon={item.icon}
            label={t(item.labelKey)}
          />
        ))}
      </nav>
    </aside>
  );
}

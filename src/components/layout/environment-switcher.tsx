import { Check, ChevronsUpDown, Layers, Monitor, Plus } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import {
  ALL_TARGET,
  getEnvironmentTarget,
  LOCAL_TARGET,
} from "@/lib/environment-target";
import { useEnvironmentStore } from "@/stores/environment-store";

/**
 * Chooses which environment every page shows. Renders nothing until a second
 * environment is registered, so single-machine HarnessKit looks unchanged.
 */
export function EnvironmentSwitcher({ localName }: { localName: string }) {
  const { t } = useTranslation("environments");
  const navigate = useNavigate();
  const nodes = useEnvironmentStore((s) => s.nodes);
  const status = useEnvironmentStore((s) => s.status);
  const load = useEnvironmentStore((s) => s.load);
  const checkStatus = useEnvironmentStore((s) => s.checkStatus);
  const select = useEnvironmentStore((s) => s.select);
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const target = getEnvironmentTarget();

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!open) return;
    void checkStatus();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    const onClick = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("mousedown", onClick);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("mousedown", onClick);
    };
  }, [open, checkStatus]);

  if (nodes.length === 0) {
    return localName ? (
      <p
        className="mt-0.5 truncate text-xs text-sidebar-foreground/50"
        title={localName}
      >
        {localName}
      </p>
    ) : null;
  }

  const label =
    target === ALL_TARGET
      ? t("switcher.all")
      : target === LOCAL_TARGET
        ? localName
        : (nodes.find((n) => n.id === target)?.name ?? localName);

  const row = (
    key: string,
    value: string,
    text: string,
    icon: React.ElementType,
    online?: boolean,
  ) => {
    const Icon = icon;
    return (
      <button
        key={key}
        type="button"
        role="option"
        aria-selected={target === value}
        onClick={() => (target === value ? setOpen(false) : select(value))}
        className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-sm hover:bg-accent/60"
      >
        <Icon size={14} className="shrink-0 text-muted-foreground" />
        <span className="flex-1 truncate text-left">{text}</span>
        {online !== undefined && (
          <span
            role="img"
            aria-label={online ? t("switcher.online") : t("switcher.offline")}
            className={`h-1.5 w-1.5 shrink-0 rounded-full ${online ? "bg-emerald-500" : "bg-muted-foreground/40"}`}
          />
        )}
        {target === value && <Check size={12} className="shrink-0" />}
      </button>
    );
  };

  return (
    <div ref={ref} className="relative mt-1.5">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={t("switcher.aria", { label })}
        className="-mx-1.5 flex w-[calc(100%+0.75rem)] items-center gap-1.5 rounded-lg px-1.5 py-1 text-xs text-sidebar-foreground/60 transition-colors hover:bg-sidebar-accent/50 hover:text-sidebar-foreground"
      >
        {target === ALL_TARGET ? (
          <Layers size={12} className="shrink-0" />
        ) : (
          <Monitor size={12} className="shrink-0" />
        )}
        <span className="flex-1 truncate text-left">{label}</span>
        <ChevronsUpDown size={12} className="shrink-0 opacity-60" />
      </button>
      {open && (
        <div
          role="listbox"
          className="absolute left-0 top-full z-50 mt-1 max-h-80 w-60 overflow-y-auto rounded-xl border border-border/60 bg-background p-1 shadow-sm"
        >
          {row("all", ALL_TARGET, t("switcher.all"), Layers)}
          <div className="my-1 border-t border-border/40" />
          {row("local", LOCAL_TARGET, localName, Monitor, true)}
          {nodes.map((n) =>
            row(
              n.id,
              n.id,
              n.name,
              Monitor,
              status[n.id] ? status[n.id].online : undefined,
            ),
          )}
          <div className="my-1 border-t border-border/40" />
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              navigate("/environments");
            }}
            className="flex w-full items-center gap-2 whitespace-nowrap rounded-lg px-2 py-1.5 text-sm text-muted-foreground hover:bg-accent/60"
          >
            <Plus size={14} />
            <span>{t("switcher.manage")}</span>
          </button>
        </div>
      )}
    </div>
  );
}

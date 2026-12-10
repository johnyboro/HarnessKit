import { clsx } from "clsx";
import { Check, Monitor } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { selectClass } from "@/components/ui/app-select";
import type { SyncReport } from "@/lib/sync";
import { webSelectStyle } from "@/lib/web-select";

type Place = {
  left: number;
  top?: number;
  bottom?: number;
  maxHeight: number;
};

/**
 * Which machines get something. One button however many there are; the ticks
 * are saved together when the menu closes.
 */
export function MachinePicker({
  label,
  machines,
  chosen,
  open,
  disabled,
  onOpen,
  onClose,
}: {
  label: string;
  machines: SyncReport["machines"];
  chosen: string[];
  open: boolean;
  disabled?: boolean;
  onOpen: () => void;
  /** `null` when nothing should change. */
  onClose: (machines: string[] | null) => void;
}) {
  const { t } = useTranslation("environments");
  const [ticked, setTicked] = useState(chosen);
  const [place, setPlace] = useState<Place>();
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const id = useId();
  const shown = open ? ticked : chosen;
  const names = machines
    .filter((machine) => shown.includes(machine.id))
    .map((machine) => machine.name);
  const text =
    names.length === 0
      ? t("share.pickMachines")
      : names.length <= 2
        ? names.join(", ")
        : t("share.machineCount", { count: names.length });

  // Start each opening from what is saved.
  const [wasOpen, setWasOpen] = useState(false);
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) setTicked(chosen);
  }

  // The menu sits on the page body so that cards cannot clip it.
  useLayoutEffect(() => {
    if (!open) return;
    const rect = button.current?.getBoundingClientRect();
    if (!rect) return;
    const below = window.innerHeight - rect.bottom - 12;
    const above = rect.top - 12;
    const up = below < Math.min(machines.length * 32 + 10, above);
    setPlace({
      left: rect.left,
      maxHeight: Math.min(320, up ? above : below),
      ...(up
        ? { bottom: window.innerHeight - rect.top + 4 }
        : { top: rect.bottom + 4 }),
    });
  }, [open, machines.length]);

  useEffect(() => {
    if (!open) return;
    const finish = () => onClose(ticked.length > 0 ? ticked : null);
    const outside = (event: Event) => {
      const target = event.target as Node;
      if (menu.current?.contains(target)) return;
      if (button.current?.contains(target)) return;
      finish();
    };
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      onClose(null);
    };
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", key, true);
    window.addEventListener("scroll", outside, true);
    window.addEventListener("resize", finish);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", key, true);
      window.removeEventListener("scroll", outside, true);
      window.removeEventListener("resize", finish);
    };
  }, [open, ticked, onClose]);

  return (
    <>
      <button
        ref={button}
        type="button"
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        disabled={disabled}
        onClick={() =>
          open ? onClose(ticked.length > 0 ? ticked : null) : onOpen()
        }
        className={clsx(selectClass, "text-left")}
        style={webSelectStyle}
      >
        {text}
      </button>
      {open &&
        createPortal(
          <div
            ref={menu}
            id={id}
            role="listbox"
            aria-label={label}
            aria-multiselectable="true"
            style={place}
            className="fixed z-[100] w-60 overflow-y-auto rounded-xl border border-border/60 bg-background p-1 shadow-sm"
          >
            {machines.map((machine) => {
              const on = ticked.includes(machine.id);
              return (
                <button
                  key={machine.id}
                  type="button"
                  role="option"
                  aria-selected={on}
                  onClick={() =>
                    setTicked(
                      on
                        ? ticked.filter((entry) => entry !== machine.id)
                        : [...ticked, machine.id],
                    )
                  }
                  className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-sm hover:bg-accent/60"
                >
                  <Monitor
                    size={14}
                    aria-hidden="true"
                    className="shrink-0 text-muted-foreground"
                  />
                  <span className="flex-1 truncate text-left">
                    {machine.name}
                  </span>
                  <Check
                    size={12}
                    aria-hidden="true"
                    className={clsx("shrink-0", !on && "invisible")}
                  />
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </>
  );
}

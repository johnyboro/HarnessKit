import { clsx } from "clsx";
import { Check, ChevronDown, Loader2 } from "lucide-react";
import {
  type KeyboardEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";

export type DropdownOption = { value: string; label: string };

/** A single-choice menu in the app's own style. */
export function Dropdown({
  label,
  value,
  options,
  disabled,
  saving,
  onChange,
}: {
  /** Accessible name of the control. */
  label: string;
  value: string;
  options: DropdownOption[];
  disabled?: boolean;
  /** The choice is on its way: show a spinner and take no other. */
  saving?: boolean;
  onChange: (value: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [place, setPlace] = useState<{
    left: number;
    top?: number;
    bottom?: number;
    minWidth: number;
  }>();
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const id = useId();
  const selected = options.findIndex((option) => option.value === value);
  const off = disabled || saving;

  const show = () => {
    setActive(Math.max(selected, 0));
    setOpen(true);
  };

  const choose = (option: DropdownOption) => {
    setOpen(false);
    if (option.value !== value) onChange(option.value);
  };

  // The menu sits on the page body so that cards cannot clip it.
  useLayoutEffect(() => {
    if (!open) return;
    const rect = button.current?.getBoundingClientRect();
    if (!rect) return;
    const height = options.length * 30 + 10;
    const above =
      window.innerHeight - rect.bottom < height && rect.top > height;
    setPlace({
      left: rect.left,
      minWidth: rect.width,
      ...(above
        ? { bottom: window.innerHeight - rect.top + 4 }
        : { top: rect.bottom + 4 }),
    });
  }, [open, options.length]);

  useEffect(() => {
    if (!open) return;
    const close = (event: Event) => {
      if (!menu.current?.contains(event.target as Node)) setOpen(false);
    };
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [open]);

  const onKeyDown = (event: KeyboardEvent) => {
    if (!open) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        show();
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      setActive((index) => Math.min(index + 1, options.length - 1));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActive((index) => Math.max(index - 1, 0));
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const option = options[active];
      if (option) choose(option);
    }
  };

  return (
    <>
      <button
        ref={button}
        type="button"
        role="combobox"
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        aria-busy={saving || undefined}
        disabled={off}
        onClick={() => {
          // Not every browser focuses a clicked button.
          button.current?.focus();
          if (open) setOpen(false);
          else show();
        }}
        onKeyDown={onKeyDown}
        onBlur={() => setOpen(false)}
        className={clsx(
          "inline-flex h-[26px] items-center gap-2 rounded-[6px] border border-border bg-card pl-2.5 pr-2 text-xs text-foreground transition-colors",
          "hover:bg-accent/50 focus:border-ring focus:outline-none disabled:cursor-default disabled:opacity-70",
        )}
      >
        <span className="whitespace-nowrap">
          {options[selected]?.label ?? value}
        </span>
        {saving ? (
          <Loader2
            size={12}
            aria-hidden="true"
            className="animate-spin text-primary"
          />
        ) : (
          <ChevronDown
            size={12}
            aria-hidden="true"
            className="text-muted-foreground"
          />
        )}
      </button>
      {open &&
        createPortal(
          <div
            ref={menu}
            id={id}
            role="listbox"
            aria-label={label}
            style={place}
            className="fixed z-[100] max-h-80 overflow-y-auto rounded-xl border border-border bg-background p-1 shadow-lg"
          >
            {options.map((option, index) => (
              <button
                key={option.value}
                type="button"
                role="option"
                tabIndex={-1}
                aria-selected={option.value === value}
                // Keeps focus, and so the menu, until the click lands.
                onMouseDown={(event) => event.preventDefault()}
                onMouseEnter={() => setActive(index)}
                onClick={() => choose(option)}
                className={clsx(
                  "flex w-full items-center gap-3 whitespace-nowrap rounded-lg px-2 py-1.5 text-left text-xs",
                  index === active && "bg-accent",
                )}
              >
                <span className="flex-1">{option.label}</span>
                <Check
                  size={12}
                  aria-hidden="true"
                  className={clsx(option.value !== value && "invisible")}
                />
              </button>
            ))}
          </div>,
          document.body,
        )}
    </>
  );
}

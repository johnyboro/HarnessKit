import { Loader2 } from "lucide-react";
import { webSelectStyle } from "@/lib/web-select";

/** The look of the app's own selects, also used by the controls beside them. */
export const selectClass =
  "h-[26px] rounded-[6px] border border-border bg-card px-3 text-xs text-foreground transition-colors focus:border-ring focus:outline-none disabled:opacity-70";

export function AppSelect({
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
  options: { value: string; label: string }[];
  disabled?: boolean;
  /** The choice is on its way: show a spinner and take no other. */
  saving?: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <select
        className={selectClass}
        style={webSelectStyle}
        aria-label={label}
        aria-busy={saving || undefined}
        value={value}
        disabled={disabled || saving}
        onChange={(event) => onChange(event.target.value)}
      >
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
      {saving && (
        <Loader2
          size={12}
          aria-hidden="true"
          className="animate-spin text-primary"
        />
      )}
    </span>
  );
}

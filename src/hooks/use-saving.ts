import { useRef, useState } from "react";

/**
 * What a control has asked for and not yet heard back about, so it can show
 * the new value and a spinner while the request is on its way.
 */
export function useSaving<T>() {
  const [saving, setSaving] = useState<{ value: T }>();
  const latest = useRef(0);
  const track = (value: T, request: unknown) => {
    if (!(request instanceof Promise)) return;
    const mine = ++latest.current;
    setSaving({ value });
    // Only the newest request puts the control back; a failure is the
    // caller's to report, so it is not raised again here.
    const clear = () => {
      if (latest.current === mine) setSaving(undefined);
    };
    request.then(clear, clear);
  };
  return [saving, track] as const;
}

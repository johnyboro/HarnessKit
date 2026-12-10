import { useState } from "react";

/**
 * What a control has asked for and not yet heard back about, so it can show
 * the new value and a spinner while the request is on its way.
 */
export function useSaving<T>() {
  const [saving, setSaving] = useState<{ value: T }>();
  const track = (value: T, request: unknown) => {
    if (!(request instanceof Promise)) return;
    setSaving({ value });
    void request.finally(() => setSaving(undefined));
  };
  return [saving, track] as const;
}

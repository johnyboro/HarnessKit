import { useEffect } from "react";
import { useSyncStore } from "@/stores/sync-store";

/** What every machine reports, read when first needed. */
export function useOverview() {
  const overview = useSyncStore((s) => s.overview);
  const load = useSyncStore((s) => s.loadOverview);
  useEffect(() => {
    if (!overview) void load();
  }, [overview, load]);
  return overview ?? [];
}

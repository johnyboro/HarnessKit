import { create } from "zustand";
import {
  getEnvironmentTarget,
  LOCAL_TARGET,
  setEnvironmentTarget,
} from "@/lib/environment-target";
import i18n from "@/lib/i18n";
import { forgetNodes, transport } from "@/lib/transport";

export interface EnvironmentNode {
  id: string;
  name: string;
  url: string;
}

export interface EnvironmentStatus {
  id: string;
  online: boolean;
  reported_name: string | null;
  error: string | null;
}

interface EnvironmentState {
  nodes: EnvironmentNode[];
  loaded: boolean;
  status: Record<string, EnvironmentStatus>;
  load: () => Promise<void>;
  checkStatus: () => Promise<void>;
  add: (node: {
    name: string;
    url: string;
    token: string;
    allow_offline?: boolean;
  }) => Promise<void>;
  rename: (id: string, name: string) => Promise<void>;
  remove: (id: string) => Promise<void>;
  /** Switch the environment every page is looking at. */
  select: (target: string) => void;
}

export const useEnvironmentStore = create<EnvironmentState>((set, get) => ({
  nodes: [],
  loaded: false,
  status: {},
  load: async () => {
    try {
      const nodes = await transport<EnvironmentNode[]>("list_nodes", {});
      set({ nodes, loaded: true });
      // A removed environment must not stay selected.
      const target = getEnvironmentTarget();
      if (
        target !== LOCAL_TARGET &&
        target !== "all" &&
        !nodes.some((n) => n.id === target)
      ) {
        setEnvironmentTarget(LOCAL_TARGET);
        window.location.reload();
      }
    } catch {
      // No web token (e.g. loopback without auth) or desktop: single-node mode.
      set({ nodes: [], loaded: true });
    }
  },
  checkStatus: async () => {
    const results = await Promise.all(
      get().nodes.map((n) =>
        transport<EnvironmentStatus>("node_status", { id: n.id }).catch(
          (): EnvironmentStatus => ({
            id: n.id,
            online: false,
            reported_name: null,
            error: i18n.t("environments:errors.unreachable"),
          }),
        ),
      ),
    );
    set({ status: Object.fromEntries(results.map((r) => [r.id, r])) });
  },
  add: async (node) => {
    await transport("add_node", node);
    forgetNodes();
    await get().load();
    await get().checkStatus();
  },
  rename: async (id, name) => {
    const updated = await transport<EnvironmentNode>("rename_node", {
      id,
      name,
    });
    forgetNodes();
    set(({ nodes }) => ({
      nodes: nodes.map((n) => (n.id === id ? updated : n)),
    }));
  },
  remove: async (id) => {
    await transport("remove_node", { id });
    forgetNodes();
    await get().load();
  },
  select: (target) => {
    setEnvironmentTarget(target);
    // Every store holds data for the previous environment; a clean reload is
    // the simplest way to guarantee nothing stale is shown.
    window.location.reload();
  },
}));

import { create } from "zustand";
import { transport } from "@/lib/transport";
import { cleanChangelog, DISMISS_KEY_PREFIX } from "./update-store";

const MIN_UPDATE_CHECK_VISIBLE_MS = 600;

/** What `check_update` and `install_update` answer. */
interface Check {
  repo: string;
  tag: string;
  notes: string;
  available: boolean;
}

interface WebUpdateState {
  /** Available update payload, null if none or not yet checked. */
  available: { version: string; body: string } | null;
  checking: boolean;
  installing: boolean;
  /** The release that was installed and now waits for a restart. */
  installed: string | null;
  /** Whether the changelog/instructions dialog is visible. */
  showDialog: boolean;
  /** User dismissed the reminder for `available.version` (sidebar card hidden). */
  dismissed: boolean;

  /** Look at the newest release of the configured repository. */
  checkForUpdate: (force?: boolean) => Promise<void>;
  /** Download the newest release over this program. It runs after a restart. */
  install: () => Promise<boolean>;
  /** Open the dialog (only when an update is available). */
  promptUpdate: () => void;
  /** Close the dialog without persisting dismissal (X / backdrop). */
  dismissDialog: () => void;
  /** Close the dialog AND persist a "don't remind for this version" flag (Close button). */
  dismissUpdate: () => void;
}

export const useWebUpdateStore = create<WebUpdateState>((set, get) => ({
  available: null,
  checking: false,
  installing: false,
  installed: null,
  showDialog: false,
  dismissed: false,

  async checkForUpdate() {
    if (get().checking) return;
    const startedAt = Date.now();
    set({ checking: true });
    try {
      const found = await transport<Check>("check_update").catch(() => null);
      if (!found?.available) {
        set({ available: null });
        return;
      }
      const dismissed =
        localStorage.getItem(`${DISMISS_KEY_PREFIX}${found.tag}`) === "1";
      set({
        available: { version: found.tag, body: cleanChangelog(found.notes) },
        dismissed,
      });
    } finally {
      const remaining = MIN_UPDATE_CHECK_VISIBLE_MS - (Date.now() - startedAt);
      if (remaining > 0) {
        await new Promise((resolve) => setTimeout(resolve, remaining));
      }
      set({ checking: false });
    }
  },

  async install() {
    if (get().installing) return false;
    set({ installing: true });
    try {
      const done = await transport<Check>("install_update");
      set({ installed: done.tag, available: null, showDialog: false });
      return true;
    } finally {
      set({ installing: false });
    }
  },

  promptUpdate() {
    if (get().available) {
      set({ showDialog: true });
    }
  },

  dismissDialog() {
    set({ showDialog: false });
  },

  dismissUpdate() {
    const { available } = get();
    if (!available) return;
    try {
      localStorage.setItem(`${DISMISS_KEY_PREFIX}${available.version}`, "1");
    } catch {
      // localStorage unavailable — keep the in-memory dismissal anyway
    }
    set({ showDialog: false, dismissed: true });
  },
}));

import { create } from "zustand";
import { transport } from "@/lib/transport";
import { failureMessage } from "./sync-store";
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
  /** Why the last check could not tell, null when it could. */
  error: string | null;
  installing: boolean;
  /** The release that was installed and now waits for a restart. */
  installed: string | null;
  /** Whether the changelog/instructions dialog is visible. */
  showDialog: boolean;
  /** User dismissed the reminder for `available.version` (sidebar card hidden). */
  dismissed: boolean;

  /** Look at the newest release of the configured repository. With `force`,
   *  a check already on its way is waited for and then done again, because
   *  what it asked may be out of date (the repository was just changed). */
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

let inflight: Promise<void> | undefined;

function wasDismissed(tag: string): boolean {
  try {
    return localStorage.getItem(`${DISMISS_KEY_PREFIX}${tag}`) === "1";
  } catch {
    return false;
  }
}

export const useWebUpdateStore = create<WebUpdateState>((set, get) => {
  const look = async () => {
    const startedAt = Date.now();
    set({ checking: true, error: null });
    try {
      const found = await transport<Check>("check_update");
      if (!found?.available) {
        set({ available: null });
        return;
      }
      set({
        available: { version: found.tag, body: cleanChangelog(found.notes) },
        dismissed: wasDismissed(found.tag),
      });
    } catch (failure) {
      // Not knowing is not the same as being up to date.
      set({ error: failureMessage(failure) });
    } finally {
      const remaining = MIN_UPDATE_CHECK_VISIBLE_MS - (Date.now() - startedAt);
      if (remaining > 0) {
        await new Promise((resolve) => setTimeout(resolve, remaining));
      }
      set({ checking: false });
    }
  };
  return {
    available: null,
    checking: false,
    error: null,
    installing: false,
    installed: null,
    showDialog: false,
    dismissed: false,

    async checkForUpdate(force = false) {
      if (inflight && !force) return inflight;
      while (inflight) await inflight;
      const mine = look().finally(() => {
        if (inflight === mine) inflight = undefined;
      });
      inflight = mine;
      return mine;
    },

    async install() {
      if (get().installing) return false;
      set({ installing: true });
      try {
        const seen = get().available?.version;
        const done = await transport<Check>(
          "install_update",
          seen ? { tag: seen } : undefined,
        );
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
  };
});

/**
 * Which environment the UI is looking at.
 *
 * "local"  - the node serving this page (default; original HarnessKit behavior)
 * "all"    - every registered environment, merged
 * <uuid>   - one registered environment, reached through this node
 *
 * Kept outside the zustand store so `transport` can read it synchronously.
 */
export const LOCAL_TARGET = "local";
export const ALL_TARGET = "all";

const KEY = "HK_ENVIRONMENT";

export function getEnvironmentTarget(): string {
  try {
    return localStorage.getItem(KEY) || LOCAL_TARGET;
  } catch {
    return LOCAL_TARGET;
  }
}

export function setEnvironmentTarget(target: string): void {
  try {
    if (target === LOCAL_TARGET) localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, target);
  } catch {
    /* private mode: selection simply does not persist */
  }
}

/** Commands that always talk to the node serving this page. */
export const LOCAL_ONLY_COMMANDS = new Set([
  "get_remote_access",
  "set_remote_access",
  "list_nodes",
  "add_node",
  "rename_node",
  "remove_node",
  "node_status",
  "server_info",
  "query_peer_status",
  // Each machine updates its own program.
  "get_update_source",
  "set_update_source",
  "check_update",
  "install_update",
  "set_app_icon",
  "set_title_bar_color",
  "open_in_system",
  "reveal_in_file_manager",
]);

/** Read-only commands: safe to run on one node while showing "All". */
export const READ_COMMAND =
  /^(list|get|fetch|search|trending|read|preview|check)_/;

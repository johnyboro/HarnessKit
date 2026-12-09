import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { transport } from "@/lib/transport";
import { SyncPanel } from "../sync-panel";

vi.mock("@/lib/transport", () => ({ transport: vi.fn() }));
vi.mock("../synced-files", () => ({ SyncedFiles: () => null }));

const report = {
  items: [
    {
      key: "skill/codex/demo",
      kind: "skill",
      agent: "codex",
      name: "demo",
      mode: "manual",
      status: "conflict",
      installed: true,
      enabled: true,
      shared_enabled: true,
      local_override: false,
    },
  ],
  untracked: [],
  default_mode: "manual",
  remote: null,
  revision: "abc",
  peers: [{ name: "MiniPC", error: "unreachable" }],
};

const sent = () =>
  vi.mocked(transport).mock.calls.map(([, args]) => args?.request);

describe("SyncPanel", () => {
  beforeEach(() => {
    vi.mocked(transport).mockReset().mockResolvedValue(report);
  });

  it("syncs on open and reports a machine it could not reach", async () => {
    render(<SyncPanel />);
    expect(await screen.findByText("demo")).toBeInTheDocument();
    expect(screen.getByText(/MiniPC: unreachable/)).toBeInTheDocument();
    expect(sent()[0]).toEqual({ kind: "sync" });
  });

  it("resolves a conflict and switches an item off everywhere", async () => {
    render(<SyncPanel />);
    fireEvent.click(await screen.findByText("Keep mine"));
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "publish",
        key: "skill/codex/demo",
      }),
    );
    await waitFor(() => expect(screen.getByRole("switch")).toBeEnabled());
    fireEvent.click(screen.getByRole("switch"));
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "set_enabled",
        key: "skill/codex/demo",
        enabled: false,
      }),
    );
  });
});

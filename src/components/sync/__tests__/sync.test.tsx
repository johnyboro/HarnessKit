import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SetupPanel } from "@/components/agents/setup-panel";
import { isUntouchedBuiltin, type SyncReport } from "@/lib/sync";
import { useSyncStore } from "@/stores/sync-store";

const transport = vi.fn();
vi.mock("@/lib/transport", () => ({
  transport: (...args: unknown[]) => transport(...args),
}));

const report: SyncReport = {
  items: [
    {
      key: "skill/opencode/deploy",
      kind: "skill",
      agent: "opencode",
      name: "deploy",
      mode: "manual",
      status: "current",
      installed: true,
      enabled: true,
      shared_enabled: true,
      local_override: false,
    },
  ],
  untracked: [
    {
      key: "skill/hermes/notes",
      kind: "skill",
      agent: "hermes",
      name: "notes",
      status: "new",
      builtin: "unchanged",
    },
  ],
  default_mode: "manual",
  remote: null,
  revision: "r",
  machine: "a",
  machines: [
    { id: "a", name: "Desk" },
    { id: "b", name: "MiniPC" },
  ],
  setups: [
    {
      id: "opencode",
      harness: "opencode",
      profile: null,
      present: true,
      share: { kind: "all" },
      mode: "manual",
    },
  ],
  files: [
    {
      key: "opencode:agents/review.md",
      setup: "opencode",
      path: "agents/review.md",
      absolute: "/home/u/.config/opencode/agents/review.md",
      size: 12,
      own_share: false,
      share: { kind: "all" },
      own_mode: null,
      mode: "manual",
      status: "current",
      library_profile: "p",
      root: "default",
      native_profile: null,
    },
  ],
  agents: [
    {
      key: "opencode:agents/review.md",
      setup: "opencode",
      path: "agents/review.md",
      name: "review",
      description: "Reviews",
      mode: "subagent",
      skills: {},
      mcp: {},
    },
  ],
  peers: [],
};

const pick = (control: string, option: string) => {
  fireEvent.click(screen.getByRole("combobox", { name: control }));
  fireEvent.click(screen.getByRole("option", { name: option }));
};

const sent = () => transport.mock.calls.map((call) => call[1].request);

describe("sharing a setup and its agents", () => {
  beforeEach(() => {
    transport.mockReset().mockResolvedValue(report);
    useSyncStore.setState({ report, error: undefined });
  });

  it("shares one agent with selected machines", async () => {
    render(<SetupPanel setupId="opencode" />);
    fireEvent.click(screen.getByRole("button", { name: /review/ }));
    pick("Share agents/review.md with", "Selected machines");
    expect(transport).not.toHaveBeenCalled();
    fireEvent.click(screen.getByLabelText("MiniPC"));
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "share_file",
        setup: "opencode",
        path: "agents/review.md",
        share: "selected",
        machines: ["b"],
      }),
    );
  });

  it("blocks a skill for one agent", async () => {
    render(<SetupPanel setupId="opencode" />);
    fireEvent.click(screen.getByRole("button", { name: /review/ }));
    pick("Access to deploy", "Block");
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "set_access",
        setup: "opencode",
        path: "agents/review.md",
        target: "skill",
        name: "deploy",
        access: "deny",
      }),
    );
  });

  it("asks before it stops sharing a setup", () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    render(<SetupPanel setupId="opencode" />);
    pick("Share OpenCode with", "This machine only");
    expect(confirm).toHaveBeenCalled();
    expect(transport).not.toHaveBeenCalled();
    confirm.mockRestore();
  });

  it("shows the new choice and that it is saving", async () => {
    let answer: (value: SyncReport) => void = () => {};
    transport.mockReturnValue(
      new Promise<SyncReport>((resolve) => {
        answer = resolve;
      }),
    );
    render(<SetupPanel setupId="opencode" />);
    pick("Sync mode for OpenCode", "Auto");
    const mode = screen.getByRole("combobox", {
      name: "Sync mode for OpenCode",
    });
    expect(mode).toHaveTextContent("Auto");
    expect(mode).toBeDisabled();
    expect(screen.getByText("Saving…")).toBeInTheDocument();
    expect(
      screen.getByRole("combobox", { name: "Share OpenCode with" }),
    ).toBeEnabled();
    await waitFor(() => expect(transport).toHaveBeenCalled());
    answer(report);
    await waitFor(() => expect(mode).toBeEnabled());
  });

  it("treats only untouched bundled skills as built in", () => {
    expect(isUntouchedBuiltin(report, ["skill/hermes/notes"])).toBe(true);
    expect(isUntouchedBuiltin(report, ["skill/opencode/deploy"])).toBe(false);
  });
});

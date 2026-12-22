import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ProfileDetail, SetupPanel } from "@/components/agents/setup-panel";
import { SyncSettings } from "@/components/environments/sync-settings";
import { isUntouchedBuiltin, type SyncReport } from "@/lib/sync";
import { useSyncStore } from "@/stores/sync-store";

const transport = vi.fn();
vi.mock("@/lib/transport", () => ({
  isDesktop: () => false,
  transport: (...args: unknown[]) => transport(...args),
}));

// The page's side rail watches scrolling, which this test DOM cannot do.
vi.mock("@/components/agents/section-anchor-rail", () => ({
  SectionAnchorRail: () => null,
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
  builtin_plugins: ["plugin/hermes/google"],
  profile_extensions: [],
};

const pick = (control: string, value: string) =>
  fireEvent.change(screen.getByRole("combobox", { name: control }), {
    target: { value },
  });

const sent = () => transport.mock.calls.map((call) => call[1].request);

describe("sharing a setup and its agents", () => {
  beforeEach(() => {
    transport.mockReset().mockResolvedValue(report);
    useSyncStore.setState({ report, error: undefined });
  });

  it("lets the local owner choose remote access independently of sync", async () => {
    transport.mockImplementation(async (command, args) => {
      if (command === "get_remote_access") return "full";
      if (command === "set_remote_access") return args.access;
      return report;
    });
    render(<SyncSettings />);
    await screen.findByRole("combobox", { name: "Remote management" });
    pick("Remote management", "read_only");
    await waitFor(() =>
      expect(transport).toHaveBeenCalledWith("set_remote_access", {
        access: "read_only",
      }),
    );
  });

  it("offers sharing and No sync for new setups", async () => {
    render(<SyncSettings />);
    expect(await screen.findByRole("option", { name: "No sync" })).toBeTruthy();
    pick("Share with", "all");
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "set_default_share",
        share: "all",
        machines: [],
      }),
    );
    pick("Default sync mode", "untracked");
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "set_default_mode",
        mode: "untracked",
      }),
    );
  });

  it("shares one agent with selected machines", async () => {
    render(<SetupPanel setupId="opencode" />);
    fireEvent.click(screen.getByRole("button", { name: /review/ }));
    pick("Share agents/review.md with", "selected");
    // The menu opens with what has it now: untick Desk, then close it.
    fireEvent.click(screen.getByRole("option", { name: "Desk" }));
    expect(transport).not.toHaveBeenCalled();
    fireEvent.mouseDown(document.body);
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
    pick("Access to deploy", "deny");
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
    pick("Share OpenCode with", "local");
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
    pick("Sync mode for OpenCode", "automatic");
    const mode = screen.getByRole("combobox", {
      name: "Sync mode for OpenCode",
    });
    expect(mode).toHaveValue("automatic");
    expect(mode).toBeDisabled();
    expect(screen.getByText("Saving…")).toBeInTheDocument();
    expect(
      screen.getByRole("combobox", { name: "Share OpenCode with" }),
    ).toBeEnabled();
    await waitFor(() => expect(transport).toHaveBeenCalled());
    answer(report);
    await waitFor(() => expect(mode).toBeEnabled());
  });

  it("switches off a built-in skill of a profile", async () => {
    useSyncStore.setState({
      showBuiltin: false,
      report: {
        ...report,
        setups: [
          {
            id: "hermes@research",
            harness: "hermes",
            profile: "research",
            present: true,
            share: { kind: "local" },
            mode: "manual",
          },
        ],
        profile_extensions: [
          {
            setup: "hermes@research",
            kind: "skill",
            name: "arxiv",
            enabled: true,
            builtin: true,
          },
        ],
      },
    });
    render(
      <MemoryRouter>
        <ProfileDetail setupId="hermes@research" />
      </MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("button", { name: /Show list/ }));
    expect(screen.queryByText("arxiv")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show built-in" }));
    fireEvent.click(
      screen.getByRole("button", { name: "Switch arxiv on or off" }),
    );
    await waitFor(() =>
      expect(sent()).toContainEqual({
        kind: "set_profile_extension",
        setup: "hermes@research",
        target: "skill",
        name: "arxiv",
        enabled: false,
      }),
    );
  });

  it("treats only untouched bundled skills as built in", () => {
    expect(isUntouchedBuiltin(report, ["skill/hermes/notes"])).toBe(true);
    expect(isUntouchedBuiltin(report, ["plugin/hermes/google"])).toBe(true);
    expect(isUntouchedBuiltin(report, ["skill/opencode/deploy"])).toBe(false);
  });
});

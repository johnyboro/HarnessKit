import { describe, expect, it } from "vitest";
import { combine, type MachineReport, targets } from "@/lib/all-machines";
import type { SyncFile } from "@/lib/sync";

const file = (status: string, mode: SyncFile["mode"]): SyncFile => ({
  key: "codex:AGENTS.md",
  setup: "codex",
  path: "AGENTS.md",
  absolute: "/home/u/.codex/AGENTS.md",
  size: 1,
  own_share: false,
  share: { kind: "all" },
  own_mode: null,
  mode,
  status,
  library_profile: "p",
  root: "default",
  native_profile: null,
});

const machine = (
  env: string,
  name: string,
  files: SyncFile[],
): MachineReport => ({
  env,
  name,
  report: {
    items: [],
    untracked: [],
    default_mode: "manual",
    remote: null,
    revision: "r",
    machine: env,
    machines: [],
    setups: [],
    files,
    agents: [],
    builtin_plugins: [],
    profile_extensions: [
      {
        setup: "hermes@a",
        kind: "skill",
        name: "notes",
        enabled: env === "local",
        builtin: false,
      },
    ],
    peers: [],
  },
});

const both = [
  machine("local", "Desk", [file("current", "manual")]),
  machine("n1", "MiniPC", [file("needs_review", "automatic")]),
];

describe("all environments", () => {
  it("speaks for every machine and says where they differ", () => {
    const report = combine(both);
    expect(report.files[0]).toMatchObject({
      status: "needs_review",
      mode: "mixed",
      where: { names: ["MiniPC"], all: false },
    });
    expect(report.profile_extensions[0].enabled).toBe("mixed");
  });

  it("leaves out machines that take no part", () => {
    const report = combine([
      both[0],
      machine("n1", "MiniPC", [file("missing_root", "manual")]),
    ]);
    expect(report.files[0].status).toBe("current");
  });

  it("sends a setting to every machine that has the file", () => {
    const request = {
      kind: "set_file_mode",
      setup: "codex",
      path: "AGENTS.md",
    };
    expect(targets(request, both)).toEqual(["local", "n1"]);
    // Sharing is held by the library, so one machine records it.
    expect(targets({ kind: "share_file" }, both)).toBeNull();
  });
});

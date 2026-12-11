import { describe, expect, it } from "vitest";
import type { MachineReport } from "@/lib/all-machines";
import { missing } from "@/lib/missing";
import type { Candidate, SyncItem, SyncReport } from "@/lib/sync";

const candidate = (kind: "skill" | "mcp", name: string, agent: string) =>
  ({
    key: `${kind}/${agent}/${name}`,
    kind,
    agent,
    name,
    status: "new",
  }) as Candidate;

const machine = (
  env: string,
  name: string,
  untracked: Candidate[],
  more: Partial<SyncReport> = {},
): MachineReport => ({
  env,
  name,
  report: {
    items: [],
    untracked,
    default_mode: "manual",
    remote: null,
    revision: "r",
    machine: env,
    machines: [],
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
    files: [],
    agents: [],
    builtin_plugins: [],
    profile_extensions: [],
    peers: [],
    ...more,
  },
});

describe("what a machine lacks", () => {
  it("offers to copy a server another app there already has", () => {
    const found = missing(
      [
        machine("local", "Desk", [candidate("mcp", "web", "opencode")]),
        machine("n1", "Mini", [candidate("mcp", "web", "codex")]),
      ],
      "opencode",
    );
    expect(found).toMatchObject([
      { env: "n1", name: "web", fix: { type: "copy", agent: "codex" } },
    ]);
  });

  it("points at the machine that has a server nothing here does", () => {
    const found = missing(
      [
        machine("local", "Desk", [candidate("mcp", "web", "opencode")]),
        machine("n1", "Mini", []),
      ],
      "opencode",
    );
    expect(found[0].fix).toEqual({ type: "elsewhere", fromName: "Desk" });
  });

  it("installs a library skill that is absent", () => {
    const item = {
      key: "skill/opencode/deploy",
      kind: "skill",
      agent: "opencode",
      name: "deploy",
      status: "new_from_library",
      installed: false,
    } as SyncItem;
    const found = missing(
      [machine("local", "Desk", [], { items: [item] })],
      "opencode",
    );
    expect(found[0].fix).toEqual({ type: "install" });
  });

  it("checks what an agent is allowed to use", () => {
    const agents = [
      {
        key: "opencode:agents/a.md",
        setup: "opencode",
        path: "agents/a.md",
        name: "a",
        description: "",
        mode: "subagent",
        skills: { deploy: "allow" as const, "*": "deny" as const },
        mcp: {},
      },
    ];
    const found = missing(
      [machine("local", "Desk", [], { agents })],
      "opencode",
    );
    expect(found).toMatchObject([{ name: "deploy", fix: { type: "find" } }]);
  });
});

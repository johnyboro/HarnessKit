import { describe, expect, it } from "vitest";
import { isMergeable, mergeResults } from "../all-environments";
import type { Extension } from "../types";

function ext(over: Partial<Extension>): Extension {
  return {
    id: "1",
    kind: "skill",
    name: "research",
    description: "",
    source: { origin: "git", url: null, version: null, commit_hash: null },
    agents: ["codex"],
    tags: [],
    pack: null,
    permissions: [],
    enabled: true,
    trust_score: 90,
    installed_at: "",
    updated_at: "",
    source_path: null,
    cli_parent_id: null,
    cli_meta: null,
    install_meta: null,
    scope: { type: "global" },
    ...over,
  } as Extension;
}

describe("merging All environments", () => {
  it("reports presence and enabled state per environment, matching by identity not id", () => {
    const merged = mergeResults("list_extensions", [
      { id: "a", name: "box-a", value: [ext({ id: "x1" })] },
      { id: "b", name: "box-b", value: [ext({ id: "y9", enabled: false })] },
      { id: "c", name: "box-c", value: [] },
    ]) as Extension[];
    expect(merged).toHaveLength(1);
    expect(merged[0].environments).toEqual([
      { id: "a", name: "box-a", present: true, enabled: true },
      { id: "b", name: "box-b", present: true, enabled: false },
      { id: "c", name: "box-c", present: false, enabled: false },
    ]);
  });

  it("keeps same-named items from different projects separate and unions agents", () => {
    const merged = mergeResults("list_extensions", [
      { id: "a", name: "a", value: [ext({ agents: ["codex"] })] },
      {
        id: "b",
        name: "b",
        value: [
          ext({ agents: ["opencode"] }),
          ext({ scope: { type: "project", name: "p", path: "/p" } }),
        ],
      },
    ]) as Extension[];
    expect(merged).toHaveLength(2);
    expect(
      merged.find((m) => m.scope.type === "global")?.agents.sort(),
    ).toEqual(["codex", "opencode"]);
  });

  it("skips unreachable environments instead of failing the view", () => {
    const merged = mergeResults("list_extensions", [
      { id: "a", name: "a", value: [ext({})] },
      { id: "b", name: "b", error: "Unreachable" },
    ]) as Extension[];
    expect(merged[0].environments).toHaveLength(1);
  });

  it("only merges commands it understands", () => {
    expect(isMergeable("list_extensions")).toBe(true);
    expect(isMergeable("toggle_extension")).toBe(false);
    expect(() => mergeResults("toggle_extension", [])).toThrow();
  });
});

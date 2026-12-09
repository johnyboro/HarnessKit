import { describe, expect, it } from "vitest";
import { isMergeable, mergeResults, splitId } from "../all-environments";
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
    // Every environment's own row is kept, with an id that routes back to it.
    expect(merged.map((m) => m.id)).toEqual(["a~x1", "b~y9"]);
    expect(merged[0].environments).toEqual([
      { id: "a", name: "box-a", present: true, enabled: true },
      { id: "b", name: "box-b", present: true, enabled: false },
      { id: "c", name: "box-c", present: false, enabled: false },
    ]);
  });

  it("keeps same-named items from different projects apart", () => {
    const merged = mergeResults("list_extensions", [
      { id: "a", name: "a", value: [ext({ id: "1" })] },
      {
        id: "b",
        name: "b",
        value: [
          ext({ id: "2" }),
          ext({
            id: "3",
            scope: { type: "project", name: "p", path: "/p" },
          }),
        ],
      },
    ]) as Extension[];
    const project = merged.find((m) => m.scope.type === "project");
    expect(project?.environments?.map((e) => e.present)).toEqual([false, true]);
    expect(
      merged.find((m) => m.id === "a~1")?.environments?.map((e) => e.present),
    ).toEqual([true, true]);
  });

  it("splits composite ids back into environment and original id", () => {
    expect(splitId("env-1~abc~def")).toEqual({
      environment: "env-1",
      id: "abc~def",
    });
    expect(splitId("plain")).toBeNull();
    expect(splitId(undefined)).toBeNull();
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

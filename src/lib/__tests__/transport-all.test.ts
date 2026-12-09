import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { transport } from "../transport";

const calls: { url: string; body: unknown }[] = [];

beforeEach(() => {
  calls.length = 0;
  localStorage.setItem("HK_ENVIRONMENT", "all");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init: RequestInit) => {
      const body = JSON.parse(String(init.body));
      calls.push({ url, body });
      const json = url.endsWith("list_nodes") ? [{ id: "box-b" }] : {};
      return new Response(JSON.stringify(json), { status: 200 });
    }),
  );
});

afterEach(() => {
  localStorage.clear();
  vi.unstubAllGlobals();
});

describe("changes made while viewing All environments", () => {
  it("send each row's change to the environment that owns it, with its own id", async () => {
    await transport("batch_update_tags", {
      ids: ["local~1", "box-b~9", "box-b~10"],
      tags: ["x"],
    });
    expect(calls).toEqual(
      expect.arrayContaining([
        {
          url: "/api/batch_update_tags",
          body: { ids: ["1"], tags: ["x"] },
        },
        {
          url: "/api/node/box-b/batch_update_tags",
          body: { ids: ["9", "10"], tags: ["x"] },
        },
      ]),
    );
    expect(calls).toHaveLength(2);
  });

  it("gives a named setting the same value on every environment", async () => {
    await transport("set_agent_enabled", { name: "codex", enabled: false });
    const urls = calls.map((c) => c.url).sort();
    expect(urls).toEqual(
      [
        "/api/list_nodes",
        "/api/node/box-b/set_agent_enabled",
        "/api/set_agent_enabled",
      ].sort(),
    );
  });

  it("refuses edits that cannot be applied to every environment at once", async () => {
    await expect(
      transport("install_from_marketplace", { name: "x" }),
    ).rejects.toContain("single environment");
  });
});

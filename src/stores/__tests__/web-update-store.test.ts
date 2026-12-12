import { beforeEach, describe, expect, it, vi } from "vitest";

const transport = vi.fn();
vi.mock("@/lib/transport", () => ({ transport }));

const DISMISS_KEY_PREFIX = "hk-update-dismissed-v";

async function load() {
  vi.resetModules();
  return (await import("../web-update-store")).useWebUpdateStore;
}

describe("web-update-store", () => {
  beforeEach(() => {
    localStorage.clear();
    transport.mockReset();
  });

  it("starts with no update available", async () => {
    const state = (await load()).getState();
    expect(state.available).toBeNull();
    expect(state.checking).toBe(false);
    expect(state.showDialog).toBe(false);
    expect(state.dismissed).toBe(false);
  });

  it("stays quiet when the release is the one that runs", async () => {
    transport.mockResolvedValue({ tag: "hk-1", notes: "", available: false });
    const store = await load();
    await store.getState().checkForUpdate();
    expect(store.getState().available).toBeNull();
  });

  it("flags a different release with its notes", async () => {
    transport.mockResolvedValue({
      tag: "hk-2",
      notes: "## Changes",
      available: true,
    });
    const store = await load();
    await store.getState().checkForUpdate();
    expect(store.getState().available?.version).toBe("hk-2");
    expect(store.getState().available?.body).toContain("## Changes");
    expect(transport).toHaveBeenCalledWith("check_update");
  });

  it("does not flag anything when the check fails", async () => {
    transport.mockRejectedValue(new Error("offline"));
    const store = await load();
    await store.getState().checkForUpdate();
    expect(store.getState().available).toBeNull();
  });

  it("says so when the check fails, rather than that nothing is new", async () => {
    transport.mockRejectedValue(
      JSON.stringify({ kind: "Network", message: "rate limited" }),
    );
    const store = await load();
    await store.getState().checkForUpdate();
    expect(store.getState().error).toBe("rate limited");

    transport.mockResolvedValue({ tag: "hk-1", notes: "", available: false });
    await store.getState().checkForUpdate();
    expect(store.getState().error).toBeNull();
  });

  it("checks again after one already on its way when forced", async () => {
    let finish!: (value: unknown) => void;
    transport.mockReturnValueOnce(new Promise((resolve) => (finish = resolve)));
    transport.mockResolvedValueOnce({
      tag: "hk-3",
      notes: "",
      available: true,
    });
    const store = await load();
    const first = store.getState().checkForUpdate();
    const forced = store.getState().checkForUpdate(true);
    finish({ tag: "hk-1", notes: "", available: false });
    await Promise.all([first, forced]);
    expect(transport).toHaveBeenCalledTimes(2);
    expect(store.getState().available?.version).toBe("hk-3");
  });

  it("remembers a dismissed release", async () => {
    transport.mockResolvedValue({ tag: "hk-2", notes: "", available: true });
    const store = await load();
    await store.getState().checkForUpdate();
    store.getState().dismissUpdate();
    expect(localStorage.getItem(`${DISMISS_KEY_PREFIX}hk-2`)).toBe("1");
    expect(store.getState().dismissed).toBe(true);

    await store.getState().checkForUpdate();
    expect(store.getState().dismissed).toBe(true);
  });

  it("installs and waits for a restart", async () => {
    transport.mockResolvedValueOnce({
      tag: "hk-2",
      notes: "",
      available: true,
    });
    const store = await load();
    await store.getState().checkForUpdate();
    transport.mockResolvedValueOnce({
      tag: "hk-2",
      notes: "",
      available: false,
    });
    await store.getState().install();
    expect(transport).toHaveBeenLastCalledWith("install_update", {
      tag: "hk-2",
    });
    expect(store.getState().installed).toBe("hk-2");
    expect(store.getState().available).toBeNull();
  });
});

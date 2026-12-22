import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { transport } from "@/lib/transport";
import { EnvironmentList } from "../environment-list";

vi.mock("@/lib/use-server-info", () => ({ useServerInfo: () => null }));
vi.mock("@/lib/transport", () => ({
  forgetNodes: vi.fn(),
  isDesktop: () => false,
  transport: vi.fn(),
}));

it("edits an offline connection label without reconnecting", async () => {
  const node = { id: "peer", name: "Old", url: "http://localhost:7070" };
  vi.mocked(transport).mockImplementation(async (cmd) => {
    if (cmd === "list_nodes") return [node];
    if (cmd === "node_status") return { id: node.id, online: false };
    if (cmd === "rename_node") return { ...node, name: "Mini PC" };
    throw new Error(cmd);
  });
  render(<EnvironmentList />);
  fireEvent.click(await screen.findByRole("button", { name: "Edit Old" }));
  const input = screen.getByLabelText("Name");
  expect(input).toHaveValue("Old");
  fireEvent.change(input, { target: { value: " Mini PC " } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText("Mini PC")).toBeTruthy();
  expect(transport).toHaveBeenCalledWith("rename_node", {
    id: node.id,
    name: "Mini PC",
  });
});

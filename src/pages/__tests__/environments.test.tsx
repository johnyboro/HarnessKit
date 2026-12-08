import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { transport } from "@/lib/transport";
import EnvironmentsPage from "../environments";

vi.mock("@/lib/transport", () => ({ transport: vi.fn() }));

describe("environment overview", () => {
  it("keeps local discovery distinct from a remote environment's desired state", async () => {
    vi.mocked(transport).mockResolvedValue({
      local: { id: "local", name: "Desktop" },
      roots: [
        {
          selector: {
            harness: "hermes",
            root: "default",
            native_profile: "work",
          },
          path: "/fixture/.hermes/profiles/work",
          assets: [{ kind: "instructions", relative_path: "SOUL.md" }],
        },
      ],
      library: {
        revision: "1234567890abcdef",
        manifest: {
          profiles: {
            research: { name: "Research", harness: "codex" },
          },
          environments: {
            local: { name: "Desktop", profiles: [] },
            remote: { name: "Mini PC", profiles: ["research"] },
          },
        },
      },
    });

    render(<EnvironmentsPage />);
    const selector = await screen.findByRole("combobox", {
      name: "Environment",
    });
    expect(selector).toHaveValue("local");
    expect(screen.getByText("No assigned profiles.")).toBeInTheDocument();

    fireEvent.change(selector, { target: { value: "remote" } });
    expect(
      screen.getByText("Remote actual state is unknown."),
    ).toBeInTheDocument();
    expect(screen.getByText("Research · codex")).toBeInTheDocument();
    expect(screen.getByText("hermes · default · work")).toBeInTheDocument();
  });
});

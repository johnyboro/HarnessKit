import { fireEvent, render, screen, waitFor } from "@testing-library/react";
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
    expect(
      screen.getByText("Research · codex", { selector: "li" }),
    ).toBeInTheDocument();
    expect(screen.getByText("hermes · default · work")).toBeInTheDocument();
  });

  it("publishes the selected profiles and skill groups against the displayed revision", async () => {
    const manifest = {
      profiles: { research: { name: "Research", harness: "hermes" } },
      environments: { remote: { name: "Mini PC", profiles: [] } },
      skill_groups: { common: { name: "Common" } },
    };
    vi.mocked(transport)
      .mockResolvedValueOnce({
        local: null,
        roots: [],
        library: { revision: "initial", manifest },
      })
      .mockResolvedValueOnce({
        revision: "updated",
        manifest: {
          ...manifest,
          environments: {
            remote: {
              name: "Mini PC",
              profiles: ["research"],
              skills: { groups: ["common"] },
            },
          },
        },
      });
    render(<EnvironmentsPage />);
    fireEvent.click(
      await screen.findByText("Edit desired assignments", {
        selector: "summary",
      }),
    );
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Research · hermes" }),
    );
    fireEvent.click(screen.getByRole("checkbox", { name: "Common" }));
    fireEvent.click(
      screen.getByRole("button", { name: "Publish assignments to Git" }),
    );
    await waitFor(() => {
      expect(transport).toHaveBeenLastCalledWith(
        "update_environment_assignments",
        {
          change: {
            expected_revision: "initial",
            environment: "remote",
            profiles: ["research"],
            skill_groups: ["common"],
          },
        },
      );
    });
    expect(await screen.findByText("Skill group: Common")).toBeInTheDocument();
  });
});

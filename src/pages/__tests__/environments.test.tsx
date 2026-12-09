import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { transport } from "@/lib/transport";
import { SharedLibrary as EnvironmentsPage } from "../environments";

vi.mock("@/lib/transport", () => ({ transport: vi.fn() }));

describe("environment overview", () => {
  it("only shows actual state after the queried peer reports the selected identity", async () => {
    vi.mocked(transport)
      .mockResolvedValueOnce({
        local: null,
        roots: [],
        library: {
          revision: "initial",
          manifest: {
            id: "shared",
            profiles: {},
            environments: { remote: { name: "Remote", profiles: [] } },
          },
        },
      })
      .mockResolvedValueOnce({
        environment: { id: "other" },
        library_id: "shared",
      })
      .mockResolvedValueOnce({
        environment: { id: "remote" },
        library_id: "shared",
        node_name: "Remote",
        observed_at: "2026-12-09T12:00:00Z",
        roots: [{ harness: "hermes", root: "default", native_profile: "work" }],
        accepted_revision: "initial",
        last_sync: null,
      });
    render(<EnvironmentsPage />);
    fireEvent.click(
      await screen.findByText("Query live peer status", {
        selector: "summary",
      }),
    );
    fireEvent.change(screen.getByLabelText("Peer HTTPS URL or local tunnel"), {
      target: { value: "https://peer.example" },
    });
    const token = screen.getByLabelText("Read-only peer token");
    fireEvent.change(token, { target: { value: "peer-token" } });
    fireEvent.click(screen.getByRole("button", { name: "Query peer" }));
    expect(
      await screen.findByText(
        "This peer did not report the selected environment and library identity.",
      ),
    ).toBeInTheDocument();
    expect(token).toHaveValue("");
    expect(
      screen.getByText("Remote actual state is unknown."),
    ).toBeInTheDocument();

    fireEvent.change(token, { target: { value: "peer-token" } });
    fireEvent.click(screen.getByRole("button", { name: "Query peer" }));
    expect(
      await screen.findByText("hermes · default / work"),
    ).toBeInTheDocument();
    expect(
      screen.queryByText("Remote actual state is unknown."),
    ).not.toBeInTheDocument();
  });

  it("publishes per-document modes separately from the profile mode", async () => {
    const manifest = {
      profiles: {
        research: {
          name: "Research",
          harness: "hermes",
          documents: { "SOUL.md": null },
        },
      },
      environments: {},
    };
    vi.mocked(transport)
      .mockResolvedValueOnce({
        local: null,
        roots: [],
        library: { revision: "initial", manifest },
      })
      .mockResolvedValueOnce({ revision: "new", manifest });
    render(<EnvironmentsPage />);
    fireEvent.click(
      await screen.findByText("Manage library", { selector: "summary" }),
    );
    fireEvent.change(screen.getByRole("combobox", { name: "Library item" }), {
      target: { value: "research" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Profile policy" }), {
      target: { value: "manual" },
    });
    fireEvent.change(
      screen.getByRole("combobox", { name: "Sync mode for SOUL.md" }),
      { target: { value: "subscribe" } },
    );
    fireEvent.click(screen.getByRole("button", { name: "Publish to Git" }));
    await waitFor(() => {
      expect(transport).toHaveBeenLastCalledWith("edit_library", {
        edit: {
          expected_revision: "initial",
          change: expect.objectContaining({
            kind: "profile",
            policy: "manual",
            document_policies: { "SOUL.md": "subscribe" },
          }),
        },
      });
    });
  });

  it("stores download trust locally without also authorizing publication", async () => {
    vi.mocked(transport)
      .mockResolvedValueOnce({
        local: { id: "local", name: "Desktop" },
        roots: [
          {
            selector: {
              harness: "codex",
              root: "default",
              native_profile: null,
            },
            path: "/fixture/codex",
            assets: [],
          },
        ],
        library: {
          revision: "initial",
          manifest: {
            profiles: {
              research: {
                name: "Research",
                harness: "codex",
                documents: { "hooks.json": null },
              },
            },
            environments: {
              local: { name: "Desktop", profiles: ["research"] },
            },
          },
        },
      })
      .mockResolvedValueOnce({
        profile: "research",
        selector: { harness: "codex", root: "default", native_profile: null },
        trusted_documents: ["hooks.json"],
      });
    render(<EnvironmentsPage />);
    fireEvent.click(
      await screen.findByText("Local sync and trust", { selector: "summary" }),
    );
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "Trust automatic deployment for this path",
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save local binding" }));
    await waitFor(() => {
      expect(transport).toHaveBeenLastCalledWith("bind_library_profile", {
        binding: {
          profile: "research",
          root: "default",
          native_profile: null,
          trusted_documents: ["hooks.json"],
          publish_documents: [],
          trusted_skills: [],
        },
      });
    });
  });

  it("creates a skill group with exact followed repository paths", async () => {
    const manifest = { profiles: {}, environments: {} };
    vi.mocked(transport)
      .mockResolvedValueOnce({
        local: null,
        roots: [],
        library: { revision: "initial", manifest },
      })
      .mockResolvedValueOnce({ revision: "new", manifest });
    render(<EnvironmentsPage />);
    fireEvent.click(
      await screen.findByText("Manage library", { selector: "summary" }),
    );
    fireEvent.change(
      screen.getByRole("combobox", { name: "Library item type" }),
      { target: { value: "skill_group" } },
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
      target: { value: "Research" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Add member" }));
    fireEvent.change(
      screen.getByRole("textbox", { name: "Followed repository URL" }),
      { target: { value: "https://git.example/me/skills" } },
    );
    fireEvent.change(
      screen.getByRole("textbox", {
        name: "Repository-relative skill directory",
      }),
      { target: { value: "skills/research" } },
    );
    fireEvent.click(screen.getByRole("button", { name: "Publish to Git" }));
    await waitFor(() => {
      expect(transport).toHaveBeenLastCalledWith("edit_library", {
        edit: {
          expected_revision: "initial",
          change: {
            kind: "skill_group",
            id: null,
            name: "Research",
            members: [
              {
                repository: "https://git.example/me/skills",
                path: "skills/research",
              },
            ],
          },
        },
      });
    });
  });

  it("only offers to apply the exact incoming content after review", async () => {
    vi.mocked(transport)
      .mockResolvedValueOnce({
        local: { id: "local", name: "Desktop" },
        roots: [
          {
            selector: {
              harness: "hermes",
              root: "default",
              native_profile: "work",
            },
            path: "/fixture/work",
            assets: [],
          },
        ],
        library: {
          revision: "initial",
          manifest: {
            profiles: {
              research: {
                name: "Research",
                harness: "hermes",
                documents: { "SOUL.md": null },
              },
            },
            environments: {
              local: { name: "Desktop", profiles: ["research"] },
            },
          },
        },
      })
      .mockResolvedValueOnce({
        status: "ready_to_apply",
        incoming_sha256: "reviewed-hash",
        content: "Research instructions",
      })
      .mockResolvedValueOnce({ status: "applied" });
    render(<EnvironmentsPage />);
    fireEvent.click(
      await screen.findByText("Review tracked documents", {
        selector: "summary",
      }),
    );
    expect(
      screen.queryByRole("button", { name: "Apply reviewed content" }),
    ).not.toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", { name: "Review incoming content" }),
    );
    expect(
      await screen.findByText("Research instructions"),
    ).toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", { name: "Apply reviewed content" }),
    );
    expect(await screen.findByText("applied")).toBeInTheDocument();
    expect(transport).toHaveBeenLastCalledWith("review_library_document", {
      request: {
        profile: "research",
        path: "SOUL.md",
        root: "default",
        native_profile: "work",
        action: { kind: "apply", sha256: "reviewed-hash" },
      },
    });
  });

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

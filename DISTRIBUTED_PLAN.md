# Distributed HarnessKit implementation plan

Baseline: upstream v1.18.0, `4b0a4045e140ad1f5bd6df1fd2df958c69e8a51b`. The fork retains upstream history, attribution, and license. Use isolated `HARNESSKIT_HOME` fixtures and local bare Git remotes for development.

The original frontend built and all 374 frontend tests passed. The original CLI detected a fixture Hermes installation and its embedded web frontend returned HTTP 200 on loopback. Native desktop execution was not covered on this Linux host; upstream's desktop development instructions target macOS and Windows.

## Codebase audit

| Area | Finding and consequence |
| --- | --- |
| Architecture | `hk-core` owns adapters, scanning, SQLite, native deployment, Kits, repositories and auditing. `hk-cli` implements `hk` and starts Axum via `hk-web`; web embeds the built Vite frontend. `hk-desktop` uses Tauri commands over the same core. React/Zustand uses a transport abstraction. Put reconciliation in core, and keep CLI, web and desktop as interfaces to it. |
| Discovery | `AgentAdapter` exposes a single root, name, scope-specific paths and native readers. `scanner.rs` discovers skills, MCP, hooks and plugins; `config.rs` handles settings, rules, subagents and other config categories. Some discovery is intentionally broad for the local UI; create a narrower distributed inventory. |
| Native formats | Codex reads `config.toml`, hooks and agent TOML files. OpenCode reads JSONC (even for `.json`) and already discovers `agents/*.md` and `commands/*.md`. Hermes reads YAML, uses `SOUL.md` for instructions, and scans `skills/local`, the broader skill root and configured external directories. `deployer.rs` has format-specific writes and locking; existing installation paths do not establish distributed ownership or validate arbitrary remote changes. |
| Native roots | Codex and OpenCode currently select one hardcoded root; honor supported native overrides in the new inventory and allow explicit alternate root registrations. Discover Hermes `profiles/<name>` beside the default home, excluding tombstones and markerless directories according to the native profile registry. Native profile selectors are distinct from library profiles and custom agent files. |
| SQLite | `store/schema.rs` has extension IDs, `extension_agents` keyed by harness name, source metadata, settings, Kits and repository caches. `scanner.rs` coalesces extension rows for display. Those IDs do not identify a deployable profile, a repository-relative skill, or an environment; keep the distributed identifiers and deployment records separate. |
| Kits | `kits/service.rs`, `manifest.rs` and `zip_io.rs` implement snapshots, project installs and portable ZIPs; migration v6 explicitly removed refresh. Kits can also contain memory. Keep the existing workflows; persistent groups use live references and their own manifest. |
| Skills | `repositories.rs` caches followed repositories and offers item installation; `install.rs`, `updates.rs` and `auditor` provide install/update/audit behavior to reuse. Codex and OpenCode can see the same `~/.agents/skills`; report shared visibility independently from assignment ownership. |
| Background | `hk serve` and Tauri are long-lived entry points. No filesystem watcher or standalone reconciliation service is wired up. Core already depends on `notify`, `fs2`, `tempfile` and uses system Git. Reuse those before adding dependencies. |

Upstream [#188](https://github.com/RealZST/HarnessKit/issues/188) confirms single-root limitations. [#39](https://github.com/RealZST/HarnessKit/issues/39) proposes direct aggregation and startup service support; it does not provide a Git protocol. [#51](https://github.com/RealZST/HarnessKit/issues/51) was implemented as snapshot Kits, and [#186](https://github.com/RealZST/HarnessKit/pull/186) addressed discovering changes in followed skill repos. The upstream README lists more adapters and CLI enhancements; no open PR was listed during the audit.

## Phases and completion gates

1. **Foundation.** Verify upstream CLI and web startup with temporary state. Add a read-only profile-aware inventory with Hermes native discovery and distinct local selectors. Add a persisted environment identity and library asset identity independent of local paths. Make discovery usable from the CLI before integrating existing mutable extension operations. Verify the default and two named Hermes profiles can be distinguished.
2. **Library and manual deployment.** Use a dedicated checkout from system Git and a versioned manifest. Key library assets by library/profile UUID, harness, kind, and native relative path; use separate environment UUIDs and local selector bindings. Shared manifests describe desired state, not the environment's actual paths or trust grants. Start with a small allowlist and explicit importer, then add narrow format-specific projections for mixed config. Require confirmation for importing free-form content. Keep local-only fields on disk; do not copy credentials or materialize secrets in Git. Validate incoming and resulting native documents. Provide a review workflow and shared UI routes following existing navigation and transport patterns.
3. **Reconciliation.** Track base revision and content digest locally. Compare local, base, and incoming content; adopt equal existing content, leave unrelated existing files intact, and report divergent edits. Allow fast-forward pushes without force, use three-way merge only for appropriate content, and keep unresolved versions outside live paths. Use a per-checkout lock, atomic deployment and recoverable state transitions. Treat assignment or remote asset deletion as relinquishing management without deleting native files. Watch parent directories for atomic editor replacements; rescan on a timer and retry transport failures without advancing applied state. Expose one-shot, foreground service, status and selective publish via CLI. Resolve asset, profile and library policies in that order; default to manual and require independent local authorization for sensitive publication and application. Verify two-node, offline, direct-Git-edit, conflict and interrupted-write behavior.
4. **Skill groups.** Use stable origin plus repository-relative item path; compose multiple group references, explicit skill inclusions and exclusions. Resolve against followed repository indexes, retain existing audit and deployment flow, and surface shared paths. Never publish upstream changes implicitly. Test membership updates, same-name skills and absent harnesses.
5. **Management UI and optional peer status.** Share the library and environment UI between web and desktop. Edit desired assignments independently of node availability. Show actual state only when measured and timestamped; unknown and stale are explicit. Add authenticated status and sync requests only after Git-only operation is proven. Avoid arbitrary remote execution and keep peer availability irrelevant to reconciliation.
6. **Reliability and release.** Run the full acceptance matrix, including existing workflows and continued native operation with the service stopped. Document setup, trust, recovery and a Linux user-service example. Keep the existing desktop packaging and upstream update path.

No phase adds memory, sessions, conversation history or runtime state to the distributed inventory. Existing local-only views and Kits retain their upstream behavior.

## Foundation usage

```sh
hk environment init "Mini PC"
hk environment status
hk environment discover
```

`init` creates an identity in `~/.harnesskit/environment.json`; `discover` is read-only and lists the local Codex, OpenCode, and Hermes roots and candidate assets. It also checks absolute `CODEX_HOME`, `XDG_CONFIG_HOME`, `OPENCODE_CONFIG_DIR`, and `HERMES_HOME` overrides. For Hermes it lists live named profiles alongside the default root. This inventory does not imply that a file is safe to publish, that a harness executable is available, or that a profile is assigned.

Register other existing roots supported by your native launcher using **Manage additional native roots** or `hk environment add-root codex work /absolute/path`. Bind a profile with `hk library bind <profile-uuid> --root work`. Named profiles inside registered Hermes homes are also discovered. Bindings pin discovered paths; removing and re-registering a name at a different path requires rebinding before reconciliation. Removing a local registration leaves every native file intact.

## Git library metadata

The first library increment reads desired state. Create a Git branch with a root `harnesskit.json`, commit it using ordinary Git, then connect with `hk library connect <remote> --branch <branch>` (branch defaults to `main`). Example:

```json
{
  "version": 1,
  "id": "b954c710-f254-4f69-872c-b5c314c00d49",
  "profiles": {
    "3b28eadd-629f-45bc-9dcf-8fdab419ddb6": { "name": "Research", "harness": "hermes" }
  },
  "environments": {
    "c2151084-51c6-4d18-80c2-42f3db580c13": {
      "name": "Mini PC",
      "profiles": ["3b28eadd-629f-45bc-9dcf-8fdab419ddb6"]
    }
  }
}
```

Generate a new UUID for the library and each profile. Use the UUID from `hk environment status` for each environment key. `hk library refresh` accepts validated fast-forwards and `hk library status` reads the last accepted revision offline. The managed clone holds Git objects without checking out incoming files.

`hk library template` prints a starter manifest with a new library UUID and the local identity if one exists. Commit it as `harnesskit.json` in an ordinary authoring clone. The **Environments** page can create the local identity and connect to an existing Git branch; token authentication is required for these setup operations in web mode.

## First tracked asset: Codex reasoning effort

1. In `harnesskit.json`, add a profile with `"harness": "codex"` and `"assets": ["codex_reasoning_effort"]`, and assign its UUID to the environments that should receive it.
2. In an ordinary authoring clone, create `profiles/<profile-uuid>/config.toml` from `hk library export-codex-preference`. The export is a native TOML fragment containing only `model_reasoning_effort`; it never includes the rest of the machine's Codex configuration. Commit and push the fragment and manifest.
3. On each node, run `hk library refresh`, then `hk library codex-preference <profile-uuid>` to review local, last-applied, and incoming values. Add `--apply` to adopt a matching value or apply a safe update. Use `--root codex_home` to select the discovered `CODEX_HOME` override. A missing root stays pending; initializing or installing Codex remains a native workflow.
4. Edit the preference in the native file as usual. `hk library codex-preference <profile-uuid> --publish` fetches first and publishes only the selected preference when its shared value still matches the node's baseline. Git must have an author identity configured. If the branch advances between fetch and push, retrying checks the new revision. A conflict preserves the native and Git versions; resolve them with your native editor or ordinary Git. To adopt a resolved matching value as the new baseline, use `--apply`.

### Sync modes

| Mode | Local changes | Remote changes |
| --- | --- | --- |
| Untracked | Ignored | Ignored |
| Subscribe | Reported as local differences | Downloaded and applied when safe |
| Manual sync | Published only on explicit approval | Downloaded and applied when safe |
| Auto sync | Published automatically when authorized and safe | Downloaded and applied when safe |

Set the mode at the library, profile, or asset level in **Manage library**. An asset override takes precedence over its profile, and the profile takes precedence over the library. Git manifests use `untracked`, `subscribe`, `manual` (the default), and `automatic`; `manual_sync` and `auto_sync` are also accepted. A one-shot `hk library sync-codex-preference <profile-uuid>` follows the effective mode. Add `--watch` for foreground operation. It watches the native file's directory and polls every 30 seconds by default (`--poll-seconds` changes this). The bounded Codex value needs no extra publishing permission in Auto sync mode.

Automatic application never replaces a conflicting local edit or an invalid update. Local deletion is reported as drift; remove an asset from Git deliberately to withdraw it without deleting native copies.

The implementation merges the one supported field while preserving the original native TOML around it. The committed projection rejects additional keys and unrecognized values. Local ownership records bind a profile to a destination, including the last accepted Git revision and field value. Removing an assignment or deleting the native setting never deletes or republishes native data implicitly. Reassigning an already-managed root to another profile needs a future explicit ownership release workflow. The atomic native write checks for concurrent edits before replacement; it cannot lock out editors that ignore HarnessKit's locks.

Two-node integration coverage exercises export, assignment, a pending missing root, manual and automatic publication, offline status/reconnect, direct Git changes, conflicting values, and rejection of an incoming permission setting.

The shared web and desktop **Environments** page displays discovered roots and candidate assets separately from the last accepted Git revision and its desired assignments. Registered remote environments have unknown actual state. **Edit desired assignments** publishes profile and skill-group assignments to Git without contacting the target node. The same operation is available as `hk library assign <environment-uuid> --expected-revision <revision> --profile <uuid> --skill-group <uuid>` (repeat flags for multiple assignments). Both preserve individual skill inclusions and exclusions and reject edits against a stale revision. Web assignment writes require token authentication. The local view does not fetch automatically; use `hk library refresh` to pick up commits independently of an assignment edit.

**Desired-state history** shows the last 25 changes to `harnesskit.json` and their diffs from accepted Git history. It works offline and is also available through `hk library assignment-history` and `hk library assignment-diff <commit-id>`.

**Manage library** can register an already initialized local identity, create or update reusable profiles and skill groups, set a profile policy, and start tracking supported discovered documents. Every edit publishes a validated manifest against the revision displayed in the UI. Registration is also available as `hk library enroll --expected-revision <revision>`.

On systemd-based hosts, the foreground watcher can run in a user unit such as `~/.config/systemd/user/harnesskit-codex.service`. Replace the executable path and profile UUID with your own:

```ini
[Unit]
Description=HarnessKit Codex preference sync

[Service]
ExecStart=%h/.local/bin/hk library sync-codex-preference 3b28eadd-629f-45bc-9dcf-8fdab419ddb6 --watch
Restart=on-failure
RestartSec=10s

[Install]
WantedBy=default.target
```

Use the same account that owns the Codex config and can authenticate to the Git remote without a prompt. Containers can run the same foreground command without systemd. Stopping the watcher leaves the last native configuration in place.

For multiple profiles, bind each one locally with `hk library bind <profile-uuid> --root <root-selector>`; use `--native-profile <name>` to address a named Hermes profile. Then run `hk library sync` once, or `hk library sync --watch` as the foreground service. The **Local sync and trust** panel also saves bindings and runs a one-shot sync. Offline cycles report the fetch error and review the last accepted snapshot without publishing or applying a cached revision. `hk library bindings` lists local bindings; `unbind` leaves native assets untouched.

## Tracked native documents

Profiles can declare exact native document paths in `documents` (for example `"documents": {"SOUL.md": null}`). A null policy inherits the profile or library policy. Supported paths are Hermes `SOUL.md`; Codex `AGENTS.md`, `AGENTS.override.md`, `agents/*.toml`, and standalone `hooks.json`; and OpenCode `AGENTS.md`, Markdown agents in `agents/` or `agent/`, and Markdown commands in `commands/` or `command/`. Repository blobs live at `profiles/<profile-uuid>/<native-relative-path>`, keeping their native formatting intact. Named Hermes profiles are selected locally using `--native-profile`; different local names can bind to the same shared profile.

```sh
hk library document <profile-uuid> SOUL.md --native-profile research --show local
hk library document <profile-uuid> SOUL.md --native-profile research --publish-sha256 <local_sha256>
hk library refresh
hk library document <profile-uuid> SOUL.md --native-profile work --show incoming
hk library document <profile-uuid> SOUL.md --native-profile work --apply-sha256 <incoming_sha256>
```

By default the command reports status and hashes without printing document contents. The reviewed SHA workflow remains available for manual publication or a one-off download. Instructions can be downloaded automatically in every tracked mode. To allow automatic downloads of a sensitive agent, command, hook, or MCP fragment, grant trust once with `hk library bind … --trust-document <path>`. To allow a free-form document to publish in Auto sync mode, use the separate `--allow-document-publish <path>` grant. Both flags are repeatable and stored locally; granting download trust never grants upload permission. Changes to native agent permission, tool, or sandbox fields still require review. The publication check blocks recognizable literal credentials as an additional safeguard. Invalid native syntax and unresolved merge markers are rejected. Git removal withdraws the desired document without deleting the native copy; conflicts preserve both versions.

On the local environment's **Environments** page, **Review tracked documents** offers the same workflow for matching discovered roots. View the local or incoming content before publishing or applying it; the server uses that exact content digest. In web mode these operations require token authentication, and document responses are marked `no-store`.

When instructions diverge on both sides, **Preview three-way merge** uses the last applied Git revision as the common ancestor. The CLI equivalent is `hk library document <profile-uuid> <instruction-path> --show merge`; use `--apply-merge-sha256 <merge_sha256>` to deploy the reviewed merge. A clean merge preserves both edits and records the incoming version as the baseline, so the combined local edit still follows the chosen publication mode. Overlapping changes leave both versions intact and never write Git conflict markers into the native file.

Standalone Codex hooks accept supported native command-hook groups only. Trust or one-off approval is local to the node. Syncing the file does not run its commands or alter the harness's hook-enablement settings.

### Remote MCP settings

An OpenCode profile can also track a synthetic native fragment path, such as `"documents": {"mcp/research.jsonc": "manual"}`. The Git fragment contains exactly the selected server in native OpenCode syntax:

```json
{"mcp":{"research":{"type":"remote","url":"https://mcp.example.com/api","oauth":false}}}
```

Only credential-free HTTPS endpoints with OAuth disabled are supported. Local command execution, headers, OAuth, and embedded URL credentials are rejected. The fragment uses the same reviewed-SHA workflow as a document. Applying it changes only the named server in the selected OpenCode JSON/JSONC file, leaving other MCP entries and configuration in place. If both local config variants exist, the operation requires the local precedence to be resolved first.

Codex profiles can track `"mcp/research.toml"` in the same way, using a native fragment with a single `[mcp_servers.research]` table and a credential-free HTTPS `url`. Applying the fragment changes only that server in `config.toml` and preserves comments and unrelated settings. Both fragment types follow the four sync modes and the same local trust rules as other sensitive assets.

Hermes profiles can track `"mcp/research.yaml"` with a native `mcp_servers: { research: { url: "https://mcp.example.com/api" } }` fragment. The fragment may also set `enabled` or opt into `transport: sse`. The YAML edit preserves comments, uses the selected named profile, and is verified against the expected configuration before replacement. Command execution, headers, and credentials stay outside the shared fragment.

Hermes profiles can track `"settings/max-turns.yaml"` with `agent: { max_turns: 75 }`. The bounded integer is the only shared value. Codex profiles can track `"plugins/example@local.toml"` with `[plugins."example@local"]` and `enabled = true`. This only updates the declaration; it does not install plugins or configure marketplaces. A change to the declaration requires explicit review even with standing trust. Both projections preserve unrelated native settings.

### Whole configuration files

A profile can track an entire native configuration file: `config.toml` (Codex), `config.yaml` (Hermes) or `opencode.json`/`opencode.jsonc` (OpenCode), for example `"documents": {"config.toml": "manual"}`. The file is never copied verbatim. HarnessKit parses it and splits it into a **shared projection** and **local-only values**:

- Local-only by default: anything whose key suggests credentials (`key`, `token`, `secret`, `password`, `auth`, `cookie`, `header(s)`, `env`, `oauth`, ...), and machine-specific absolute paths. A profile can add dotted patterns in `local_only`, where `*` matches one segment, such as `"mcp_servers.*.cwd"` or `"projects"`.
- Only the projection is hashed, published and compared, so a different API key or home directory on another machine is never drift.
- Deployment edits just the changed projected keys inside the live file. Local-only values and, for TOML and JSONC, comments survive. A deployment is rejected if the local-only part would differ afterwards.
- Settings that change what code runs or what is permitted (sandbox, approvals, permissions, hooks, plugins, MCP, providers, URLs, shell and similar) are sensitive: they follow the standing-trust rules for hooks and MCP and need explicit review otherwise.
- Conflicts use a three-way merge on the projection. A clean merge is validated before deployment; an unsafe one preserves both versions and is reported. Conflict markers never reach the live file.
- A profile that tracks a whole config file cannot also track fragments (`mcp/`, `plugins/`, `settings/`) of the same file, so there is a single owner for each setting.

### Recovering a sync

- If Git is offline, `hk library status` shows the last accepted revision. Check the `fetch_error` in `hk library sync`; rerun sync once the remote is reachable.
- If an update is rejected because the upstream branch was rewritten, restore a fast-forward history on the remote. Use a revert commit for rollbacks so other environments can accept the change.
- On a local conflict, review both versions before editing. For instruction files, preview the three-way merge and apply the reviewed digest if the merge is clean. For other file types, save the local edit separately and make the reviewed change in the native harness or the Git authoring clone.
- Back up native files and `~/.harnesskit` before relocating a root. Rebind the profile at its new location and review its pending changes before regranting trust.

## Persistent skill groups

Define `skill_groups` as a map from group UUID to `{ "name": "...", "members": [...] }`. A member contains an exact followed repository URL and a repository-relative skill directory, for example `{"repository":"https://git.example/me/skills.git","path":"skills/research"}`. Use `"."` for a single skill at a repository root. Profiles and environments can reference group UUIDs via `"skills": {"groups": [...]}`, add individual references with `include`, and remove references with `exclude`. Profile exclusions apply first; environment includes and exclusions then override the resulting set.

Follow a repository in the existing Repositories view or with `hk library follow-skill-repository <url>`. Use the printed URL in the manifest. The group resolves packages from that local cache; the shared manifest never causes a node to clone a repository it has not explicitly followed. `hk library skills <profile-uuid>` plans the current assignments. With `--repository <url> --skill-path <path>`, it shows the selected skill and audit findings; add `--approve-sha256 <hash>` to install or safely update that exact content. Group membership changes appear after `hk library refresh`. Repositories can still be refreshed through the existing Repositories view.

Use `hk library bind … --trust-skill '<followed-repository-url>#<repository-path>'` to allow a specific skill to download automatically in any tracked mode. The service refreshes the followed cache, blocks automatic deployment on high or critical audit findings, preserves unrelated or edited skills, and leaves copies installed when assignments are removed. You can refresh a source explicitly with `hk library refresh-skill-repository <url>`.

On Linux and macOS, HarnessKit stages supported multi-file bundles and atomically installs or swaps the complete directory. Package reviews show every file and its digest, and the approval covers all file paths, bytes, and executable modes. Reference, asset, and template files are supported; scripts and other active content require explicit approval of every new bundle revision. Symlinks, submodules, runtime paths, and unsupported files are excluded from this workflow. On other platforms, standalone Markdown remains supported and multi-file bundles use the existing manual installer. A Codex deployment targets `~/.agents/skills`, which OpenCode and other harnesses may also see; the plan marks that location as shared. Local edits to installed skills are reported and are never sent back to their source repositories.

Open **Review assigned skills** under **Local sync and trust** to see desired packages, their source revision, individual text files, and audit findings. Approval submits the digest of the complete reviewed bundle. The CLI can show an individual file with `hk library skills <profile-uuid> --repository <url> --skill-path <directory> --show-file <file>`.

## Optional live peer status

Start the remote web instance with `hk serve --peer-token-file ~/.harnesskit/peer-token`. The file needs an independently generated token (at least 32 characters) and owner-only permissions on Unix. Keep normal web authentication enabled; the peer token grants access only to the status endpoint. The token is never placed in the Git library.

Query it from the remote environment's **Query live peer status** panel, or with `hk library peer-status https://node.example --token-file <local-token-file>`. HTTPS and loopback HTTP tunnels are accepted; redirects are refused. Status shows observed harness and profile names and a timestamped summary of the last headless reconciliation. The UI checks the returned environment and library identities, and labels a report from a different revision. It does not expose native filesystem paths or command execution. Git synchronization is independent of this endpoint.

## Local-first library, direct delivery and synced items

This section supersedes the earlier design where the two differ.

- Every machine keeps its own library, a Git repository under
  `~/.harnesskit/library`, created automatically. A remote is optional: it adds
  an always-online copy and backup.
- Registered environments trade history directly over the HarnessKit API
  (`library_export` / `library_import`, Git bundles, token required). Whoever has
  the other registered pulls and pushes every 20 seconds, so only one side needs
  the registration. `nodes.json` still holds the tokens.
- Histories are merged per unit (one file, or one skill directory). If both sides
  changed a unit, the newer commit stays in the library, the other hash is
  recorded in `state.json`, and the machine holding it reports a conflict. Its
  files are not touched until a version is chosen.
- Skills are stored whole under `skills/<agent>/<name>/` (`shared` for
  `~/.agents/skills`). `.env*`, keys, symlinks, `node_modules` and `.git` stay
  local; a file that looks like it holds a secret blocks publication. MCP servers
  sync their on/off state only, because their definitions live in config files.
- `state.json` holds the on/off value wanted everywhere. A toggle on one machine
  is that machine's exception; a toggle in "All environments" changes the shared
  value.
- Each machine picks a mode per item: Off, Receive only, Ask first, Auto sync
  (`items.json`, `bindings.json`; never shared). On/off changes made for all
  machines apply in every mode except Off.
- Anyone who can write to the library (the remote, or a machine's API token) can
  change what an Auto machine runs. Use Ask first where that matters.

The Advanced panels are gone from the UI. Profiles remain internal, and the CLI
still exposes the lower-level commands.

## Setups, sharing and agents (December 2026)

This replaces the item and file lists on the Environments page.

- **Setup**: one harness, or one named Hermes profile. Its files, skills and MCP
  servers follow it.
- **Share with** (same on every machine): all machines, selected machines, or
  this machine only. Only "this machine only" keeps something out of the
  library; "selected" is not secrecy, since library history is copied everywhere.
- **New on this machine**: Share with is local by default. Only newly discovered
  setups on Auto inherit an outgoing audience. Changing it never republishes
  known setups, replaces an audience, or removes a setup from other machines.
- **No sync** pauses native sync in both directions. At machine or setup level
  it takes precedence over existing overrides without erasing them. Resume a
  paused machine individually; bulk mode changes skip it. The shared Git history
  is still replicated. This is not access control: direct administration of a
  machine (including installing or removing extensions) is separate from sync.
- **This machine** (per machine): Auto, Ask first, Receive only, No sync. Named Hermes
  profiles inherit the machine default like other setups. Set an explicit
  mode before enabling Auto if a same-named profile has a different purpose.
- Files (agents, instructions, settings) can differ from their setup in both.
- A shared setup on Auto publishes new skills and MCP servers by itself.
  Untouched Hermes bundled skills (`skills/.bundled_manifest`) never sync.
- Deleting a skill on Auto deletes it elsewhere (with a backup); Ask first only
  reports it. A missing skills folder, or more than three at once, never deletes.
- Agent access: OpenCode agent permission rules for skills and MCP servers;
  Codex `[[skills.config]]` for skills only.
- Pages: sharing and agents on Agents, item status on Extensions, machines,
  default mode and remote copy on Environments.


## Receiving remote requests

Use the receiving machine's `~/.harnesskit/node-token` when adding it, not its
web login. Node tokens cannot administer the registry, proxy through the node,
change its remote policy or install program updates. Existing registrations
using web tokens still work; replace them to separate credentials.

Environments → Remote management requires an authenticated, direct owner
connection on loopback by default. For headless machines run `hk serve --host
<tailscale-IP> --allow-remote-owner`. This keeps loopback and adds the named
address for the owner. It will not accept a wildcard, `--no-token` or `--node-host`.
The web token grants owner access even when node management is disabled; do
not share it with nodes. Use a protected network: the flag does not enable TLS.
Node tokens and forwarded requests never gain owner permissions from this option.
The setting is local (`~/.harnesskit/remote-access.json`).
Full preserves existing behavior. Read-only allows inventory/status and the
library list, rejects writes, and declines inbound bundle exchange. Disabled
rejects remote API access. These options do not stop outgoing connections:
No sync is still needed to pause local deployment and publication. Do not put
a proxy that makes remote clients appear local in front of the owner listener.
`hk serve --node-host <private-IP>` adds a node-token-only listener on that IP
while leaving the owner UI on loopback. Use a protected network such as Tailscale.

## Updating the program

`hk update` (and the Update button in Settings) replaces the running `hk` with
a newer compatible GitHub release of a configured repository (`owner/name`, default
`johnyboro/HarnessKit`, chosen in Settings, `hk update --repo … --save`, or the
`HK_UPDATE_REPO` variable which also locks the choice). The download must match
the SHA-256 digest GitHub lists for the file; a release without one is refused.

Source builds accept only higher stable semantic versions (e.g. `hk-v1.19.0`).
The release workflow embeds `HK_RELEASE_TAG`; `hk-test-N` builds follow only
higher test numbers. A different checksum alone is not a newer version.

Trust boundary: whoever holds a node's web token can pick the source repository
and install from it, which is as powerful as running a program as that user.
For that reason the update commands (`get_update_source`, `set_update_source`,
`check_update`, `install_update`) are local to the node that serves the page and
are never forwarded to other nodes, and a token-less server refuses to change the
source or install. `GH_TOKEN` is only ever sent to `api.github.com`.

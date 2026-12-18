# Project actions on macOS

LocalVault can issue a fixed authenticated HTTPS POST on behalf of a connector. The connector learns whether the destination returned a successful HTTP status. It receives no token, endpoint, response headers or body. This confirms acceptance of the request, not completion of a remote job.

## Connect once

1. Enable MCP in Settings → Developer → General. Choose a vault that permits agents. Keep the desktop app unlocked for execution.
2. Run an isolated connector per agent through your MCP host. For example, configure the LocalVault executable with arguments `["--agent-profile", "editor"]`. The profile uses a signing key in the macOS Keychain and exposes only the project tools. Profile names use letters, digits, underscores and hyphens.
3. Call `project_actions` with the vault UUID. On first contact LocalVault refuses access and returns the connector fingerprint. In Developer → Agents select the same vault, refresh, match the fingerprint, and approve the connector with a recognizable name. Pending requests expire after five minutes.
4. Choose the default permissions for all verified connectors. These permissions apply to existing and future projects in this vault. A specific agent and project rule wins. When two separate exceptions intersect, the more restrictive rule wins. Remove an override with Inherit.
5. In Developer → Projects select an environment and action. Bind a project slug, variable name, fixed HTTPS URL and Bearer token. Names accept letters, digits, dots, underscores and hyphens. Use a public service URL without credentials, query parameters, fragments or custom ports. Never put secrets in the path. Only use destinations you control and trust with the token. Bind a narrowly scoped service token to each operation.

The initial actions are `test` for development, `preview` for preproduction and `publish` for production. The first two allow approved agents by default. Production and custom actions require confirmation until you change the rule. A one-use value lasts at most two minutes and expires on lock. A failed request also consumes it. Use a separate binding for a temporary value.

## Tool inputs

`project_actions` takes `vault_id` and an optional `project`. Each result contains the project, action and whether approval is required.

`run_project_action` takes `vault_id`, `project` and `action`. Example arguments for an isolated test vault:

```json
{"vault_id":"00000000-0000-4000-8000-000000000001","project":"sample","action":"test"}
```

LocalVault rejects caller-supplied headers, URLs, scripts, request bodies and identity fields. Requests do not follow redirects. Check the destination before retrying an ambiguous outcome.

## Security boundary

- A shared MCP connection represents one identity. Isolate profiles in the host and restrict which connector each client can invoke. A profile identifies a connector, not an operator with unrestricted shell access to the same OS account. Do not authorize the shared bridge if clients must have distinct permissions.
- These permissions protect project bindings. Ordinary item tools and existing copies of a key in ordinary vault items retain their separate access rules. Never grant a client access to a second copy of the value through other tools.
- Bindings, settings and recent activity are encrypted locally under the selected vault's keys. They are separate from synchronized items. Retain recovery access at the issuing service. Local activity is authenticated but does not detect replacement of the entire file with a previously valid snapshot.
- Review activity after changing a connector or a rule. Revocation blocks new operations. It cannot recall requests already sent to a service.

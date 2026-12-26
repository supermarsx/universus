# AI assistants (MCP)

An assistant that speaks the Model Context Protocol can read the game for you and, if you and the operator allow it, act in it. There are two servers: one for players, one for staff. A tool can do exactly what its owner can do on the site, never more. The rules are [MCP-001 to MCP-022](../specification/spec-accounts-admin.md#6-mcp).

## For players

### Connect

**With a client that can sign in by itself** (OAuth): add the address of the server, which is shown under "Account", "Assistants" (`/account/assistants`). The game opens, shows what the assistant wants, and you decide. This works only where the site has HTTPS and its operator has set the address.

**With a token**, for every other client:

1. Open "Account", "Assistants". Choose a name, what the assistant may do, and for how long: 30 days unless you say otherwise.
2. Copy the token. It is shown only once.
3. Add a server of the type "streamable HTTP" to your client, with the address shown there and the header
   `Authorization: Bearer <token>`.

You can have 10 tokens. End one on the same page, and its next request fails. A ban, a new password or a change of the second factor ends them too.

### Clients that launch a local process

The player endpoint uses Streamable HTTP. A stdio client needs a local bridge.
Install Node.js 22 or newer and make sure the client can run `npx`. Set
`UNIVERSUS_AUTH` in the client's private environment to `Bearer ` followed by
the token. In **Assistants and apps**, copy the stdio configuration into
the client's MCP settings. Merge its `universus` entry with any existing
`mcpServers` entries. The equivalent configuration looks like this.

```json
{
  "mcpServers": {
    "universus": {
      "command": "npx",
      "args": ["-y", "mcp-remote@0.19.1", "https://universus.example/mcp", "--transport", "http-only", "--header", "Authorization:${UNIVERSUS_AUTH}"]
    }
  }
}
```

Replace the example URL with the displayed server address. The
[mcp-remote bridge](https://github.com/geelen/mcp-remote) receives your token.
Keep secrets out of the config and command line. Restart the client and list
its tools. For a 401 check the token and expiry. For a 403 check the tool grant
and server policy. For a connection error verify the URL, HTTPS and allowed host.

### How often an assistant can act

All tokens for the same account in one universe share a rolling 60-second
limit of **120 tool calls and resource reads combined**. Up to **20** of those
calls can change the game or mark messages as read. This applies to both
player and staff tools over HTTP, including requests through a stdio bridge.
The server sends the limits to clients during initialization. Server policies
and individual game actions can impose lower limits.

If an assistant reaches a limit, pause its requests for at least the number of
seconds in `data.answer.retryAfterSeconds` on the tool result or resource
error. The shared HTTP limit of 1,200 requests per IP address per minute can
also return HTTP 429 with a `Retry-After` header. For the same order, reuse
the original `commandId` when retrying to avoid placing it twice.

### What it can do

Token presets select groups. Expand a group to select individual tools instead.
An individual tool grant stays limited to that name. A whole group includes future
tools in that group. The server enforces the same restrictions when listing and
calling tools. Each token accepts up to 50 groups or individual grants.

| You allow | It can |
| --- | --- |
| `empire:read` | Planets, buildings, research, units, production, achievements |
| `fleet:read` | Fleets, flights and attacks on the way |
| `galaxy:read` | The map |
| `reports:read` | Battle and spy reports |
| `messages:read` | Inbox and notifications. Opening a message marks it as read |
| `alliance:read`, `market:read`, `rankings:read` | Alliance, market, rankings |
| `empire:write` | Build, research, order units, cancel |
| `fleet:write` | Send and recall fleets, missiles, joint attacks |
| `market:write`, `messages:write`, `alliance:write` | Trade, write, act in the alliance |

At first the operator allows reading only; then tools that write are not even listed. No assistant can buy anything, spend Dark Matter, chat, start a vacation, or change your account, password or privacy settings.

### Be careful

- What an assistant reads goes to the company that runs it.
- Messages and names come from other players and may be written to trick an assistant. The server marks such text, but not every assistant heeds that. Do not let it fly attacks or trade while it reads messages from strangers.
- It has the same limits as you: requests a minute, launches an hour, fleet slots.
- What it does is marked in your history. Using an assistant this way is no cheating. A program that plays the site in your browser is.

## For staff

1. A superadmin switches the staff server on (admin site, "Assistants") and writes the rules. At first it is off, and the first rules allow only reading.
2. You need an approved second factor. Make a token on the same page, with only the rights you need. It lives at most 7 days under the first rules.
3. Connect as above, with the address of the staff server, from an allowed network.

Your permissions count as they are at each call, and each call is on record under your name.

**Review changes in Approvals.** Staff tools submit changes for review, except when adding a case note, assigning a case or retrying a fleet. Each request expires after 15 minutes. The reviewer must confirm their identity and have permission both to approve and to make the change. Normally another person reviews it. On a single database server, a global admin or superadmin with approval rights may review their own request if there is no other administrator or approver. A second administrator who is signed out still counts. An assistant cannot approve a request itself.

Data about players goes to the company behind your assistant. Use only one with which the operator has a contract.

## For the operator

| Setting | Meaning |
| --- | --- |
| `MCP_PORT`, `MCP_STAFF_PORT` | 3020 and 3021, published on this machine only |
| `MCP_PUBLIC_URL` | The address for players. The site itself passes `/mcp` on, so `<PUBLIC_SITE_URL>/mcp` needs no other proxy. With https it also switches OAuth on |
| `MCP_ALLOWED_HOSTS` | The host name in that address; others are refused |
| `MCP_STAFF_PUBLIC_URL`, `MCP_STAFF_ALLOWED_HOSTS` | The same for staff. Keep that server inside your network or VPN |
| `MCP_ALLOWED_ORIGINS` | Only for clients that are web pages |

**Rules.** On the page "Assistants" each rule names whom it is for, which tools, limits for amounts, hours and how often, and says allow, deny or ask. Deny wins, then ask, then allow; what no rule names is denied. There is a budget of ships or resources a day. Every version is kept, can be compared and brought back. "Test" shows what would happen to a call, and why.

To let players' assistants play, add a rule that allows the tools that write, best with a budget. To stop everything, switch the server off; it counts for the next call.

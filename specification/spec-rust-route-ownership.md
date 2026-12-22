# Route ownership

Part of the [specification](spec.md). The table is the target: which crate serves each route family and which requirements define it. It does not say that every route works today. The earlier table of route files of the old backend is summarised in [spec-history.md](spec-history.md#1-the-first-design).

- **API-001** [PLAN] Each route module exports its router and its access rules. The list of access rules is assembled from the modules.
- **API-002** [PLAN] One route family has one owner module. Old aliases stay only if a page or client uses them.
- **API-003** [PLAN] A route that only returned fixed data is replaced by the real function or removed, together with its test.

| Route family | Crate and module | Requirements |
| --- | --- | --- |
| `/health`, `/ready`, `/metrics` | every service | OPS-002, OPS-003 |
| `/api/auth`, `/api/account` | `app-api-gateway`: `auth`, `account`, `second_factor`, `oauth` | IDN-001 to IDN-033 |
| `/api/appeals` | `app-api-gateway`: `appeals` | ANT-010 to ANT-012 |
| `/api/privacy` | `app-api-gateway`: `privacy` | PRV-001 to PRV-020 |
| `/api/users`, `/api/player-blocks` | `app-api-gateway`: `users`, `player_blocks` | RNK-009, MSG-005 |
| `/api/universe`, `/api/galaxy`, `/api/debris` | `app-api-gateway`: `universe`, `galaxy`, `debris` | UNI-001 to UNI-012, DEB-001 to DEB-005 |
| `/api/planets`, `/api/research`, `/api/shipyard` | `app-api-gateway`: `planets`, `research`, `shipyard` | PLN-001 to PLN-010, BLD-001 to BLD-012, RES-001 to RES-006, SHP-001 to SHP-009 |
| `/api/fleet`, `/api/acs`, `/api/reports` | `app-api-gateway`: `fleet`, `acs`, `reports` | FLT-001 to FLT-026, ACS-001 to ACS-012, ESP-006, CMB-018 |
| `/api/moons` | `app-api-gateway`: `moons` | MOO-001 to MOO-048 |
| `/api/rips` | withdrawn | Replaced by the fleet mission (MOO-036) |
| `/api/alliances` | `app-api-gateway`: `alliance` | ALL-001 to ALL-014 |
| `/api/messages`, `/api/chat`, `/api/notifications` | `app-api-gateway`: `messages`, `chat`, `notifications` | MSG-001 to MSG-009, CHT-001 to CHT-010, NOT-001 to NOT-007 |
| `/api/leaderboard`, `/api/achievements` | `app-api-gateway`: `leaderboard`, `achievements` | RNK-001 to RNK-010, ACH-001 to ACH-014 |
| `/api/marketplace` | `app-api-gateway`: `marketplace` | MKT-001 to MKT-013 |
| `/api/shop`, `/api/payments` | `app-api-gateway`: `shop`, `shop_enhanced`, `payments` | PAY-001 to PAY-020, PRM-001 to PRM-008, COS-001 to COS-012 |
| `/api/ads` | `app-api-gateway`: `ads` | ADS-001 to ADS-014 |
| `/api/themes` | `app-api-gateway`: `themes` | UIX-010 to UIX-012 |
| `/api/config`, `/meta/balance` | `app-api-gateway`: `config` | SET-001 to SET-008 |
| `/api/analytics` | `app-api-gateway`: `analytics`; `app-analytics-worker` | ANA-001 to ANA-004 |
| `/api/mcp` | `app-api-gateway`: `mcp` (tokens); `app-mcp-gateway` (servers) | MCP-001 to MCP-022 |
| `/api/realtime` and WebSocket | `app-realtime-gateway` | RTM-001 to RTM-010 |
| `/api/shards` | `app-admin-api` for staff; nothing public | SHD-015 to SHD-018 |
| `/api/admin` | `app-admin-api` | ADM-001 to ADM-018, RBA-001 to RBA-012, ACT-001 to ACT-019 |
| `/api/admin/bots` | `app-admin-api`; `app-bot-api` on its own port only, for status and playing now | BOT-001 to BOT-010 |
| Player pages, planet images | `app-web-frontend` | UIX-001 to UIX-016, IMG-010 to IMG-013 |
| Admin pages | `app-admin-web` | ADM-001 to ADM-018 |

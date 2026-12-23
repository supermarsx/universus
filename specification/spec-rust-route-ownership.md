# Route ownership

Part of the [specification](spec.md): which crate serves each route family, and which requirements define it. The table of the old backend is summarised in [spec-history.md](spec-history.md#1-the-first-design).

- **API-001** [PLAN] Each route module exports its router and its access rules. The list of access rules is assembled from the modules.
- **API-002** [PLAN] One route family has one owner module. Old aliases stay only if a page or client uses them.
- **API-003** [PLAN] A route that only returned fixed data is replaced by the real function or removed, together with its test.

| Route family | Crate and module | Requirements |
| --- | --- | --- |
| `/health`, `/ready` | every service | OPS-002 |
| `/metrics` | every service, only on port 9464 inside the network | OPS-003 |
| `/api/auth`, `/api/account` | `app-api-gateway`: `auth`, `account`, `second_factor`, `oauth`, `staff_view` | IDN-001 to IDN-033, ACT-011 |
| `/api/appeals` | `app-api-gateway`: `appeals` | ANT-010 to ANT-012 |
| `/api/privacy` | `app-api-gateway`: `privacy` | PRV-001 to PRV-022 |
| `/api/communications`, `/api/webhooks/email`, `/api/webhooks/sms` | `app-api-gateway`: `communications` | DLV-001 to DLV-010 |
| `/api/users`, `/api/player-blocks`, `/api/player-reports` | `app-api-gateway`: `users`, `player_blocks` | RNK-009, MSG-005, MSG-007 |
| `/api/universe`, `/api/galaxy`, `/api/debris` | `app-api-gateway`: `universe`, `galaxy`, `debris` | UNI-001 to UNI-012, DEB-001 to DEB-005 |
| `/api/planets`, `/api/research`, `/api/shipyard` | `app-api-gateway`: `planets`, `colonies`, `research`, `shipyard` | PLN-001 to PLN-010, BLD-001 to BLD-012, RES-001 to RES-006, SHP-001 to SHP-009 |
| `/api/fleet`, `/api/acs`, `/api/depot`, `/api/missiles`, `/api/reports`, `/api/combat` | `app-api-gateway`: `fleet`, `acs`, `missiles`, `reports`, `simulator` | FLT-001 to FLT-027, ACS-001 to ACS-012, SHP-008, ESP-006, CMB-018, CMB-020 |
| `/api/moons` | `app-api-gateway`: `moons` | MOO-001 to MOO-048 |
| `/api/alliance`, `/api/alliances` | `app-api-gateway`: `alliance` | ALL-001 to ALL-014 |
| `/api/messages`, `/api/chat`, `/api/notifications` | `app-api-gateway`: `messages`, `chat`, `notifications` | MSG-001 to MSG-009, CHT-001 to CHT-010, NOT-001 to NOT-007 |
| `/api/leaderboard`, `/api/achievements` | `app-api-gateway`: `leaderboard`, `achievements` | RNK-001 to RNK-010, ACH-001 to ACH-014 |
| `/api/marketplace` | `app-api-gateway`: `marketplace` | MKT-001 to MKT-013 |
| `/api/shop`, `/api/payments`, `/api/webhooks/payments/:provider` | `app-api-gateway`: `shop`, `shop_enhanced`, `payments` | PAY-001 to PAY-020, PRM-001 to PRM-009, COS-001 to COS-012 |
| `/api/ads` | `app-api-gateway`: `ads` | ADS-001 to ADS-014 |
| `/api/themes` | `app-api-gateway`: `themes` | UIX-010 to UIX-012 |
| `/api/config`, `/api/meta`, `/meta/balance` | `app-api-gateway`: `config` | SET-001 to SET-008 |
| `/api/analytics` | `app-api-gateway`: `analytics`; `app-analytics-worker` | ANA-001 to ANA-004 |
| `/api/mcp` | `app-api-gateway`: `mcp`, `mcp_oauth` (tokens and permission); `app-mcp-gateway` (servers) | MCP-001 to MCP-022 |
| `/api/realtime` and the WebSocket `/ws` | `app-realtime-gateway` | RTM-001 to RTM-010 |
| `/api/shards` | `app-admin-api`; `app-api-gateway`: `shards`, for staff and services only | SHD-015 to SHD-018 |
| `/api/admin` | `app-admin-api` | ADM-001 to ADM-018, RBA-001 to RBA-012, ACT-001 to ACT-026 |
| `/api/status` | `app-api-gateway`: `status`, public | ACT-026 |
| `/api/admin/bots` | `app-admin-api`; `app-bot-api` on its own port only, for status and playing now | BOT-001 to BOT-011 |
| `/api/planet-images`, `/assets/planets` | `app-api-gateway`: `planet_images`; the player site passes them on | IMG-010 to IMG-013 |
| Player pages | `app-web-frontend` | UIX-001 to UIX-016 |
| Admin pages | `app-admin-web` | ADM-001 to ADM-018 |

The former `/api/rips` is withdrawn: a moon is destroyed by a fleet mission (MOO-036).

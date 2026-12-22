//! The staff routes of the bot API. It has no database, so the gateway records
//! its refusals, and only for a route in this list.

pub const BOT_STAFF_ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/admin/bots/health"),
    ("POST", "/api/admin/bots/bulk"),
    ("POST", "/api/admin/bots/universe/:id/generate"),
    ("GET", "/api/admin/bots/leaderboard/top"),
    ("GET", "/api/admin/bots/personalities/list"),
    ("POST", "/api/admin/bots/think/:id"),
    ("POST", "/api/admin/bots/:id/think"),
    ("POST", "/api/admin/bots/:id/enable"),
    ("POST", "/api/admin/bots/:id/disable"),
    ("GET", "/api/admin/bots/:id/actions"),
    ("GET", "/api/admin/bots/:id/statistics"),
    ("GET", "/api/admin/bots"),
    ("POST", "/api/admin/bots"),
    ("GET", "/api/admin/bots/:id"),
    ("PUT", "/api/admin/bots/:id"),
    ("DELETE", "/api/admin/bots/:id"),
    ("POST", "/api/admin/bots/process-all"),
    ("POST", "/api/admin/bots/process/all"),
];

/// The route of a request to the bot API. Fixed parts win over `:id`, which is
/// only ever a number: the caller must not write anything of their own into the
/// audit log.
pub fn bot_staff_route(method: &str, path: &str) -> Option<&'static str> {
    let method = if method == "HEAD" { "GET" } else { method };
    let matches = |template: &str| {
        let (mut wanted, mut given) = (template.split('/'), path.split('/'));
        loop {
            match (wanted.next(), given.next()) {
                (None, None) => return true,
                (Some(":id"), Some(id)) if id.parse::<u64>().is_ok() => {}
                (Some(part), Some(other)) if part == other => {}
                _ => return false,
            }
        }
    };
    BOT_STAFF_ROUTES
        .iter()
        .filter(|(verb, template)| *verb == method && (*template == path || matches(template)))
        .min_by_key(|(_, template)| template.contains(':'))
        .map(|(_, template)| *template)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_routes_of_the_bot_api_are_known() {
        let known = |method, path| bot_staff_route(method, path);
        assert_eq!(
            known("GET", "/api/admin/bots/7"),
            Some("/api/admin/bots/:id")
        );
        assert_eq!(
            known("HEAD", "/api/admin/bots/:id"),
            Some("/api/admin/bots/:id")
        );
        assert_eq!(
            known("GET", "/api/admin/bots/health"),
            Some("/api/admin/bots/health")
        );
        for (method, path) in [
            ("GET", "/api/admin/bots/whatever"),
            ("GET", "/api/admin/bots/7/more/of/it"),
            ("PATCH", "/api/admin/bots/7"),
            ("GET", "/api/planets"),
            ("GET", ""),
        ] {
            assert_eq!(known(method, path), None, "{method} {path}");
        }
    }
}

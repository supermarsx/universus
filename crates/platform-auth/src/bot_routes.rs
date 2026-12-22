//! The staff routes of the bot API. The gateway records its refusals, and only
//! for a route in this list, so that a caller cannot write anything of their own
//! into the audit log.

pub const BOT_STAFF_ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/admin/bots"),
    ("POST", "/api/admin/bots"),
    ("POST", "/api/admin/bots/process-all"),
];

/// The route of a request to the bot API, or `None` for anything else.
pub fn bot_staff_route(method: &str, path: &str) -> Option<&'static str> {
    let method = if method == "HEAD" { "GET" } else { method };
    BOT_STAFF_ROUTES
        .iter()
        .find(|(verb, route)| *verb == method && *route == path)
        .map(|(_, route)| *route)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_routes_of_the_bot_api_are_known() {
        for method in ["GET", "HEAD", "POST"] {
            assert_eq!(
                bot_staff_route(method, "/api/admin/bots"),
                Some("/api/admin/bots")
            );
        }
        for (method, path) in [
            ("GET", "/api/admin/bots/whatever"),
            ("GET", "/api/admin/bots/process-all"),
            ("PATCH", "/api/admin/bots"),
            ("GET", "/api/planets"),
            ("GET", ""),
        ] {
            assert_eq!(bot_staff_route(method, path), None, "{method} {path}");
        }
    }
}

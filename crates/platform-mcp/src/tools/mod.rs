//! The tools. Each one is a route: the server fills in the path and the query
//! and sends the request through the router that serves the site.
//!
//! There are only tools that read, and all of them are GET routes. Tools that
//! change something belong in files of their own next to `player.rs` and
//! `staff.rs`, with names that do not begin with `get_`, `list_` or `search_`,
//! because the first policy allows those. They need what does not exist yet: a
//! method and a body in [`Tool`], scopes that end in `:write`, a human's
//! approval where the policy says so, and an actor that may change something
//! (`platform_db::StaffAction` refuses a token).

mod player;
mod staff;

use platform_auth::Permission;
use platform_policy::Server;
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Copy)]
pub struct Tool {
    pub name: &'static str,
    /// Written for a model: what it returns and when it is of use.
    pub description: &'static str,
    pub server: Server,
    /// What a token must have been given.
    pub scope: &'static str,
    /// Template of a GET route, exactly as the router declares it.
    pub route: &'static str,
    /// The staff permission the route asks for. A test compares them.
    pub permission: Option<Permission>,
    pub params: &'static [Param],
    /// Leaves a trace that the owner notices, like opening a message.
    pub marks: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub description: &'static str,
    pub place: Place,
    pub kind: Kind,
    pub required: bool,
}

/// Where the route expects the value, and under which name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Path(&'static str),
    Query(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number {
        min: i64,
        max: i64,
    },
    /// Free text. The call log keeps only its length.
    Text {
        max: usize,
    },
    Choice(&'static [&'static str]),
    Flag,
}

pub fn all_tools() -> impl Iterator<Item = &'static Tool> {
    player::TOOLS.iter().chain(staff::TOOLS)
}

pub fn tools_of(server: Server) -> impl Iterator<Item = &'static Tool> {
    all_tools().filter(move |tool| tool.server == server)
}

pub fn find_tool(server: Server, name: &str) -> Option<&'static Tool> {
    tools_of(server).find(|tool| tool.name == name)
}

/// What a token for a server can be given, each with an explanation for people.
pub fn scopes(server: Server) -> &'static [(&'static str, &'static str)] {
    match server {
        Server::Player => player::SCOPES,
        Server::Staff => staff::SCOPES,
    }
}

impl Tool {
    /// JSON Schema of the arguments.
    pub fn input_schema(&self) -> Map<String, Value> {
        let mut properties = Map::new();
        for param in self.params {
            let mut schema = match param.kind {
                Kind::Number { min, max } => {
                    json!({"type": "integer", "minimum": min, "maximum": max})
                }
                Kind::Text { max } => json!({"type": "string", "minLength": 1, "maxLength": max}),
                Kind::Choice(words) => json!({"type": "string", "enum": words}),
                Kind::Flag => json!({"type": "boolean"}),
            };
            schema["description"] = json!(param.description);
            properties.insert(param.name.to_string(), schema);
        }
        let required: Vec<_> = self
            .params
            .iter()
            .filter(|param| param.required)
            .map(|param| param.name)
            .collect();
        let schema = json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        });
        match schema {
            Value::Object(schema) => schema,
            _ => Map::new(),
        }
    }

    /// Path and query of the route, or what is wrong with the arguments.
    pub fn target(&self, arguments: &Map<String, Value>) -> Result<String, String> {
        if let Some(unknown) = arguments
            .keys()
            .find(|name| !self.params.iter().any(|param| param.name == name.as_str()))
        {
            return Err(format!("unknown argument {}", quoted(unknown)));
        }
        let mut path = self.route.to_string();
        let mut query = Vec::new();
        for param in self.params {
            let given = arguments.get(param.name).filter(|value| !value.is_null());
            let Some(value) = given else {
                if param.required {
                    return Err(format!("{} is missing", param.name));
                }
                continue;
            };
            let value = param
                .kind
                .text_of(value)
                .ok_or_else(|| format!("{} is not {}", param.name, param.kind.in_words()))?;
            match param.place {
                Place::Path(name) => path = path.replace(&format!(":{name}"), &encoded(&value)),
                Place::Query(name) => query.push(format!("{name}={}", encoded(&value))),
            }
        }
        if !query.is_empty() {
            path = format!("{path}?{}", query.join("&"));
        }
        Ok(path)
    }

    /// The arguments for the call log: of text only the length.
    pub fn arguments_for_log(&self, arguments: &Map<String, Value>) -> Value {
        let mut log = Map::new();
        for param in self.params {
            let Some(value) = arguments.get(param.name) else {
                continue;
            };
            let entry = match param.kind.text_of(value) {
                Some(text) if matches!(param.kind, Kind::Text { .. }) => {
                    json!({"length": text.chars().count()})
                }
                Some(_) => value.clone(),
                None => json!("not valid"),
            };
            log.insert(param.name.to_string(), entry);
        }
        Value::Object(log)
    }
}

impl Kind {
    fn text_of(self, value: &Value) -> Option<String> {
        match self {
            Self::Number { min, max } => value
                .as_i64()
                .filter(|number| (min..=max).contains(number))
                .map(|number| number.to_string()),
            Self::Text { max } => value
                .as_str()
                .filter(|text| (1..=max).contains(&text.chars().count()))
                .map(str::to_string),
            Self::Choice(words) => value
                .as_str()
                .filter(|word| words.contains(word))
                .map(str::to_string),
            Self::Flag => value.as_bool().map(|flag| flag.to_string()),
        }
    }

    fn in_words(self) -> String {
        match self {
            Self::Number { min, max } => format!("a whole number from {min} to {max}"),
            Self::Text { max } => format!("a text of 1 to {max} characters"),
            Self::Choice(words) => format!("one of {}", words.join(", ")),
            Self::Flag => "true or false".to_string(),
        }
    }
}

fn quoted(name: &str) -> String {
    format!("{:?}", name.chars().take(60).collect::<String>())
}

fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

const ANY_ID: Kind = Kind::Number {
    min: 1,
    max: i32::MAX as i64,
};
const LARGE_ID: Kind = Kind::Number {
    min: 1,
    max: 9_007_199_254_740_991,
};

const fn id(name: &'static str, wire: &'static str, description: &'static str) -> Param {
    Param {
        name,
        description,
        place: Place::Path(wire),
        kind: ANY_ID,
        required: true,
    }
}

const fn filter(
    name: &'static str,
    wire: &'static str,
    kind: Kind,
    description: &'static str,
) -> Param {
    Param {
        name,
        description,
        place: Place::Query(wire),
        kind,
        required: false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn tools_are_well_formed() {
        let mut seen = BTreeSet::new();
        for tool in all_tools() {
            assert!(seen.insert((tool.server, tool.name)), "{} twice", tool.name);
            assert!(
                scopes(tool.server)
                    .iter()
                    .any(|(scope, _)| *scope == tool.scope),
                "{}: {}",
                tool.name,
                tool.scope
            );
            assert!(tool.scope.ends_with(":read"));
            assert_eq!(tool.permission.is_some(), tool.server == Server::Staff);
            assert_eq!(
                tool.marks,
                !["get_", "list_", "search_"]
                    .iter()
                    .any(|beginning| tool.name.starts_with(beginning)),
                "{}",
                tool.name
            );
            let in_route: BTreeSet<_> = tool
                .route
                .split('/')
                .filter_map(|part| part.strip_prefix(':'))
                .collect();
            let filled: BTreeSet<_> = tool
                .params
                .iter()
                .filter_map(|param| match param.place {
                    Place::Path(name) => {
                        assert!(param.required);
                        Some(name)
                    }
                    Place::Query(_) => None,
                })
                .collect();
            assert_eq!(in_route, filled, "{}", tool.name);
        }
        for server in [Server::Player, Server::Staff] {
            for (scope, _) in scopes(server) {
                assert!(tools_of(server).any(|tool| tool.scope == *scope), "{scope}");
            }
        }
    }

    #[test]
    fn nothing_reaches_money_or_credentials() {
        // MCP-012, and the private part of an account.
        for tool in all_tools() {
            for word in [
                "auth", "payment", "refund", "shop", "privacy", "role", "staff", "security", "mcp",
                "profile", "phone", "view",
            ] {
                assert!(!tool.route.contains(word), "{}: {word}", tool.name);
            }
        }
    }

    #[test]
    fn arguments_cannot_leave_their_place() {
        let tool = find_tool(Server::Player, "search_alliances").unwrap();
        let arguments = |value: Value| value.as_object().unwrap().clone();
        assert_eq!(
            tool.target(&arguments(json!({"search": "a&page=9/../é"})))
                .unwrap(),
            "/api/alliances?search=a%26page%3D9%2F..%2F%C3%A9"
        );
        let planet = find_tool(Server::Player, "get_planet").unwrap();
        for wrong in [
            json!({}),
            json!({"planetId": "1"}),
            json!({"planetId": 0}),
            json!({"planetId": 1.5}),
            json!({"planetId": 1, "userId": 2}),
        ] {
            assert!(planet.target(&arguments(wrong)).is_err());
        }
        assert_eq!(
            planet.target(&arguments(json!({"planetId": 7}))).unwrap(),
            "/api/planets/7"
        );
    }

    #[test]
    fn the_log_keeps_no_text() {
        let tool = find_tool(Server::Staff, "search_players").unwrap();
        let arguments = json!({"email": "nova@example.com", "limit": 5, "other": "x"});
        assert_eq!(
            tool.arguments_for_log(arguments.as_object().unwrap()),
            json!({"email": {"length": 16}, "limit": 5})
        );
    }
}

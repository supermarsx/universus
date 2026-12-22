//! The same answers as resources, and ready-made questions (MCP-021).
//!
//! A resource is a tool that reads, under an address. Reading one is a call of
//! the tool: the same decision, the same record, the same limits. A prompt is
//! offered only to somebody who may use every tool it relies on.

use platform_policy::Server;
use serde_json::{json, Map, Value};

use crate::{find_tool, Kind, Place, Tool};

const SCHEME: &str = "universus://";

impl Tool {
    /// The address of the resource, with `{name}` for each value that belongs
    /// into it. `None` for a tool that is no resource: one that changes or marks
    /// something, or needs more than ids.
    pub fn resource(&self) -> Option<String> {
        if self.writes || self.marks || self.method != "GET" {
            return None;
        }
        let mut address = format!("{SCHEME}{}/{}", self.server.as_str(), self.name);
        for param in self.params.iter().filter(|param| param.required) {
            match (param.place, param.kind) {
                (Place::Path(_), Kind::Number { .. }) => {
                    address.push_str(&format!("/{{{}}}", param.name));
                }
                _ => return None,
            }
        }
        Some(address)
    }
}

/// The tool and the arguments behind the address of a resource.
pub fn resource_call(server: Server, address: &str) -> Option<(&'static Tool, Map<String, Value>)> {
    let mut parts = address
        .strip_prefix(SCHEME)?
        .strip_prefix(server.as_str())?
        .strip_prefix('/')?
        .split('/');
    let tool = find_tool(server, parts.next()?).filter(|tool| tool.resource().is_some())?;
    let mut arguments = Map::new();
    for param in tool.params.iter().filter(|param| param.required) {
        let number: i64 = parts.next()?.parse().ok()?;
        arguments.insert(param.name.to_string(), json!(number));
    }
    parts.next().is_none().then_some((tool, arguments))
}

#[derive(Debug, Clone, Copy)]
pub struct Prompt {
    pub name: &'static str,
    pub server: Server,
    pub description: &'static str,
    /// Every one of them must be in the caller's list.
    pub tools: &'static [&'static str],
    /// An id that the text needs, as `{name}`, and what it is.
    pub argument: Option<(&'static str, &'static str)>,
    pub text: &'static str,
}

/// None of them asks for a change: only the person can do that.
pub const PROMPTS: &[Prompt] = &[
    Prompt {
        name: "daily_overview",
        server: Server::Player,
        description: "What happened to my empire, and what needs me now",
        tools: &[
            "list_planets",
            "get_resources",
            "list_fleets",
            "get_research_queue",
        ],
        argument: None,
        text: "Look at my Universus account with list_planets, get_resources, list_fleets and \
get_research_queue. Tell me in a few lines which fleets are on their way to me or come home soon, \
which planets build nothing, whether research is running, and which storage is nearly full. Do not \
change anything.",
    },
    Prompt {
        name: "plan_builds",
        server: Server::Player,
        description: "What to build next on one of my planets",
        tools: &[
            "get_planet_resources",
            "get_planet_buildings",
            "get_building_queue",
        ],
        argument: Some(("planetId", "Id of one of your planets")),
        text: "Look at my planet {planetId} with get_planet_resources, get_planet_buildings and \
get_building_queue. Suggest the next three buildings with their cost, their time and the reason. \
Suggest only; order nothing before I say so.",
    },
    Prompt {
        name: "explain_battle",
        server: Server::Player,
        description: "What decided one of my battles",
        tools: &["get_combat_report"],
        argument: Some(("reportId", "Id of one of your combat reports")),
        text: "Read my combat report {reportId} with get_combat_report. Explain who won and what \
decided it, what both sides lost, and what I could do better. Do not change anything.",
    },
    Prompt {
        name: "review_case",
        server: Server::Staff,
        description: "A summary of one moderation case",
        tools: &["get_case", "get_player"],
        argument: Some(("caseId", "Id of a moderation case")),
        text: "Open moderation case {caseId} with get_case, and the accused with get_player. \
Summarise what was reported and by how many, earlier warnings and bans, and what speaks for and \
against the player. Give no decision and ask for none: that is for a person.",
    },
    Prompt {
        name: "service_overview",
        server: Server::Staff,
        description: "How the game is doing right now",
        tools: &[
            "get_dashboard",
            "get_task_figures",
            "list_stuck_fleets",
            "list_failed_orders",
        ],
        argument: None,
        text: "Look at get_dashboard, get_task_figures, list_stuck_fleets and list_failed_orders. \
Tell me in a few lines what is unusual and what somebody should look at first. Do not change \
anything.",
    },
];

impl Prompt {
    /// The text with the id in its place, or what is wrong.
    pub fn filled(&self, arguments: &Map<String, Value>) -> Result<String, String> {
        let Some((name, _)) = self.argument else {
            return Ok(self.text.to_string());
        };
        // Clients send the arguments of a prompt as texts.
        let id = match arguments.get(name) {
            Some(Value::String(text)) => text.parse().ok(),
            Some(value) => value.as_i64(),
            None => None,
        };
        id.filter(|id| *id > 0)
            .map(|id: i64| self.text.replace(&format!("{{{name}}}"), &id.to_string()))
            .ok_or_else(|| format!("{name} must be an id"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::all_tools;

    #[test]
    fn an_address_leads_back_to_its_tool() {
        let mut found = 0;
        for tool in all_tools() {
            let Some(address) = tool.resource() else {
                continue;
            };
            let filled: String = address
                .split('/')
                .map(|part| if part.starts_with('{') { "7" } else { part })
                .collect::<Vec<_>>()
                .join("/");
            let (behind, arguments) = resource_call(tool.server, &filled).expect(&filled);
            assert_eq!(behind.name, tool.name);
            behind.request(&arguments, 1).unwrap();
            found += 1;
        }
        assert!(found > 60, "{found}");
        for wrong in [
            "universus://player/send_fleet",
            "universus://player/read_message/1",
            "universus://player/get_planet",
            "universus://player/get_planet/x",
            "universus://player/get_planet/1/2",
            "universus://staff/list_planets",
            "universus://player/search_chat",
            "https://player/list_planets",
        ] {
            assert!(resource_call(Server::Player, wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn prompts_name_tools_that_only_read() {
        for prompt in PROMPTS {
            for name in prompt.tools {
                let tool = find_tool(prompt.server, name).expect(name);
                assert!(!tool.writes);
                assert!(prompt.text.contains(name), "{name}");
            }
            let mut arguments = Map::new();
            if let Some((name, _)) = prompt.argument {
                assert!(prompt.filled(&arguments).is_err());
                arguments.insert(name.to_string(), json!("1 and more"));
                assert!(prompt.filled(&arguments).is_err());
                arguments.insert(name.to_string(), json!("12"));
            }
            let text = prompt.filled(&arguments).unwrap();
            assert!(!text.contains('{'), "{text}");
        }
    }
}

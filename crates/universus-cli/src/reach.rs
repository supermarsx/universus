//! What can be reached from outside of the installation: ports of the machine, and
//! names on networks of others, such as that of a proxy. `init --adopt` keeps it as it
//! is; `deploy` and `update` name every change and stop without a yes.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use serde_json::Value;

use crate::compose::{ADMIN_DOOR, DOOR};
use crate::failure::{failed, Code, Failure, Result};
use crate::run::Runner;

/// Finds only containers that Compose started. It writes the labels of the project and
/// the service into the images it builds as well, so whatever somebody starts from such
/// an image has them too. The number of the container is on the container alone.
pub const STARTED: &str = "label=com.docker.compose.container-number";

/// One container, as `inspect` describes it. It holds secrets: never show it whole.
pub struct Container<'a>(pub &'a Value);

impl<'a> Container<'a> {
    pub fn label(&self, name: &str) -> &'a str {
        self.0["Config"]["Labels"][format!("com.docker.compose.{name}")]
            .as_str()
            .unwrap_or_default()
    }

    pub fn project(&self) -> &'a str {
        self.label("project")
    }

    pub fn service(&self) -> &'a str {
        self.label("service")
    }

    pub fn name(&self) -> &'a str {
        let name = self.0["Name"].as_str().unwrap_or_default();
        name.trim_start_matches('/')
    }

    pub fn runs(&self) -> bool {
        self.0["State"]["Running"] == true
    }

    /// No part of the installation: from `docker compose run`, or started by somebody
    /// from an image of the game (see [`STARTED`]).
    pub fn is_extra(&self) -> bool {
        self.label("container-number").is_empty()
            || self.label("oneoff").eq_ignore_ascii_case("true")
    }

    pub fn settings(&self) -> BTreeMap<&'a str, &'a str> {
        let list = self.0["Config"]["Env"].as_array().into_iter().flatten();
        list.filter_map(|line| line.as_str()?.split_once('='))
            .collect()
    }

    pub fn setting(&self, name: &str) -> &'a str {
        self.settings().get(name).copied().unwrap_or_default()
    }

    pub fn ports(&self) -> Vec<Port> {
        let mut found = Vec::new();
        let bindings = self.0["HostConfig"]["PortBindings"].as_object();
        for (inside, list) in bindings.into_iter().flatten() {
            let (inside, protocol) = inside.split_once('/').unwrap_or((inside, "tcp"));
            for binding in list.as_array().into_iter().flatten() {
                let outside = binding["HostPort"].as_str().and_then(|p| p.parse().ok());
                if let (Ok(inside), Some(outside)) = (inside.parse(), outside) {
                    found.push(Port {
                        service: self.service().to_string(),
                        address: binding["HostIp"].as_str().unwrap_or_default().to_string(),
                        outside,
                        inside,
                        protocol: protocol.to_string(),
                    });
                }
            }
        }
        found
    }

    /// Networks that do not belong to the project, with the names on them.
    pub fn outside(&self) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
        let own = format!("{}_", self.project());
        let id = self.0["Id"].as_str().unwrap_or_default();
        let networks = self.0["NetworkSettings"]["Networks"].as_object();
        networks
            .into_iter()
            .flatten()
            .filter(|(network, _)| !network.starts_with(&own))
            .map(|(network, about)| {
                let names = about["Aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    // The number of the container is another one each time.
                    .filter(|name| id.is_empty() || !id.starts_with(*name))
                    .chain([self.name()])
                    .collect();
                (network.as_str(), names)
            })
            .collect()
    }
}

/// All containers of Compose with such a label, also those that stand still.
pub fn containers(runner: &Runner, program: &str, label: &str) -> Result<Vec<Value>> {
    let filter = format!("label=com.docker.compose.{label}");
    let arguments = [
        "ps", "--all", "--quiet", "--filter", STARTED, "--filter", &filter,
    ];
    let ids = runner.look(program, &arguments)?;
    if !ids.worked {
        return Err(Failure::new(
            Code::NoEngine,
            format!("{program} does not answer:\n{}", ids.why()),
        )
        .next(format!(
            "Is it running, and may you use it? Try: {program} info"
        )));
    }
    let ids: Vec<&str> = ids.text.split_whitespace().collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut arguments = vec!["inspect", "--type", "container"];
    arguments.extend(ids);
    let text = runner.read("looking at the containers", program, &arguments)?;
    match serde_json::from_str(&text) {
        Ok(Value::Array(found)) => Ok(found),
        _ => Err(failed(format!("the answer of {program} cannot be read"))),
    }
}

// ── Ports ────────────────────────────────────────────────────────

/// A port of the machine that leads to a service.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Port {
    pub service: String,
    /// Empty: every address of the machine.
    pub address: String,
    pub outside: u16,
    pub inside: u16,
    pub protocol: String,
}

impl Port {
    /// "rust-web-frontend=0.0.0.0:8080:3005"
    fn parse(text: &str) -> Option<Self> {
        let (service, rest) = text.split_once('=')?;
        let (rest, protocol) = rest.split_once('/').unwrap_or((rest, "tcp"));
        let (rest, inside) = rest.rsplit_once(':')?;
        let (address, outside) = rest.rsplit_once(':').unwrap_or(("", rest));
        let address = address.trim_start_matches('[').trim_end_matches(']');
        let is_service = !service.is_empty()
            && service
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        let fits = is_service
            && (address.is_empty() || address.parse::<IpAddr>().is_ok())
            && ["tcp", "udp"].contains(&protocol);
        fits.then_some(Self {
            service: service.to_string(),
            address: address.to_string(),
            outside: outside.parse().ok().filter(|port| *port > 0)?,
            inside: inside.parse().ok().filter(|port| *port > 0)?,
            protocol: protocol.to_string(),
        })
    }

    /// As Compose reads it.
    pub fn binding(&self) -> String {
        let address = match self.address.as_str() {
            "" => String::new(),
            address if address.contains(':') => format!("[{address}]:"),
            address => format!("{address}:"),
        };
        let protocol = match self.protocol.as_str() {
            "tcp" => String::new(),
            other => format!("/{other}"),
        };
        format!("{address}{}:{}{protocol}", self.outside, self.inside)
    }

    pub fn only_this_machine(&self) -> bool {
        self.address
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
    }

    /// Where the machine itself reaches it.
    pub fn address_inside(&self) -> String {
        match self.address.as_str() {
            "" | "0.0.0.0" => "127.0.0.1".to_string(),
            "::" => "::1".to_string(),
            address => address.to_string(),
        }
    }

    fn line(&self) -> String {
        let address = match self.address.as_str() {
            "" => "every address",
            address => address,
        };
        let protocol = if self.protocol == "tcp" { "" } else { " (udp)" };
        format!(
            "port {}{protocol} at {address} leads to {}, port {}",
            self.outside,
            called_now(&self.service),
            self.inside
        )
    }
}

/// The line `PORTS`: `none`, or a list.
pub fn read_ports(text: &str) -> Option<Vec<Port>> {
    if text == "none" {
        return Some(Vec::new());
    }
    text.split(',').map(Port::parse).collect()
}

pub fn write_ports(ports: &[Port]) -> String {
    if ports.is_empty() {
        return "none".to_string();
    }
    let list: Vec<String> = ports
        .iter()
        .map(|port| format!("{}={}", port.service, port.binding()))
        .collect();
    list.join(",")
}

/// The same ports, but only for programs on this machine. The two sites stay as they
/// are unless `sites` says otherwise: a proxy elsewhere may need them.
pub fn tighter(ports: &[Port], sites: bool) -> Vec<Port> {
    let mut out: Vec<Port> = Vec::new();
    for port in ports {
        let mut port = port.clone();
        let is_site = [DOOR, ADMIN_DOOR].contains(&port.service.as_str());
        if (sites || !is_site) && !port.only_this_machine() {
            port.address = "127.0.0.1".to_string();
        }
        if !out.contains(&port) {
            out.push(port);
        }
    }
    out
}

/// Two services got other names in one version; to the outside they are the same.
fn called_now(service: &str) -> &str {
    match service {
        "redis" => "cache",
        "rabbitmq" => "message-broker",
        other => other,
    }
}

/// The ports of a service in the files, which may still, or already, be called otherwise.
pub fn ports_of<'p>(ports: &'p [Port], service: &'p str) -> impl Iterator<Item = &'p Port> {
    ports
        .iter()
        .filter(move |port| called_now(&port.service) == called_now(service))
}

// ── Before and after ─────────────────────────────────────────────

/// One line for each port and each name.
pub type Reach = BTreeSet<String>;

fn name_line(name: &str, network: &str, service: &str) -> String {
    format!(
        "the name {name} on the network {network} leads to {}",
        called_now(service)
    )
}

pub fn of_running(all: &[Container]) -> Reach {
    let mut reach = Reach::new();
    for one in all {
        reach.extend(one.ports().iter().map(Port::line));
        for (network, names) in one.outside() {
            reach.extend(
                names
                    .iter()
                    .map(|name| name_line(name, network, one.service())),
            );
        }
    }
    reach
}

/// Names of a service on networks of others, as the configuration of Compose says.
pub fn names_of(config: &Value, project: &str, service: &str) -> BTreeMap<String, Vec<String>> {
    let own = format!("{project}_");
    let about = &config["services"][service];
    let container = about["container_name"]
        .as_str()
        .map_or_else(|| format!("{project}-{service}-1"), str::to_string);
    let mut found = BTreeMap::new();
    for (key, given) in about["networks"].as_object().into_iter().flatten() {
        let network = config["networks"][key]["name"].as_str().unwrap_or(key);
        if network.starts_with(&own) {
            continue;
        }
        let mut names: BTreeSet<String> = given["aliases"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect();
        names.insert(service.to_string());
        names.insert(container.clone());
        found.insert(network.to_string(), names.into_iter().collect());
    }
    found
}

/// `usual`: the services that `deploy` starts.
pub fn of_config(config: &Value, project: &str, usual: &[String]) -> Reach {
    let mut reach = Reach::new();
    for service in usual {
        let ports = config["services"][service]["ports"].as_array();
        for port in ports.into_iter().flatten() {
            let published = match &port["published"] {
                Value::String(text) => text.parse().ok(),
                other => other.as_u64().and_then(|port| port.try_into().ok()),
            };
            let inside = port["target"]
                .as_u64()
                .and_then(|port| port.try_into().ok());
            if let (Some(outside), Some(inside)) = (published, inside) {
                let text = |name: &str| port[name].as_str().unwrap_or_default().to_string();
                let protocol = Some(text("protocol")).filter(|text| !text.is_empty());
                reach.insert(
                    Port {
                        service: service.clone(),
                        address: text("host_ip"),
                        outside,
                        inside,
                        protocol: protocol.unwrap_or_else(|| "tcp".to_string()),
                    }
                    .line(),
                );
            }
        }
        for (network, names) in names_of(config, project, service) {
            reach.extend(names.iter().map(|name| name_line(name, &network, service)));
        }
    }
    reach
}

pub fn changes(before: &Reach, after: &Reach) -> Vec<String> {
    let gone = before
        .difference(after)
        .map(|line| format!("NO LONGER  {line}"));
    let new = after
        .difference(before)
        .map(|line| format!("NEW        {line}"));
    gone.chain(new).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ports_are_written_as_they_are_read() {
        for text in [
            "none",
            "rust-web-frontend=8080:3005",
            "rust-web-frontend=0.0.0.0:8080:3005,cache=127.0.0.1:6379:6379",
            "a=[::]:80:81/udp",
        ] {
            assert_eq!(write_ports(&read_ports(text).unwrap()), text);
        }
        for wrong in [
            "",
            "a",
            "a=1",
            "a=x:1",
            "a=0:1",
            "a=1:2/x",
            "a=h.example:1:2",
            "a=1:2,",
        ] {
            assert_eq!(read_ports(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn tighter_leaves_the_sites_alone_unless_asked() {
        let ports = read_ports("rust-web-frontend=8080:3005,rust-api-gateway=3300:3000").unwrap();
        assert_eq!(
            write_ports(&tighter(&ports, false)),
            "rust-web-frontend=8080:3005,rust-api-gateway=127.0.0.1:3300:3000"
        );
        assert_eq!(
            write_ports(&tighter(&ports, true)),
            "rust-web-frontend=127.0.0.1:8080:3005,rust-api-gateway=127.0.0.1:3300:3000"
        );
    }

    #[test]
    fn every_change_is_named_and_the_same_is_silent() {
        let running = json!({
            "Id": "0123456789abcdef", "Name": "/game-web-1",
            "Config": {"Labels": {
                "com.docker.compose.project": "game", "com.docker.compose.service": "web",
            }},
            "HostConfig": {"PortBindings": {"3005/tcp": [{"HostIp": "", "HostPort": "8080"}]}},
            "NetworkSettings": {"Networks": {
                "game_default": {"Aliases": ["web"]},
                "proxy": {"Aliases": ["web", "0123456789ab", "my-game"]},
            }},
        });
        let mut config = json!({
            "services": {
                "web": {
                    "ports": [{"published": "8080", "target": 3005, "protocol": "tcp"}],
                    "networks": {"default": null, "front": {"aliases": ["my-game"]}},
                },
                "sleeps": {"ports": [{"published": "9090", "target": 1}]},
            },
            "networks": {"default": {"name": "game_default"}, "front": {"name": "proxy"}},
        });
        let usual = ["web".to_string()];
        let before = of_running(&[Container(&running)]);
        assert_eq!(before.len(), 4, "{before:?}");
        assert_eq!(
            changes(&before, &of_config(&config, "game", &usual)),
            Vec::<String>::new()
        );

        config["services"]["web"]["ports"][0]["host_ip"] = json!("127.0.0.1");
        config["services"]["web"]["networks"]["front"] = Value::Null;
        let found = changes(&before, &of_config(&config, "game", &usual));
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].contains("NO LONGER") && found[2].contains("NEW"));
        assert!(found.iter().any(|line| line.contains("my-game")));
    }

    #[test]
    fn a_service_with_a_new_name_is_the_same_outside() {
        let line = |service: &str| {
            read_ports(&format!("{service}=127.0.0.1:6379:6379")).unwrap()[0].line()
        };
        assert_eq!(line("redis"), line("cache"));
        let ports = read_ports("redis=6379:6379").unwrap();
        assert_eq!(ports_of(&ports, "cache").count(), 1);
    }
}

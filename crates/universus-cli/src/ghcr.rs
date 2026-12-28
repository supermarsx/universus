//! Pull the checkout's images without changing the project's rollback names.
use crate::compose::Compose;
use crate::failure::{failed, Result};
use crate::git::Git;
use serde_json::Value;

// Scaled replicas use the same binary as their first instance. All backup,
// migration and database services share the same build context.
pub fn package<'a>(service: &'a str, build: &'a Value) -> &'a str {
    if let Some(binary) = build["args"]["BIN_NAME"].as_str() {
        return binary;
    }
    match service {
        "backup" | "database-migrate" | "database-shard-2" | "database-shard-2-migrate" => {
            "database"
        }
        other => other,
    }
}

pub fn pull<'a>(c: &Compose, images: impl IntoIterator<Item = (&'a str, String)>) -> Result<()> {
    let git = Git::new(&c.runner);
    git.must_be_clean()?;
    let revision = git
        .head()
        .ok_or_else(|| failed("GHCR needs a Git checkout"))?;
    let mut aliases = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeMap::new();
    for (name, alias) in images {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(failed(format!("invalid GHCR package {name}")));
        }
        if aliases
            .insert(alias.clone(), name)
            .is_some_and(|prior| prior != name)
        {
            return Err(failed(format!("more than one package for {alias}")));
        }
        if ids.contains_key(name) {
            continue;
        }
        let image = format!("ghcr.io/supermarsx/universus/{name}:sha-{revision}");
        c.runner
            .act(&format!("pulling {image}"), c.program(), &["pull", &image])?;
        let id = if c.runner.dry {
            image
        } else {
            let info = c.look(&[
                "image",
                "inspect",
                "--format",
                r#"{{.Id}} {{index .Config.Labels "org.opencontainers.image.revision"}}"#,
                &image,
            ])?;
            let Some((id, commit)) = info.text.trim().split_once(' ') else {
                return Err(failed(format!("could not inspect {image}")));
            };
            if !info.worked || !id.starts_with("sha256:") || commit != revision {
                return Err(failed(format!("{image} does not match the checkout")));
            }
            id.to_string()
        };
        ids.insert(name, id);
    }
    // A missing package or wrong label leaves every project alias untouched.
    for (alias, name) in aliases {
        c.runner.act(
            &format!("tagging {alias}"),
            c.program(),
            &["tag", &ids[name], &alias],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_names_follow_compose_builds() {
        for name in [
            "database",
            "database-migrate",
            "backup",
            "database-shard-2",
            "database-shard-2-migrate",
        ] {
            assert_eq!(package(name, &Value::Null), "database");
        }
        let build = serde_json::json!({"args":{"BIN_NAME":"app-web-frontend"}});
        assert_eq!(package("rust-web-frontend-2", &build), "app-web-frontend");
        assert_eq!(package("cache", &Value::Null), "cache");
    }
}

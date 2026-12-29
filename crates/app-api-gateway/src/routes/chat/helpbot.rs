//! Only the server's published player guide may supply answers. No history,
//! account identifiers, staff material or commands go to the provider.
use super::*;
use adapter_provider_llm::HelpBot;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

pub(super) fn provider() -> Option<&'static HelpBot> {
    static BOT: LazyLock<Option<HelpBot>> = LazyLock::new(|| match HelpBot::from_environment() {
        Ok(bot) => bot,
        Err(_) => {
            tracing::warn!("HelpBot provider configuration rejected");
            None
        }
    });
    BOT.as_ref()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Question {
    question: String,
    locale: String,
}

struct Passage {
    chapter: &'static str,
    title: String,
    answer: String,
    words: HashSet<String>,
}

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.chars().count() > 2)
        .map(str::to_lowercase)
        .collect()
}

fn index(tag: &str, areas: &[&str]) -> Vec<Passage> {
    let mut labels = HashMap::new();
    for area in areas {
        let Ok(data) = serde_json::from_str::<HashMap<String, Value>>(area) else {
            return vec![];
        };
        labels.extend(data);
    }
    let Ok(guide) = game_guide::Guide::new(tag, &|key| labels.get(key)?.as_str().map(String::from))
    else {
        tracing::error!(tag, "Cannot load player guide for HelpBot");
        return vec![];
    };
    let mut result = vec![];
    for chapter in guide.chapters {
        for answer in chapter
            .text
            .passages()
            .filter(|s| (20..=900).contains(&s.len()))
        {
            result.push(Passage {
                chapter: chapter.id,
                title: chapter.text.title.clone(),
                words: words(&answer),
                answer,
            });
        }
    }
    result
}

fn passages(locale: &str) -> &'static [Passage] {
    macro_rules! guide {
        ($tag:literal, $($area:literal),*) => {{
            static INDEX: LazyLock<Vec<Passage>> = LazyLock::new(|| index($tag, &[$(
                include_str!(concat!("../../../../app-web-frontend/locales/", $tag, "/", $area, ".json"))
            ),*]));
            &INDEX
        }};
    }
    macro_rules! language {
        ($tag:literal) => {
            guide!($tag, "shell", "gameplay", "social", "account", "commerce", "public", "help")
        };
    }
    match locale {
        "pt-PT" => language!("pt-PT"),
        "de-DE" => language!("de-DE"),
        "it-IT" => language!("it-IT"),
        "fr-FR" => language!("fr-FR"),
        "es-ES" => language!("es-ES"),
        _ => language!("en-US"),
    }
}

// Shortlist locally, then ask the model to pick an exact excerpt or abstain.
fn candidates(locale: &str, question: &str) -> Vec<&'static Passage> {
    let terms = words(question);
    let docs = passages(locale);
    let mut scores = vec![0usize; docs.len()];
    for term in terms {
        let matches: Vec<_> = docs
            .iter()
            .enumerate()
            .filter(|(_, p)| p.words.contains(&term))
            .map(|(i, _)| i)
            .collect();
        let weight = 1000 / (matches.len() + 1);
        for i in matches {
            scores[i] += weight;
        }
    }
    let mut ranked: Vec<_> = scores
        .into_iter()
        .zip(docs)
        .filter(|(score, _)| *score > 0)
        .collect();
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    ranked.into_iter().take(16).map(|(_, p)| p).collect()
}

pub(super) async fn ask(
    AuthUser(user): AuthUser,
    Path(channel): Path<String>,
    Extension(database): Db,
    payload: Body<Question>,
) -> Handled {
    let input = body(payload)?;
    let (user_id, database) = caller(&user, database)?;
    let bot = provider().ok_or_else(|| not_found("HelpBot is disabled"))?;
    let question = database
        .admit_helpbot(user_id, channel_id(&channel)?, &input.question)
        .await
        .map_err(refuse)?;
    let invalid = || bad_request("HelpBot could not answer. Try the player guide.");
    let policy = database.ai_policy().await.map_err(|_| invalid())?;
    let bot = bot
        .configured(&policy.help_model, policy.help_timeout)
        .map_err(|_| invalid())?;
    let docs = candidates(&input.locale, &question);
    let choices = docs
        .iter()
        .map(|p| format!("{} · {}", p.title, p.answer))
        .collect::<Vec<_>>();
    let choice = bot
        .choose(&question, &choices)
        .await
        .map_err(|_| bad_request("HelpBot could not answer. Try the player guide."))?;
    Ok(success(match choice.and_then(|i| docs.get(i)) {
        Some(p) => json!({"chapter":p.chapter, "title":p.title, "answer":p.answer}),
        None => json!({"answer":null}),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_published_player_guide_passages_are_available() {
        for tag in game_guide::LANGUAGES {
            let docs = passages(tag);
            assert!(docs.len() > 100, "{tag}");
            assert!(docs
                .iter()
                .all(|p| game_guide::chapters().any(|id| id == p.chapter)));
        }
        let matches = candidates("en-US", "How do I upgrade the research laboratory?");
        assert!(matches.iter().any(|p| p.chapter == "research"));
        assert!(matches.len() <= 16);
        assert!(candidates("en-US", "qqqxyzzy").is_empty());
    }
}

//! The Messages API of Anthropic.

use serde_json::{json, Value};

use crate::config::LlmConfig;
use crate::http::Outbound;
use crate::{answer_schema, question, read_answer, LlmError, Opinion, INSTRUCTIONS};

const VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Models whose safety checks may decline a request and that can then pass it
/// to another model of the provider. Their effort can be set, too.
const WITH_FALLBACK: &[&str] = &[
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
];

pub(crate) async fn review(
    config: &LlmConfig,
    outbound: &Outbound,
    facts: &Value,
) -> Result<Opinion, LlmError> {
    let (answer, text) = ask(
        config,
        outbound,
        INSTRUCTIONS,
        &question(facts),
        answer_schema(),
    )
    .await?;
    let (score, opinion) = read_answer(&text)?;
    Ok(Opinion {
        score,
        opinion,
        input_tokens: answer["usage"]["input_tokens"].as_i64().filter(|n| *n >= 0),
        output_tokens: answer["usage"]["output_tokens"]
            .as_i64()
            .filter(|n| *n >= 0),
    })
}

pub(crate) async fn ask(
    config: &LlmConfig,
    outbound: &Outbound,
    instructions: &str,
    content: &str,
    schema: Value,
) -> Result<(Value, String), LlmError> {
    let with_fallback = WITH_FALLBACK.contains(&config.model.as_str());
    let mut body = json!({
        "model": config.model,
        "max_tokens": config.max_tokens,
        "system": instructions,
        "messages": [{"role": "user", "content": content}],
        "output_config": {"format": {"type": "json_schema", "schema": schema}},
    });
    let mut headers = vec![("anthropic-version", VERSION)];
    if with_fallback {
        body["output_config"]["effort"] = "medium".into();
        body["fallbacks"] = "default".into();
        headers.push(("anthropic-beta", FALLBACK_BETA));
    }
    let key = config
        .api_key
        .as_ref()
        .map(|key| ("x-api-key", key.as_str()));
    let answer = outbound.post(&headers, key, &body).await?;
    // Before the content: a refusal or a cut-off answer has some as well.
    match answer["stop_reason"].as_str() {
        Some("end_turn") => {}
        Some("refusal") => return Err(LlmError("refused")),
        Some("max_tokens") => return Err(LlmError("answer_cut_off")),
        _ => return Err(LlmError("invalid_answer")),
    }
    let text = answer["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .next_back()
        .ok_or(LlmError("invalid_answer"))?;
    let text = text.to_string();
    Ok((answer, text))
}

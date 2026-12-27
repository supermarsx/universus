//! The chat completions format, which many providers and local servers speak.

use serde_json::{json, Value};

use crate::config::LlmConfig;
use crate::http::Outbound;
use crate::{question, read_answer, LlmError, Opinion, INSTRUCTIONS};

pub(crate) async fn review(
    config: &LlmConfig,
    outbound: &Outbound,
    facts: &Value,
) -> Result<Opinion, LlmError> {
    let (answer, text) = ask(config, outbound, INSTRUCTIONS, &question(facts)).await?;
    let (score, opinion) = read_answer(&text)?;
    Ok(Opinion {
        score,
        opinion,
        input_tokens: answer["usage"]["prompt_tokens"]
            .as_i64()
            .filter(|n| *n >= 0),
        output_tokens: answer["usage"]["completion_tokens"]
            .as_i64()
            .filter(|n| *n >= 0),
    })
}

pub(crate) async fn ask(
    config: &LlmConfig,
    outbound: &Outbound,
    instructions: &str,
    content: &str,
) -> Result<(Value, String), LlmError> {
    let body = json!({
        "model": config.model,
        "max_tokens": config.max_tokens,
        "messages": [
            {"role": "system", "content": instructions},
            {"role": "user", "content": content},
        ],
        "response_format": {"type": "json_object"},
    });
    let bearer = config
        .api_key
        .as_ref()
        .map(|key| zeroize::Zeroizing::new(format!("Bearer {}", key.as_str())));
    let key = bearer.as_ref().map(|key| ("authorization", key.as_str()));
    let answer = outbound.post(&[], key, &body).await?;
    let choice = &answer["choices"][0];
    match choice["finish_reason"].as_str() {
        Some("stop") => {}
        Some("length") => return Err(LlmError("answer_cut_off")),
        Some("content_filter") => return Err(LlmError("refused")),
        _ => return Err(LlmError("invalid_answer")),
    }
    let text = choice["message"]["content"]
        .as_str()
        .ok_or(LlmError("invalid_answer"))?;
    let text = text.to_string();
    Ok((answer, text))
}

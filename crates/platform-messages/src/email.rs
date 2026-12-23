use platform_auth::ActionTokenKey;
use platform_db::{Delivery, DeliveryContent};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::{language, unsubscribe_token, Texts, Unwritable};

/// A finished email. It may hold a link that opens an account, so it is wiped
/// from memory and has no debug output.
pub struct EmailText {
    pub language: &'static str,
    pub subject: String,
    pub text: Zeroizing<String>,
    pub html: Zeroizing<String>,
    /// For the one-click headers of RFC 8058. Only for messages that a player
    /// can switch off.
    pub unsubscribe_url: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for EmailText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("EmailText([REDACTED])")
    }
}

/// The parts of a message before they become text and HTML.
#[derive(Default)]
struct Page {
    subject: String,
    paragraphs: Vec<String>,
    button: Option<(String, Zeroizing<String>)>,
    notes: Vec<String>,
}

/// The site passes `/game-api/` on to the gateway.
const UNSUBSCRIBE_PATH: &str = "/game-api/api/communications/unsubscribe";

/// `site` is the configured public address, never one from a request.
pub fn write_email(
    delivery: &Delivery,
    (shard_id, outbox_id): (&str, i64),
    site: &str,
    key: &ActionTokenKey,
) -> Result<EmailText, Unwritable> {
    let texts = language(delivery.language.as_deref());
    let page = page(delivery, site, key, texts)?;
    let unsubscribe_url = matches!(
        delivery.content,
        DeliveryContent::Notice { .. } | DeliveryContent::Summary { .. }
    )
    .then(|| {
        Zeroizing::new(format!(
            "{site}{UNSUBSCRIBE_PATH}?token={}",
            unsubscribe_token(key, shard_id, outbox_id)
        ))
    });
    let greeting = texts.format(
        "mail.greeting",
        &[("name", &player_text(&delivery.username))],
    );
    Ok(EmailText {
        language: texts.tag,
        text: Zeroizing::new(as_text(&page, &greeting, unsubscribe_url.as_deref(), texts)),
        html: Zeroizing::new(as_html(&page, &greeting, unsubscribe_url.as_deref(), texts)),
        subject: page.subject,
        unsubscribe_url,
    })
}

fn page(
    delivery: &Delivery,
    site: &str,
    key: &ActionTokenKey,
    texts: &Texts,
) -> Result<Page, Unwritable> {
    Ok(match &delivery.content {
        DeliveryContent::Link {
            purpose,
            event_id,
            expires_at_unix,
        } => {
            let path = match purpose.as_str() {
                "password_reset" => "reset-password",
                "email_verification" => "verify-email",
                "email_change" => "confirm-email",
                "email_change_undo" => "undo-email",
                _ => return Err(Unwritable("link_purpose_unknown")),
            };
            // After `#`, so that no server and no log ever sees it.
            let url = format!(
                "{site}/{path}#token={}",
                key.token(purpose, event_id).as_str()
            );
            Page {
                subject: texts.text(&format!("mail.{purpose}.subject")).to_string(),
                paragraphs: vec![texts.format(
                    &format!("mail.{purpose}.text"),
                    &[("time", &format_time(*expires_at_unix))],
                )],
                button: Some((
                    texts.text(&format!("mail.{purpose}.button")).to_string(),
                    Zeroizing::new(url),
                )),
                notes: vec![texts.text(&format!("mail.{purpose}.note")).to_string()],
            }
        }
        DeliveryContent::SecurityNotice { template } => {
            let name = if texts.has(&format!("mail.{template}.subject"))
                && texts.has(&format!("mail.{template}.text"))
            {
                template
            } else {
                "security_other"
            };
            Page {
                subject: texts.text(&format!("mail.{name}.subject")).to_string(),
                paragraphs: vec![
                    texts.text(&format!("mail.{name}.text")).to_string(),
                    texts.text("mail.security.not_you").to_string(),
                ],
                ..Page::default()
            }
        }
        DeliveryContent::VerificationReminder { due_at_unix } => Page {
            subject: texts.text("mail.verification_reminder.subject").to_string(),
            paragraphs: vec![texts.format(
                "mail.verification_reminder.text",
                &[("time", &format_time(*due_at_unix))],
            )],
            // The page sends a new link; the first one is long over.
            button: Some((
                texts.text("mail.verification_reminder.button").to_string(),
                Zeroizing::new(format!("{site}/account/email")),
            )),
            notes: vec![texts.text("mail.email_verification.note").to_string()],
        },
        DeliveryContent::Notice {
            notice_type,
            facts,
            place_name,
        } => Page {
            subject: texts
                .text(&notice_key(texts, notice_type, "subject"))
                .to_string(),
            paragraphs: vec![notice_text(
                texts,
                notice_type,
                facts,
                place_name.as_deref(),
            )],
            button: open_button(texts, site),
            notes: vec![texts.text("mail.footer.why").to_string()],
        },
        DeliveryContent::Summary { notice_type, count } => {
            let count = count.to_string();
            let kind = texts.text(&notice_key(texts, notice_type, "subject"));
            Page {
                subject: texts.format("mail.summary.subject", &[("count", &count)]),
                paragraphs: vec![
                    texts.format("mail.summary.text", &[("count", &count), ("kind", kind)])
                ],
                button: open_button(texts, site),
                notes: vec![texts.text("mail.footer.why").to_string()],
            }
        }
        DeliveryContent::Receipt { facts } => {
            let fact = |name: &str| facts[name].as_str().filter(|value| !value.is_empty());
            let (Some(order), Some(item), Some(amount), Some(currency), Some(paid_at)) = (
                fact("order"),
                fact("item"),
                fact("amount"),
                fact("currency"),
                facts["paidAt"].as_i64(),
            ) else {
                return Err(Unwritable("receipt_incomplete"));
            };
            let line =
                |key: &str, value: &str| texts.format(key, &[("value", &player_text(value))]);
            Page {
                subject: texts.text("mail.receipt.subject").to_string(),
                paragraphs: vec![
                    texts.text("mail.receipt.text").to_string(),
                    line("mail.receipt.order", order),
                    line("mail.receipt.item", item),
                    texts.format(
                        "mail.receipt.amount",
                        &[("value", &format!("{amount} {currency}"))],
                    ),
                    texts.format("mail.receipt.date", &[("value", &format_time(paid_at))]),
                ],
                ..Page::default()
            }
        }
        DeliveryContent::PhoneCode { .. } => return Err(Unwritable("content_not_for_email")),
    })
}

fn open_button(texts: &Texts, site: &str) -> Option<(String, Zeroizing<String>)> {
    Some((
        texts.text("mail.notice.button").to_string(),
        Zeroizing::new(format!("{site}/")),
    ))
}

fn notice_text(
    texts: &Texts,
    notice_type: &str,
    facts: &Value,
    place_name: Option<&str>,
) -> String {
    let detail = "mail.notice.under_attack.detail";
    match notice_type {
        "under_attack" => {
            if let (Some(place), Some(arrival)) = (coordinates(facts), facts["arrivesAt"].as_i64())
            {
                // Without a known name the coordinates have to do.
                return texts
                    .format(
                        detail,
                        &[
                            ("place", &player_text(place_name.unwrap_or_default())),
                            ("coordinates", &place),
                            ("time", &format_time(arrival)),
                        ],
                    )
                    .replace("  ", " ");
            }
        }
        "private_message" => {
            if let Some(sender) = facts["from"].as_str() {
                return texts.format(
                    "mail.notice.private_message.detail",
                    &[("player", &player_text(sender))],
                );
            }
        }
        _ => {}
    }
    texts
        .text(&notice_key(texts, notice_type, "text"))
        .to_string()
}

pub(crate) fn notice_key(texts: &Texts, notice_type: &str, part: &str) -> String {
    let key = format!("mail.notice.{notice_type}.{part}");
    if texts.has(&key) {
        key
    } else {
        format!("mail.notice.other.{part}")
    }
}

/// `1:23:4` from the target of a notice.
pub(crate) fn coordinates(facts: &Value) -> Option<String> {
    let part = |name: &str| facts["target"][name].as_i64();
    Some(format!(
        "{}:{}:{}",
        part("galaxy")?,
        part("system")?,
        part("position")?
    ))
}

/// Server time, which every player can read off the site.
pub(crate) fn format_time(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let seconds = unix.rem_euclid(86_400);
    // Civil date from days since 1970-01-01.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        seconds / 3_600,
        seconds % 3_600 / 60
    )
}

/// Text that a player chose. Mail programs turn `example.com` into a link, so
/// a name could advertise a site in our name; an invisible joiner prevents it.
fn player_text(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for letter in text
        .chars()
        .filter(|letter| {
            !letter.is_control()
                && !matches!(letter, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
                                   | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        })
        .take(80)
    {
        result.push(letter);
        if matches!(letter, '.' | ':' | '/' | '@') {
            result.push('\u{2060}');
        }
    }
    result
}

fn as_text(page: &Page, greeting: &str, unsubscribe: Option<&String>, texts: &Texts) -> String {
    let mut parts = vec![greeting.to_string()];
    parts.extend(page.paragraphs.iter().cloned());
    if let Some((label, url)) = &page.button {
        parts.push(format!("{label}:\n{}", url.as_str()));
    }
    parts.extend(page.notes.iter().cloned());
    parts.push(format!("-- \n{}", texts.text("mail.footer.automatic")));
    if let Some(url) = unsubscribe {
        parts.push(format!("{}:\n{url}", texts.text("mail.footer.unsubscribe")));
    }
    parts.join("\n\n") + "\n"
}

pub(crate) fn escape(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&#39;"),
            other => result.push(other),
        }
    }
    result
}

/// No pictures, scripts or outside resources, so nothing tells anybody that
/// the message was opened.
fn as_html(page: &Page, greeting: &str, unsubscribe: Option<&String>, texts: &Texts) -> String {
    let paragraph = |text: &str| format!("<p style=\"margin:0 0 16px\">{}</p>\n", escape(text));
    let mut body = paragraph(greeting);
    for text in &page.paragraphs {
        body.push_str(&paragraph(text));
    }
    if let Some((label, url)) = &page.button {
        let url = escape(url);
        body.push_str(&format!(
            "<p style=\"margin:24px 0\"><a href=\"{url}\" style=\"display:inline-block;\
             padding:12px 20px;background:#1f5fbf;color:#ffffff;text-decoration:none;\
             border-radius:4px\">{}</a></p>\n",
            escape(label)
        ));
    }
    for text in &page.notes {
        body.push_str(&paragraph(text));
    }
    let mut footer = escape(texts.text("mail.footer.automatic"));
    if let Some(url) = unsubscribe {
        footer.push_str(&format!(
            "<br><a href=\"{}\" style=\"color:#444444\">{}</a>",
            escape(url),
            escape(texts.text("mail.footer.unsubscribe"))
        ));
    }
    format!(
        "<!DOCTYPE html>\n<html lang=\"{}\">\n<head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\"><title>{}</title></head>\n\
         <body style=\"margin:0;padding:24px;background:#ffffff;color:#1a1a1a;\
         font:16px/1.5 sans-serif\">\n<div style=\"max-width:560px;margin:0 auto\">\n{body}\
         <p style=\"margin:32px 0 0;font-size:13px;color:#444444\">{footer}</p>\n\
         </div>\n</body>\n</html>\n",
        texts.tag,
        escape(&page.subject)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsubscribePage<'a> {
    /// Opening the link changes nothing: mail scanners open links too.
    Question(&'a str),
    Done,
    Invalid,
}

/// The page behind the unsubscribe link. It works without scripts and login.
pub fn write_unsubscribe_page(tag: Option<&str>, page: UnsubscribePage<'_>) -> String {
    let texts = language(tag);
    let paragraph = |key: &str| format!("<p>{}</p>", escape(texts.text(key)));
    let body = match page {
        UnsubscribePage::Question(token) => format!(
            "{}\n<form method=\"post\" action=\"?token={}\">\
             <button type=\"submit\">{}</button></form>",
            paragraph("mail.unsubscribe.text"),
            escape(token),
            escape(texts.text("mail.unsubscribe.button"))
        ),
        UnsubscribePage::Done => paragraph("mail.unsubscribe.done"),
        UnsubscribePage::Invalid => paragraph("mail.unsubscribe.invalid"),
    };
    let title = escape(texts.text("mail.unsubscribe.title"));
    format!(
        "<!DOCTYPE html>\n<html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <meta name=\"robots\" content=\"noindex\"><title>{title}</title></head>\n\
         <body><main><h1>{title}</h1>\n{body}</main></body></html>\n",
        texts.tag
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{write_sms, LANGUAGES};
    use serde_json::json;

    const SITE: &str = "https://play.example.test";
    const SECURITY_NOTICES: [&str; 5] = [
        "password_changed",
        "second_factor_enabled",
        "second_factor_removed",
        "sign_in_linked",
        "sign_in_unlinked",
    ];

    fn key() -> ActionTokenKey {
        ActionTokenKey::new(vec![7; 32]).unwrap()
    }

    fn delivery(language: &str, name: &str, content: DeliveryContent) -> Delivery {
        Delivery {
            destination: Zeroizing::new("player@example.test".into()),
            destination_hmac: [0; 32],
            destination_masked: "p***".into(),
            language: Some(language.into()),
            username: name.into(),
            content,
        }
    }

    fn attack(place: &str) -> DeliveryContent {
        DeliveryContent::Notice {
            notice_type: "under_attack".into(),
            facts: json!({"target": {"galaxy": 1, "system": 23, "position": 4},
                          "arrivesAt": 1_798_000_000_i64}),
            place_name: Some(place.into()),
        }
    }

    fn contents() -> Vec<DeliveryContent> {
        let mut all: Vec<_> = [
            "password_reset",
            "email_verification",
            "email_change",
            "email_change_undo",
        ]
        .into_iter()
        .map(|purpose| DeliveryContent::Link {
            purpose: purpose.into(),
            event_id: "ab".repeat(32),
            expires_at_unix: 0,
        })
        .collect();
        for template in SECURITY_NOTICES.into_iter().chain(["unheard_of"]) {
            all.push(DeliveryContent::SecurityNotice {
                template: template.into(),
            });
        }
        all.push(DeliveryContent::VerificationReminder { due_at_unix: 0 });
        all.push(attack("Home"));
        all.push(DeliveryContent::Summary {
            notice_type: "combat_report".into(),
            count: 12,
        });
        all.push(DeliveryContent::Receipt {
            facts: json!({"order": "A-1", "item": "500 Dark Matter", "amount": "4.99",
                          "currency": "EUR", "paidAt": 0}),
        });
        all
    }

    #[test]
    fn dlv_008_every_message_renders_in_all_six_languages() {
        for tag in LANGUAGES {
            for content in contents() {
                let mail =
                    write_email(&delivery(tag, "Ann", content), ("shard-1", 9), SITE, &key())
                        .unwrap();
                assert_eq!(mail.language, tag);
                assert!(mail.html.contains(&format!("<html lang=\"{tag}\">")));
                for text in [&mail.subject, &*mail.text, &*mail.html] {
                    assert!(!text.is_empty() && !text.contains("mail.") && !text.contains('{'));
                }
                assert!(!mail.subject.contains(['\r', '\n']));
            }
            let sms = write_sms(&delivery(tag, "Ann", attack("Home")), &key()).unwrap();
            assert!(sms.contains("[1:23:4]") && !sms.contains("sms."), "{sms}");
        }
    }

    #[test]
    fn every_security_notice_has_its_own_text() {
        for template in SECURITY_NOTICES {
            assert!(
                language(None).has(&format!("mail.{template}.text")),
                "{template}"
            );
        }
    }

    #[test]
    fn links_carry_the_token_after_the_hash_and_security_mail_cannot_be_unsubscribed() {
        let mail = write_email(
            &delivery("en-US", "Ann", contents().remove(0)),
            ("shard-1", 9),
            SITE,
            &key(),
        )
        .unwrap();
        let token = key().token("password_reset", &"ab".repeat(32));
        let link = format!("{SITE}/reset-password#token={}", token.as_str());
        assert!(mail.text.contains(&link) && mail.html.contains(&link));
        assert!(mail.unsubscribe_url.is_none() && !mail.text.contains("unsubscribe"));
        let notice = write_email(
            &delivery("en-US", "Ann", attack("Home")),
            ("shard-1", 9),
            SITE,
            &key(),
        )
        .unwrap()
        .unsubscribe_url
        .unwrap();
        assert!(notice.starts_with(&format!("{SITE}{UNSUBSCRIBE_PATH}?token=shard-1.9.")));
    }

    #[test]
    fn text_from_players_is_escaped_and_makes_no_links() {
        let place = "<img src=x onerror=1>&\"'\r\nBcc: a@b.example https://evil.example\u{202E}";
        let mail = write_email(
            &delivery("en-US", "<b>evil.example", attack(place)),
            ("shard-1", 9),
            SITE,
            &key(),
        )
        .unwrap();
        assert!(!mail.html.contains("<img") && !mail.html.contains("<b>"));
        assert!(mail
            .html
            .contains("&lt;img src=x onerror=1&gt;&amp;&quot;&#39;"));
        for body in [&*mail.html, &*mail.text] {
            assert!(!body.contains("evil.example") && !body.contains("https://evil"));
            assert!(!body.contains("\nBcc") && !body.contains('\u{202E}'));
        }
        let sms = write_sms(&delivery("en-US", "<b>", attack(place)), &key()).unwrap();
        assert!(
            !sms.contains("evil") && crate::sms_parts(&sms) == 1,
            "{sms}"
        );
    }

    #[test]
    fn times_are_civil_dates() {
        assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_time(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(format_time(1_798_035_719), "2026-12-23 14:21 UTC");
    }
}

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
                "email_login" => "login",
                "password_reset" => "reset-password",
                "email_verification" => "verify-email",
                "email_change" => "confirm-email",
                "email_change_undo" => "undo-email",
                _ => return Err(Unwritable("link_purpose_unknown")),
            };
            // After `#`, so that no server and no log ever sees it.
            let token = key.token(purpose, event_id);
            let time = local_time(texts, *expires_at_unix);
            let (url, body) = if purpose == "email_login" {
                let code = Zeroizing::new(platform_db::email_login_code(key, event_id));
                (
                    format!("{site}/{path}#email-login={}", token.as_str()),
                    texts.format("mail.email_login.text", &[("time", &time), ("code", &code)]),
                )
            } else {
                (
                    format!("{site}/{path}#token={}", token.as_str()),
                    texts.format(&format!("mail.{purpose}.text"), &[("time", &time)]),
                )
            };
            Page {
                subject: texts.text(&format!("mail.{purpose}.subject")).to_string(),
                paragraphs: vec![body],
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
                &[("time", &local_time(texts, *due_at_unix))],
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
            let kind = texts.text(&notice_key(texts, notice_type, "subject"));
            Page {
                subject: texts.format_count("mail.summary.subject", *count, &[]),
                paragraphs: vec![texts.format_count(
                    "mail.summary.text",
                    *count,
                    &[("kind", kind)],
                )],
                button: open_button(texts, site),
                notes: vec![texts.text("mail.footer.why").to_string()],
            }
        }
        DeliveryContent::Withdrawal {
            id,
            order,
            full_name,
            contract,
            details,
            submitted_at,
        } => {
            let mut paragraphs = vec![
                texts.format(
                    "mail.withdrawal.received",
                    &[
                        ("case", &id.to_string()),
                        ("date", &local_time(texts, *submitted_at)),
                    ],
                ),
                texts.format("mail.withdrawal.name", &[("name", &player_line(full_name))]),
            ];
            if let Some(order) = order {
                paragraphs
                    .push(texts.format("mail.receipt.order", &[("value", &order.to_string())]));
            }
            if !contract.is_empty() {
                paragraphs.push(texts.format(
                    "mail.withdrawal.contract",
                    &[("contract", &player_line(contract))],
                ));
            }
            if !details.is_empty() {
                paragraphs.push(texts.text("mail.withdrawal.details").to_string());
                paragraphs.extend(details.lines().map(player_line));
            }
            Page {
                subject: texts.text("mail.withdrawal.subject").to_string(),
                paragraphs,
                ..Page::default()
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
            // Receipts from before the number was kept have only the English name.
            let item = facts["darkMatter"].as_i64().map_or_else(
                || player_text(item),
                |amount| {
                    let amount = texts.number(&amount.to_string());
                    texts.format("mail.receipt.dark_matter", &[("amount", &amount)])
                },
            );
            let amount = format!("{}\u{a0}{currency}", texts.number(amount));
            let line = |key: &str, value: &str| texts.format(key, &[("value", value)]);
            let mut paragraphs = vec![
                texts.text("mail.receipt.text").to_string(),
                line("mail.receipt.order", &player_text(order)),
                line("mail.receipt.item", &item),
                line("mail.receipt.amount", &amount),
                line("mail.receipt.date", &local_time(texts, paid_at)),
            ];
            if facts["acceptedTerms"].as_bool() == Some(true)
                && facts["immediateDelivery"].as_bool() == Some(true)
            {
                paragraphs.push(texts.text("mail.receipt.immediate").to_string());
                if let Some(at) = facts["acceptedAt"].as_i64() {
                    paragraphs.push(line("mail.receipt.accepted", &local_time(texts, at)));
                }
                if let Some(version) = fact("termsVersion") {
                    paragraphs.push(line("mail.receipt.version", &player_text(version)));
                }
            }
            Page {
                subject: texts.text("mail.receipt.subject").to_string(),
                paragraphs,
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
                            ("time", &local_time(texts, arrival)),
                        ],
                    )
                    .replace("  ", " ");
            }
        }
        "achievement_unlocked" => {
            let name = facts["code"]
                .as_str()
                .and_then(|code| texts.achievement(code, "name"));
            if let Some(name) = name {
                return texts.format("mail.notice.achievement_unlocked.detail", &[("name", name)]);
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

/// Server time, written as the language writes a date.
fn local_time(texts: &Texts, unix: i64) -> String {
    let (year, month, day, minutes) = civil(unix);
    texts.format(
        "mail.format.time",
        &[
            ("year", &year.to_string()),
            ("month", texts.text(&format!("mail.month.{month}"))),
            ("day", &day.to_string()),
            ("hour", &format!("{:02}", minutes / 60)),
            ("minute", &format!("{:02}", minutes % 60)),
        ],
    )
}

/// Server time in figures only, for SMS: short, and the same in all languages.
pub(crate) fn format_time(unix: i64) -> String {
    let (year, month, day, minutes) = civil(unix);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        minutes / 60,
        minutes % 60
    )
}

/// Year, month, day and the minute of the day, in UTC.
fn civil(unix: i64) -> (i64, i64, i64, i64) {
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
    (year, month, day, seconds / 60)
}

/// Text that a player chose. Mail programs turn `example.com` into a link, so
/// a name could advertise a site in our name; an invisible joiner prevents it.
fn player_text(text: &str) -> String {
    player_line(&text.chars().take(80).collect::<String>())
}

// Long submitted declarations are already size-limited at intake. Preserve
// their full content while preventing mail clients turning words into links.
fn player_line(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for letter in text.chars().filter(|letter| {
        !letter.is_control()
            && !matches!(letter, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
                                   | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
    }) {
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
            "email_login",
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
        all.push(DeliveryContent::Withdrawal {
            id: 42,
            order: Some(9),
            full_name: "Ann".into(),
            contract: "Pack".into(),
            details: "Submitted".into(),
            submitted_at: 0,
        });
        all.push(DeliveryContent::Summary {
            notice_type: "combat_report".into(),
            count: 12,
        });
        for facts in [
            json!({"order": "A-1", "item": "500 Dark Matter", "amount": "4.99",
                   "currency": "EUR", "paidAt": 0}),
            json!({"order": "A-1", "item": "15000 Dark Matter", "darkMatter": 15000,
                   "amount": "99.99", "currency": "EUR", "paidAt": 0}),
        ] {
            all.push(DeliveryContent::Receipt { facts });
        }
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
                    // No key and no open placeholder. "E-mail." can end a sentence.
                    let text = text.replace("e-mail.", "").replace("E-Mail.", "");
                    assert!(!text.is_empty() && !text.contains("mail.") && !text.contains('{'));
                }
                assert!(!mail.subject.contains(['\r', '\n']));
            }
            let sms = write_sms(&delivery(tag, "Ann", attack("Home")), &key()).unwrap();
            assert!(sms.contains("[1:23:4]") && !sms.contains("sms."), "{sms}");
        }
    }

    #[test]
    fn withdrawal_mail_includes_the_declaration_without_markup_or_truncation() {
        let details = format!(
            "{}\n<img src=x> https://external.example End",
            "A".repeat(1900)
        );
        for locale in LANGUAGES {
            let content = DeliveryContent::Withdrawal {
                id: 234,
                order: Some(567),
                full_name: "Player".into(),
                contract: "Dark Matter".into(),
                details: details.clone(),
                submitted_at: 1_798_000_000,
            };
            let mail = write_email(
                &delivery(locale, "Pilot", content),
                ("source", 1),
                SITE,
                &key(),
            )
            .unwrap();
            assert!(mail.text.contains("234") && mail.text.contains("567"));
            assert!(mail.text.contains("Dark Matter") && mail.text.contains(" End"));
            assert!(mail.html.contains("&lt;img src=x&gt;") && !mail.html.contains("<img"));
            assert!(!mail.text.contains("https://external.example"));
            assert!(mail.unsubscribe_url.is_none());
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

    /// ACH-013: in the words of the site, whose list is the only one.
    #[test]
    fn a_mail_names_the_achievement_in_the_language_of_the_player() {
        let earned = |tag: &str, code: &str| {
            let content = DeliveryContent::Notice {
                notice_type: "achievement_unlocked".into(),
                facts: json!({ "code": code }),
                place_name: None,
            };
            write_email(&delivery(tag, "Ann", content), ("shard-1", 9), SITE, &key())
                .unwrap()
                .text
                .to_string()
        };
        for (tag, name) in [
            ("en-US", "\u{201c}New Horizons\u{201d}"),
            ("pt-PT", "\u{ab}Novos horizontes\u{bb}"),
            ("es-ES", "\u{ab}Nuevos horizontes\u{bb}"),
            ("fr-FR", "\u{ab}\u{a0}Nouveaux horizons\u{a0}\u{bb}"),
            ("de-DE", "\u{201e}Neue Horizonte\u{201c}"),
            ("it-IT", "\u{ab}Nuovi orizzonti\u{bb}"),
        ] {
            let mail = earned(tag, "first_colony");
            assert!(mail.contains(name), "{tag}: {mail}");
            // One that the site does not know yet is not named by its code.
            let unknown = earned(tag, "of_tomorrow");
            assert!(
                unknown.contains(language(Some(tag)).text("mail.notice.achievement_unlocked.text"))
            );
            assert!(!unknown.contains("of_tomorrow"));
        }
    }

    /// The names and descriptions of the site exist in every language, for
    /// every entry of the catalogue and every badge.
    #[test]
    fn every_achievement_and_badge_is_translated() {
        let seed = include_str!("../../../database/sql/steps/161_achievements.sql");
        let codes = |from: &str, to: &str| {
            let (_, part) = seed.split_once(from).unwrap();
            let (part, _) = part.split_once(to).unwrap();
            part.lines()
                .filter_map(|line| line.trim().strip_prefix("('"))
                .map(|line| line.split('\'').next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let achievements = codes("CREATE TEMPORARY TABLE catalogue_entry", ") AS entry");
        let badges = codes(
            "INSERT INTO badges (code, name, description) VALUES",
            "ON CONFLICT",
        );
        assert_eq!((achievements.len(), badges.len()), (32, 16));
        // Locked achievements are translated on the server only. Publishing
        // their strings in social.json would reveal their unlock conditions.
        let private = include_str!("../../../database/sql/steps/388_secret_achievements.sql");
        let (translations, _) = private
            .split_once("SET translations = '")
            .unwrap()
            .1
            .split_once("'::jsonb")
            .unwrap();
        let hidden: serde_json::Value = serde_json::from_str(translations).unwrap();
        for tag in LANGUAGES {
            let texts = language(Some(tag));
            for code in &achievements {
                if code == "secret_expedition" {
                    for part in ["name", "description"] {
                        assert!(texts.achievement(code, part).is_none());
                        let label = hidden[tag][part].as_str().unwrap();
                        assert!(!label.is_empty());
                        assert!(tag == "en-US" || label != hidden["en-US"][part]);
                    }
                    continue;
                }
                assert!(texts.achievement(code, "name").is_some(), "{tag}: {code}");
                let about = texts.achievement(code, "description").unwrap();
                let english = language(None).achievement(code, "description").unwrap();
                assert!(tag == "en-US" || about != english, "{tag}: {code}");
            }
            for code in &badges {
                for part in ["name", "description"] {
                    assert!(texts.badge(code, part).is_some(), "{tag}: {code}");
                }
            }
        }
    }

    #[test]
    fn login_mail_carries_both_single_use_choices_without_the_subject_disclosing_them() {
        let seed = key().generate("email_login");
        let code = platform_db::email_login_code(&key(), &seed.event_id);
        let token = key().token("email_login", &seed.event_id);
        for tag in LANGUAGES {
            let content = DeliveryContent::Link {
                purpose: "email_login".into(),
                event_id: seed.event_id.clone(),
                expires_at_unix: 1_798_000_000,
            };
            let mail = write_email(
                &delivery(tag, "Ann", content),
                ("shard-1", 10),
                SITE,
                &key(),
            )
            .unwrap();
            let url = format!("{SITE}/login#email-login={}", token.as_str());
            assert!(mail.text.contains(&url) && mail.html.contains(&url));
            assert!(mail.text.contains(&code) && mail.html.contains(&code));
            assert!(!mail.subject.contains(&code) && !mail.subject.contains(token.as_str()));
            assert!(mail.unsubscribe_url.is_none());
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

    /// SEC-015: whatever a mail may hold of a player, in every language: the
    /// receiver's name, the sender's, a planet's, and any fact of a notice.
    #[test]
    fn no_mail_has_markup_of_a_player() {
        const ATTACK: &str = "'\"><i data-owned>";
        let hostile = json!({
            "from": ATTACK, "item": ATTACK, "code": ATTACK, "reason": ATTACK, "tag": ATTACK,
            "name": ATTACK, "event": ATTACK, "arrivesAt": 1_798_000_000_i64, "order": ATTACK,
            "amount": ATTACK, "currency": ATTACK, "paidAt": 0,
            "target": {"galaxy": 1, "system": 2, "position": 3},
        });
        let mut contents = contents();
        for notice_type in [
            "under_attack",
            "private_message",
            "achievement_unlocked",
            "alliance_message",
            "alliance_application",
            "staff_action",
            "universe_merged",
            "unheard_of",
        ] {
            contents.push(DeliveryContent::Notice {
                notice_type: notice_type.into(),
                facts: hostile.clone(),
                place_name: Some(ATTACK.into()),
            });
        }
        contents.push(DeliveryContent::Receipt { facts: hostile });
        let mut shown = 0;
        for tag in LANGUAGES {
            for content in &contents {
                let Ok(mail) = write_email(
                    &delivery(tag, ATTACK, content.clone()),
                    ("shard-1", 9),
                    SITE,
                    &key(),
                ) else {
                    // A receipt that makes no sense is not sent at all.
                    assert!(matches!(content, DeliveryContent::Receipt { .. }));
                    continue;
                };
                assert!(!mail.html.contains("<i"), "{tag}: {}", *mail.html);
                assert!(!mail.subject.contains(['\r', '\n']));
                shown += mail.html.matches("&lt;i data-owned&gt;").count();
            }
        }
        // At least the greeting of every mail shows the name as text.
        assert!(shown >= LANGUAGES.len() * (contents.len() - 1), "{shown}");
    }

    #[test]
    fn times_are_civil_dates() {
        assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_time(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(format_time(1_798_035_719), "2026-12-23 14:21 UTC");
        for (tag, date) in [
            ("en-US", "December 23, 2026, 14:21 UTC"),
            ("pt-PT", "23 de dezembro de 2026, 14:21 UTC"),
            ("de-DE", "23. Dezember 2026, 14:21 UTC"),
        ] {
            assert_eq!(local_time(language(Some(tag)), 1_798_035_719), date);
        }
    }

    #[test]
    fn receipt_confirms_only_recorded_checkout_consent_in_every_language() {
        for tag in LANGUAGES {
            let texts = language(Some(tag));
            let statement = texts.text("mail.receipt.immediate");
            for flag in [json!(true), json!(false), json!(null), json!("true")] {
                let show = flag == json!(true);
                let facts = json!({"order":"A-1", "item":"500 Dark Matter", "amount":"2.99",
                    "currency":"USD", "paidAt":7200, "acceptedAt":3600,
                    "acceptedTerms":true, "immediateDelivery":flag, "termsVersion":"Sale-12"});
                let mail = write_email(
                    &delivery(tag, "Ann", DeliveryContent::Receipt { facts }),
                    ("shard-1", 9),
                    SITE,
                    &key(),
                )
                .unwrap();
                assert_eq!(mail.text.contains(statement), show);
                for body in [&*mail.text, &*mail.html] {
                    assert_eq!(body.contains("Sale-12"), show);
                    assert_eq!(body.contains("01:00"), show);
                    assert!(body.contains("02:00"));
                }
            }
        }
    }

    #[test]
    fn a_receipt_names_item_and_price_in_the_language_of_the_player() {
        let facts = json!({"order": "A-1", "item": "15000 Dark Matter", "darkMatter": 15000,
                           "amount": "99.99", "currency": "EUR", "paidAt": 0});
        let mail = write_email(
            &delivery("de-DE", "Ann", DeliveryContent::Receipt { facts }),
            ("shard-1", 9),
            SITE,
            &key(),
        )
        .unwrap();
        assert!(
            mail.text.contains("15.000 Dunkle Materie"),
            "{}",
            *mail.text
        );
        assert!(mail.text.contains("99,99\u{a0}EUR"), "{}", *mail.text);
    }
}

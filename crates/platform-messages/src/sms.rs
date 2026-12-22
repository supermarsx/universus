use platform_auth::ActionTokenKey;
use platform_db::{Delivery, DeliveryContent};

use crate::email::{coordinates, format_time, notice_key};
use crate::{language, phone_code, Unwritable};

/// The text of an SMS. It contains nothing written by players: their texts
/// could hold links, and rare letters double the price.
pub fn write_sms(delivery: &Delivery, code_key: &ActionTokenKey) -> Result<String, Unwritable> {
    let texts = language(delivery.language.as_deref());
    Ok(match &delivery.content {
        DeliveryContent::PhoneCode { event_id } => texts.format(
            "sms.phone_code",
            &[("code", &phone_code(code_key, event_id))],
        ),
        DeliveryContent::Notice {
            notice_type, facts, ..
        } => {
            let details = coordinates(facts).zip(facts["arrivesAt"].as_i64());
            match details {
                Some((place, arrival)) if notice_type == "under_attack" => texts.format(
                    "sms.under_attack",
                    &[("coordinates", &place), ("time", &format_time(arrival))],
                ),
                _ => texts.format(
                    "sms.notice",
                    &[(
                        "subject",
                        texts.text(&notice_key(texts, notice_type, "subject")),
                    )],
                ),
            }
        }
        DeliveryContent::Summary { notice_type, count } => texts.format(
            "sms.summary",
            &[
                ("count", &count.to_string()),
                (
                    "kind",
                    texts.text(&notice_key(texts, notice_type, "subject")),
                ),
            ],
        ),
        DeliveryContent::Link { .. }
        | DeliveryContent::SecurityNotice { .. }
        | DeliveryContent::VerificationReminder { .. }
        | DeliveryContent::Receipt { .. } => return Err(Unwritable("content_not_for_sms")),
    })
}

const GSM_BASIC: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?\
¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";
const GSM_EXTENDED: &str = "^{}\\[~]|€";

/// How many parts the networks charge for a text.
pub fn sms_parts(text: &str) -> i32 {
    let gsm = text.chars().try_fold(0_usize, |length, letter| {
        if GSM_BASIC.contains(letter) {
            Some(length + 1)
        } else if GSM_EXTENDED.contains(letter) {
            Some(length + 2)
        } else {
            None
        }
    });
    let (length, single, several) = match gsm {
        Some(length) => (length, 160, 153),
        None => (text.encode_utf16().count(), 70, 67),
    };
    let parts = if length <= single {
        1
    } else {
        length.div_ceil(several)
    };
    i32::try_from(parts).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_counted_as_the_networks_do() {
        for (text, parts) in [
            ("a".repeat(160), 1),
            ("a".repeat(161), 2),
            ("a".repeat(306), 2),
            ("a".repeat(307), 3),
            ("[".repeat(80), 1),
            ("[".repeat(81), 2),
            ("ã".repeat(70), 1),
            ("ã".repeat(71), 2),
            ("é".repeat(160), 1),
        ] {
            assert_eq!(sms_parts(&text), parts, "{text}");
        }
    }
}

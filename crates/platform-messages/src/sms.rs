use platform_auth::ActionTokenKey;
use platform_db::{Delivery, DeliveryContent};

use crate::email::{coordinates, format_time, notice_key};
use crate::{language, phone_code, Unwritable};

/// The text of an SMS. It contains nothing written by players: their texts
/// could hold links, and rare letters double the price.
pub fn write_sms(delivery: &Delivery, code_key: &ActionTokenKey) -> Result<String, Unwritable> {
    let texts = language(delivery.language.as_deref());
    let subject =
        |notice_type: &str| cheap_letters(texts.text(&notice_key(texts, notice_type, "subject")));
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
                _ => texts.format("sms.notice", &[("subject", &subject(notice_type))]),
            }
        }
        DeliveryContent::Summary { notice_type, count } => cheap_letters(&texts.format_count(
            "sms.summary",
            *count,
            &[("kind", &subject(notice_type))],
        )),
        DeliveryContent::Link { .. }
        | DeliveryContent::SecurityNotice { .. }
        | DeliveryContent::VerificationReminder { .. }
        | DeliveryContent::Withdrawal { .. }
        | DeliveryContent::Receipt { .. } => return Err(Unwritable("content_not_for_sms")),
    })
}

/// One letter outside the alphabet of the networks makes the whole SMS dearer,
/// so `ã` becomes `a`, as people write it themselves. Letters without such a
/// relative stay.
fn cheap_letters(text: &str) -> String {
    text.chars()
        .map(|letter| {
            if GSM_BASIC.contains(letter) {
                return letter;
            }
            match letter {
                'á' | 'â' | 'ã' => 'a',
                'Á' | 'À' | 'Â' | 'Ã' => 'A',
                'ç' => 'c',
                'ê' | 'ë' => 'e',
                'È' | 'Ê' | 'Ë' => 'E',
                'í' | 'î' | 'ï' => 'i',
                'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
                'ó' | 'ô' | 'õ' => 'o',
                'Ó' | 'Ò' | 'Ô' | 'Õ' => 'O',
                'ú' | 'û' => 'u',
                'Ú' | 'Ù' | 'Û' => 'U',
                '’' | '‘' => '\'',
                '“' | '”' | '„' | '«' | '»' => '"',
                '\u{a0}' | '\u{202f}' => ' ',
                other => other,
            }
        })
        .collect()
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
    fn no_text_of_ours_makes_an_sms_dear() {
        for tag in crate::LANGUAGES {
            let texts = language(Some(tag));
            for kind in ["combat_report", "trade_offer", "universe_merged", "other"] {
                let delivery = Delivery {
                    destination: zeroize::Zeroizing::new(String::new()),
                    destination_hmac: [0; 32],
                    destination_masked: String::new(),
                    language: Some(texts.tag.into()),
                    username: String::new(),
                    content: DeliveryContent::Summary {
                        notice_type: kind.into(),
                        count: 12_000,
                    },
                };
                let key = ActionTokenKey::new(vec![7; 32]).unwrap();
                let text = write_sms(&delivery, &key).unwrap();
                assert_eq!(sms_parts(&text), 1, "{tag}: {text}");
            }
        }
    }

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

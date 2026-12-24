//! Numbers as each language writes them, the same way as the pages of the game.

#[derive(Debug, Clone, Copy)]
pub(crate) struct Numbers {
    thousands: &'static str,
    decimal: char,
    /// Four digits stay together, as in Portugal, Spain and Italy.
    from_five_digits: bool,
    percent: &'static str,
}

impl Numbers {
    pub(crate) fn of(tag: &str) -> Self {
        let (thousands, decimal, from_five_digits, percent) = match tag {
            "pt-PT" => ("\u{a0}", ',', true, "%"),
            "es-ES" => (".", ',', true, "\u{a0}%"),
            "fr-FR" => ("\u{202f}", ',', false, "\u{a0}%"),
            "de-DE" => (".", ',', false, "\u{a0}%"),
            "it-IT" => (".", ',', true, "%"),
            _ => (",", '.', false, "%"),
        };
        Self {
            thousands,
            decimal,
            from_five_digits,
            percent,
        }
    }

    pub(crate) fn whole(&self, value: i64) -> String {
        let digits = value.unsigned_abs().to_string();
        let mut text = String::new();
        if value < 0 {
            text.push('-');
        }
        let grouped = digits.len() > if self.from_five_digits { 4 } else { 3 };
        for (index, digit) in digits.chars().enumerate() {
            if grouped && index > 0 && (digits.len() - index).is_multiple_of(3) {
                text.push_str(self.thousands);
            }
            text.push(digit);
        }
        text
    }

    /// At most two places, and none that say nothing.
    pub(crate) fn decimal(&self, value: f64) -> String {
        let hundredths = (value * 100.0).round() as i64;
        let (whole, rest) = (hundredths / 100, hundredths.abs() % 100);
        let mut text = self.whole(whole);
        if rest != 0 {
            text.push(self.decimal);
            text.push_str(format!("{rest:02}").trim_end_matches('0'));
        }
        text
    }

    pub(crate) fn percent(&self, value: f64) -> String {
        format!("{}{}", self.decimal(value), self.percent)
    }

    /// Hours, minutes and seconds, with signs that every language uses.
    pub(crate) fn time(&self, seconds: i64) -> String {
        let (hours, minutes, rest) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
        let mut parts = Vec::new();
        for (value, unit) in [(hours, "h"), (minutes, "min"), (rest, "s")] {
            if value != 0 {
                parts.push(format!("{}\u{a0}{unit}", self.whole(value)));
            }
        }
        if parts.is_empty() {
            parts.push("0\u{a0}s".to_string());
        }
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_language() {
        for (tag, thousand, million, share) in [
            ("en-US", "1,000", "1,234,567", "12.5%"),
            ("pt-PT", "1000", "1\u{a0}234\u{a0}567", "12,5%"),
            ("es-ES", "1000", "1.234.567", "12,5\u{a0}%"),
            (
                "fr-FR",
                "1\u{202f}000",
                "1\u{202f}234\u{202f}567",
                "12,5\u{a0}%",
            ),
            ("de-DE", "1.000", "1.234.567", "12,5\u{a0}%"),
            ("it-IT", "1000", "1.234.567", "12,5%"),
        ] {
            let numbers = Numbers::of(tag);
            assert_eq!(numbers.whole(1_000), thousand);
            assert_eq!(numbers.whole(1_234_567), million);
            assert_eq!(numbers.percent(12.5), share);
        }
        let numbers = Numbers::of("en-US");
        assert_eq!(numbers.whole(-90), "-90");
        assert_eq!(numbers.decimal(0.01), "0.01");
        assert_eq!(numbers.time(3_661), "1\u{a0}h 1\u{a0}min 1\u{a0}s");
        assert_eq!(numbers.time(7_200), "2\u{a0}h");
    }
}

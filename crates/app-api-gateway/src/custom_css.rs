//! A player's own CSS (UIX-010 to UIX-012), read by a real CSS parser.
//!
//! Nothing of the text a player typed reaches a browser. What is on the lists
//! below is written out again from the parsed values; everything else is left
//! out and named to the player. An escape such as `\75rl(` is decoded before it
//! is looked up, so it hides nothing, and none is ever written.
//!
//! What this keeps out, also from somebody who was talked into pasting a text:
//! - requests to other addresses: no `url()`, `image-set()`, `@import`,
//!   `@font-face`, and no at-rule or function that is not listed;
//! - reading the page: no attribute selectors, no `:has()`, no `attr()`;
//! - covering or imitating other controls: no position, size, transform,
//!   negative margin or text content; the game area is clipped, and it is the
//!   only place a selector can reach. Dialogs, the menu and notices are outside;
//! - values that arrive another way: no custom properties, no `var()`.
//!
//! The text is stored as it was typed and read again at every use, so a list
//! that becomes shorter also applies to what was saved before.

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, ParseErrorKind, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};
use serde::Serialize;

pub const MAX_BYTES: usize = 32 * 1024;
const MAX_RULES: usize = 300;
const MAX_SELECTORS: usize = 20;
const MAX_STEPS: usize = 5;
const MAX_REPORTS: usize = 50;

/// The game area, twice so that it wins against the rules of the site. The site
/// puts this class on game pages only.
const SCOPE: &str = ".game-skin.game-skin";
/// Written before the rules of a player: nothing in the area shows outside it.
const FRAME: &str = ".game-skin{overflow:clip;isolation:isolate}\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    AtRule,
    Selector,
    Property,
    Value,
    Nested,
    TooMuch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Removed {
    /// Counted from 1.
    pub line: u32,
    pub reason: Reason,
    /// The start of what was left out, as it was typed: plain text.
    pub what: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CleanCss {
    /// Empty if nothing is left.
    pub css: String,
    pub removed: Vec<Removed>,
}

type Refusal = ParseError<Reason>;

fn refused<T>(reason: Reason) -> Result<T, Refusal> {
    Err(ParseError::custom(reason))
}

pub fn clean(source: &str) -> CleanCss {
    let mut result = CleanCss::default();
    if source.len() > MAX_BYTES {
        result.report(0, Reason::TooMuch, "");
        return result;
    }
    let mut parser = Parser::new(source);
    let mut sheet = Sheet {
        rules: 0,
        removed: Vec::new(),
    };
    let mut rules = String::new();
    let mut problems = Vec::new();
    for item in StyleSheetParser::new(&mut parser, &mut sheet) {
        match item {
            Ok(rule) => rules.push_str(&rule),
            Err((error, text, place)) => {
                problems.push((place.line, reason_of(&error, Reason::Selector), text))
            }
        }
    }
    result.removed = sheet.removed;
    for (line, reason, text) in problems {
        result.report(line, reason, text);
    }
    result.removed.sort_by_key(|removed| removed.line);
    result.removed.truncate(MAX_REPORTS);
    if !rules.is_empty() {
        result.css = [FRAME, &rules].concat();
    }
    result
}

fn reason_of(error: &Refusal, otherwise: Reason) -> Reason {
    match error.kind {
        ParseErrorKind::Custom(reason) => reason,
        ParseErrorKind::Basic(_) => otherwise,
    }
}

fn removed(line: u32, reason: Reason, text: &str) -> Removed {
    let text = text.trim_end().trim_end_matches([';', '{']);
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut what: String = words.chars().take(60).collect();
    if what.len() < words.len() {
        what.push('…');
    }
    Removed {
        line: line + 1,
        reason,
        what,
    }
}

impl CleanCss {
    fn report(&mut self, line: u32, reason: Reason, text: &str) {
        self.removed.push(removed(line, reason, text));
    }
}

struct Sheet {
    rules: usize,
    removed: Vec<Removed>,
}

impl<'i> AtRuleParser<'i> for Sheet {
    type Prelude = ();
    type AtRule = String;
    type Error = Reason;

    fn parse_prelude(
        &mut self,
        _name: CowRcStr<'i>,
        _input: &mut Parser<'i>,
    ) -> Result<(), Refusal> {
        refused(Reason::AtRule)
    }
}

impl<'i> QualifiedRuleParser<'i> for Sheet {
    type Prelude = String;
    type QualifiedRule = String;
    type Error = Reason;

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<String, Refusal> {
        if self.rules >= MAX_RULES {
            return refused(Reason::TooMuch);
        }
        selectors(input)
    }

    fn parse_block(
        &mut self,
        selectors: String,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<String, Refusal> {
        self.rules += 1;
        let mut declarations = String::new();
        for item in RuleBodyParser::new(input, &mut Body) {
            match item {
                Ok(declaration) => declarations.push_str(&declaration),
                Err((error, text, place)) if self.removed.len() < MAX_REPORTS => {
                    let reason = reason_of(&error, Reason::Value);
                    self.removed.push(removed(place.line, reason, text));
                }
                Err(_) => {}
            }
        }
        Ok(if declarations.is_empty() {
            String::new()
        } else {
            format!("{selectors}{{{declarations}}}\n")
        })
    }
}

// ---------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------

/// Elements of game pages. `html` and `body` are not in the game area.
const ELEMENTS: &[&str] = &[
    "a", "article", "aside", "button", "caption", "dd", "details", "div", "dl", "dt", "em",
    "fieldset", "figure", "footer", "form", "h2", "h3", "h4", "header", "hr", "img", "input",
    "label", "legend", "li", "ol", "p", "progress", "section", "select", "small", "span", "strong",
    "summary", "svg", "table", "tbody", "td", "textarea", "th", "thead", "time", "tr", "ul",
];
const STATES: &[&str] = &["hover", "first-child", "last-child", "only-child"];

fn selectors(input: &mut Parser) -> Result<String, Refusal> {
    let mut list = Vec::new();
    loop {
        list.push(selector(input)?);
        if list.len() > MAX_SELECTORS {
            return refused(Reason::TooMuch);
        }
        match input.next() {
            Ok(Token::Comma) => {}
            Err(_) => return Ok(list.join(",")),
            Ok(_) => return refused(Reason::Selector),
        }
    }
}

/// One selector, up to a comma or the end.
fn selector(input: &mut Parser) -> Result<String, Refusal> {
    let mut text = format!("{SCOPE} ");
    let mut steps = 1;
    // Whether something was named since the last combinator.
    let mut named = false;
    let mut waiting: Option<char> = None;
    input.skip_whitespace();
    loop {
        let before = input.state();
        let token = match input.next_including_whitespace() {
            Ok(token) => token.clone(),
            Err(_) => break,
        };
        match token {
            Token::Comma => {
                input.reset(&before);
                break;
            }
            Token::WhiteSpace(_) => {
                if named && waiting.is_none() {
                    waiting = Some(' ');
                }
                continue;
            }
            Token::Delim(sign @ ('>' | '+' | '~'))
                if named && matches!(waiting, None | Some(' ')) =>
            {
                waiting = Some(sign);
                continue;
            }
            _ => {}
        }
        if let Some(sign) = waiting.take() {
            steps += 1;
            if steps > MAX_STEPS {
                return refused(Reason::TooMuch);
            }
            text.push(sign);
            named = false;
        }
        match token {
            Token::Ident(name) if !named => {
                let name = name.to_ascii_lowercase();
                if !ELEMENTS.contains(&name.as_str()) {
                    return refused(Reason::Selector);
                }
                text.push_str(&name);
            }
            Token::Delim('*') if !named => text.push('*'),
            Token::Delim('.') => match input.next_including_whitespace() {
                Ok(Token::Ident(name)) if is_class(name) => {
                    text.push('.');
                    text.push_str(name);
                }
                _ => return refused(Reason::Selector),
            },
            Token::Colon => {
                let token = input.next_including_whitespace().cloned();
                match token {
                    Ok(Token::Ident(name)) => {
                        let name = name.to_ascii_lowercase();
                        if !STATES.contains(&name.as_str()) {
                            return refused(Reason::Selector);
                        }
                        text.push(':');
                        text.push_str(&name);
                    }
                    Ok(Token::Function(name)) if name.eq_ignore_ascii_case("nth-child") => {
                        let which = input.parse_nested_block(position)?;
                        text.push_str(":nth-child(");
                        text.push_str(&which);
                        text.push(')');
                    }
                    _ => return refused(Reason::Selector),
                }
            }
            _ => return refused(Reason::Selector),
        }
        named = true;
    }
    if named && matches!(waiting, None | Some(' ')) {
        Ok(text)
    } else {
        refused(Reason::Selector)
    }
}

/// `odd`, `even` or a number.
fn position(input: &mut Parser) -> Result<String, Refusal> {
    match input.next() {
        Ok(Token::Ident(word)) if word.eq_ignore_ascii_case("odd") => Ok("odd".into()),
        Ok(Token::Ident(word)) if word.eq_ignore_ascii_case("even") => Ok("even".into()),
        Ok(Token::Number {
            int_value: Some(number @ 1..=1000),
            ..
        }) => Ok(number.to_string()),
        _ => refused(Reason::Selector),
    }
}

/// Classes are written out as they are, so only plain letters pass.
fn is_class(name: &str) -> bool {
    name.len() <= 60
        && name.starts_with(|first: char| first.is_ascii_alphabetic())
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_'))
}

// ---------------------------------------------------------------------------
// Declarations
// ---------------------------------------------------------------------------

struct Body;

impl<'i> AtRuleParser<'i> for Body {
    type Prelude = ();
    type AtRule = String;
    type Error = Reason;

    fn parse_prelude(
        &mut self,
        _name: CowRcStr<'i>,
        _input: &mut Parser<'i>,
    ) -> Result<(), Refusal> {
        refused(Reason::AtRule)
    }
}

/// Rules inside of rules could leave the game area by `&` and `:root`.
impl<'i> QualifiedRuleParser<'i> for Body {
    type Prelude = ();
    type QualifiedRule = String;
    type Error = Reason;

    fn parse_prelude(&mut self, _input: &mut Parser<'i>) -> Result<(), Refusal> {
        refused(Reason::Nested)
    }
}

impl<'i> RuleBodyItemParser<'i, String, Reason> for Body {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

impl<'i> DeclarationParser<'i> for Body {
    type Declaration = String;
    type Error = Reason;

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<String, Refusal> {
        let name = name.to_ascii_lowercase();
        let Some(kind) = kind_of(&name) else {
            return refused(Reason::Property);
        };
        let value = value(input, &kind)?;
        Ok(format!("{name}:{value};"))
    }
}

/// What a property accepts. A browser checks the order; the numbers and words
/// decide what can be done with it.
#[derive(Clone, Copy)]
struct Kind {
    words: &'static [&'static str],
    colours: bool,
    gradients: bool,
    /// Largest length in pixels; `rem` counts 16 of them.
    longest: f32,
    negative: bool,
    /// Range of plain numbers and of percentages.
    numbers: Option<(f32, f32)>,
    percentages: Option<(f32, f32)>,
    commas: bool,
}

const NOTHING: Kind = Kind {
    words: &[],
    colours: false,
    gradients: false,
    longest: 0.0,
    negative: false,
    numbers: None,
    percentages: None,
    commas: false,
};

const LINES: &[&str] = &["none", "solid", "dashed", "dotted", "double"];

fn kind_of(property: &str) -> Option<Kind> {
    let colour = Kind {
        colours: true,
        ..NOTHING
    };
    let space = Kind {
        longest: 48.0,
        ..NOTHING
    };
    let words = |words| Kind { words, ..NOTHING };
    Some(match property {
        "color"
        | "background-color"
        | "border-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "border-block-color"
        | "border-inline-color"
        | "text-decoration-color"
        | "fill"
        | "stroke"
        | "accent-color"
        | "caret-color" => colour,
        "background" | "background-image" => Kind {
            words: &["none"],
            colours: property == "background",
            gradients: true,
            commas: true,
            ..NOTHING
        },
        "border"
        | "border-top"
        | "border-right"
        | "border-bottom"
        | "border-left"
        | "border-block"
        | "border-inline"
        | "border-block-start"
        | "border-block-end"
        | "border-inline-start"
        | "border-inline-end" => Kind {
            words: LINES,
            colours: true,
            longest: 8.0,
            ..NOTHING
        },
        "border-width" => Kind {
            longest: 8.0,
            ..NOTHING
        },
        "border-style" => words(LINES),
        "border-radius" => Kind {
            longest: 48.0,
            percentages: Some((0.0, 50.0)),
            ..NOTHING
        },
        "box-shadow" | "text-shadow" => Kind {
            words: &["none", "inset"],
            colours: true,
            longest: 40.0,
            negative: true,
            commas: true,
            ..NOTHING
        },
        "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left"
        | "padding-block" | "padding-inline" | "margin" | "margin-top" | "margin-right"
        | "margin-bottom" | "margin-left" | "margin-block" | "margin-inline" | "gap"
        | "row-gap" | "column-gap" => space,
        "font-size" => Kind {
            // No `em` and no percentages: they multiply from element to element.
            longest: 32.0,
            ..NOTHING
        },
        "font-weight" => Kind {
            words: &["normal", "bold"],
            numbers: Some((100.0, 900.0)),
            ..NOTHING
        },
        "font-style" => words(&["normal", "italic"]),
        "font-stretch" => Kind {
            percentages: Some((62.0, 125.0)),
            ..NOTHING
        },
        "font-family" => Kind {
            words: &[
                "serif",
                "sans-serif",
                "monospace",
                "system-ui",
                "ui-rounded",
                "ui-monospace",
                "ui-serif",
                "ui-sans-serif",
            ],
            commas: true,
            ..NOTHING
        },
        "font-variant-numeric" => words(&["normal", "tabular-nums"]),
        "letter-spacing" | "word-spacing" => Kind {
            words: &["normal"],
            longest: 8.0,
            ..NOTHING
        },
        "line-height" => Kind {
            words: &["normal"],
            numbers: Some((1.0, 3.0)),
            ..NOTHING
        },
        "text-align" => words(&["start", "end", "left", "right", "center"]),
        "text-transform" => words(&["none", "uppercase", "lowercase", "capitalize"]),
        "text-decoration" | "text-decoration-line" => words(&["none", "underline", "overline"]),
        "text-decoration-style" => words(&["solid", "double", "dotted", "dashed", "wavy"]),
        "opacity" => Kind {
            // Nothing disappears.
            numbers: Some((0.4, 1.0)),
            ..NOTHING
        },
        _ => return None,
    })
}

fn value(input: &mut Parser, kind: &Kind) -> Result<String, Refusal> {
    let mut parts = Vec::new();
    while let Ok(token) = input.next().cloned() {
        if token == Token::Comma {
            if !kind.commas || parts.is_empty() {
                return refused(Reason::Value);
            }
            parts.push(",".to_string());
            continue;
        }
        parts.push(part(&token, input, kind)?);
        if parts.len() > 60 {
            return refused(Reason::TooMuch);
        }
    }
    if parts.is_empty() {
        return refused(Reason::Value);
    }
    Ok(parts.join(" "))
}

fn part(token: &Token, input: &mut Parser, kind: &Kind) -> Result<String, Refusal> {
    let written = match token {
        Token::Ident(word) => {
            let word = word.to_ascii_lowercase();
            (kind.words.contains(&word.as_str()) || (kind.colours && is_colour_name(&word)))
                .then_some(word)
        }
        Token::Hash(digits) | Token::IDHash(digits) if kind.colours => hex(digits),
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            if kind.colours && COLOUR_FUNCTIONS.contains(&name.as_str()) {
                return input.parse_nested_block(|input| colour_function(&name, input));
            }
            if kind.gradients && GRADIENTS.contains(&name.as_str()) {
                return input.parse_nested_block(|input| gradient(&name, input));
            }
            None
        }
        Token::Number { value, .. } => match kind.numbers {
            Some(range) => within(*value, range),
            None => (*value == 0.0).then(|| "0".to_string()),
        },
        Token::Percentage { unit_value, .. } => kind
            .percentages
            .and_then(|range| within(unit_value * 100.0, range))
            .map(|number| format!("{number}%")),
        Token::Dimension { value, unit, .. } => length(*value, unit, kind.longest, kind.negative),
        _ => None,
    };
    written.map_or_else(|| refused(Reason::Value), Ok)
}

fn within(value: f32, (least, most): (f32, f32)) -> Option<String> {
    (value.is_finite() && value >= least && value <= most).then(|| number(value))
}

/// Never with an exponent, which `{}` does not write.
fn number(value: f32) -> String {
    let rounded = (f64::from(value) * 1000.0).round() / 1000.0;
    // Not "-0".
    format!("{}", rounded + 0.0)
}

fn length(value: f32, unit: &str, longest: f32, negative: bool) -> Option<String> {
    let unit = unit.to_ascii_lowercase();
    let pixels = match unit.as_str() {
        "px" => value,
        "rem" => value * 16.0,
        _ => return None,
    };
    let least = if negative { -longest } else { 0.0 };
    within(pixels, (least, longest)).map(|_| format!("{}{unit}", number(value)))
}

fn is_colour_name(word: &str) -> bool {
    matches!(word, "transparent" | "currentcolor")
        || cssparser::color::parse_named_color(word).is_ok()
}

fn hex(digits: &str) -> Option<String> {
    (matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("#{}", digits.to_ascii_lowercase()))
}

const COLOUR_FUNCTIONS: &[&str] = &["rgb", "rgba", "hsl", "hsla", "hwb", "oklab", "oklch"];
const GRADIENTS: &[&str] = &[
    "linear-gradient",
    "radial-gradient",
    "conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
];

fn angle(value: f32, unit: &str) -> Option<String> {
    let unit = unit.to_ascii_lowercase();
    if !matches!(unit.as_str(), "deg" | "turn" | "rad") {
        return None;
    }
    within(value, (-720.0, 720.0)).map(|number| format!("{number}{unit}"))
}

fn colour_function(name: &str, input: &mut Parser) -> Result<String, Refusal> {
    let mut parts = Vec::new();
    while let Ok(token) = input.next().cloned() {
        let written = match &token {
            Token::Comma => Some(",".to_string()),
            Token::Delim('/') => Some("/".to_string()),
            Token::Number { value, .. } => within(*value, (-1000.0, 1000.0)),
            Token::Percentage { unit_value, .. } => {
                within(unit_value * 100.0, (-1000.0, 1000.0)).map(|number| format!("{number}%"))
            }
            Token::Dimension { value, unit, .. } => angle(*value, unit),
            _ => None,
        };
        match written {
            Some(written) if parts.len() < 10 => parts.push(written),
            _ => return refused(Reason::Value),
        }
    }
    Ok(format!("{name}({})", parts.join(" ")))
}

fn gradient(name: &str, input: &mut Parser) -> Result<String, Refusal> {
    const WORDS: &[&str] = &[
        "to",
        "top",
        "right",
        "bottom",
        "left",
        "center",
        "at",
        "from",
        "circle",
        "ellipse",
        "closest-side",
        "closest-corner",
        "farthest-side",
        "farthest-corner",
    ];
    let stops = Kind {
        words: WORDS,
        colours: true,
        longest: 2000.0,
        percentages: Some((0.0, 100.0)),
        commas: true,
        ..NOTHING
    };
    let mut parts = Vec::new();
    while let Ok(token) = input.next().cloned() {
        let written = match &token {
            Token::Comma => ",".to_string(),
            Token::Dimension { value, unit, .. } => match angle(*value, unit) {
                Some(angle) => angle,
                None => part(&token, input, &stops)?,
            },
            _ => part(&token, input, &stops)?,
        };
        parts.push(written);
        if parts.len() > 60 {
            return refused(Reason::TooMuch);
        }
    }
    Ok(format!("{name}({})", parts.join(" ")))
}

#[cfg(test)]
#[path = "custom_css/tests.rs"]
mod tests;

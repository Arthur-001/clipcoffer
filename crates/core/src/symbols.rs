use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use uuid::Uuid;

use crate::app_data_dir;
use crate::error::{CoreError, Result};

const CLDR_EN_GZ: &[u8] = include_bytes!("../assets/cldr_en.json.gz");
const CLDR_JSON_BASE: &str =
    "https://raw.githubusercontent.com/unicode-org/cldr-json/main/cldr-json";

#[derive(Debug, Clone)]
pub struct SymbolEntry {
    pub glyph: String,
    pub name: String,
    pub category: String,
    pub keywords: String,
    pub codepoint: String,
    pub is_emoji: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct SymbolLangInfo {
    pub code: &'static str,
    pub name: &'static str,
    pub native_name: &'static str,
    pub builtin: bool,
}

pub const SYMBOL_LANGUAGES: &[SymbolLangInfo] = &[
    SymbolLangInfo { code: "en", name: "English", native_name: "English", builtin: true },
    SymbolLangInfo { code: "fa", name: "Persian (Farsi)", native_name: "فارسی", builtin: false },
    SymbolLangInfo { code: "ar", name: "Arabic", native_name: "العربية", builtin: false },
    SymbolLangInfo { code: "de", name: "German", native_name: "Deutsch", builtin: false },
    SymbolLangInfo { code: "es", name: "Spanish", native_name: "Español", builtin: false },
    SymbolLangInfo { code: "fr", name: "French", native_name: "Français", builtin: false },
    SymbolLangInfo { code: "it", name: "Italian", native_name: "Italiano", builtin: false },
    SymbolLangInfo { code: "pt", name: "Portuguese", native_name: "Português", builtin: false },
    SymbolLangInfo { code: "ru", name: "Russian", native_name: "Русский", builtin: false },
    SymbolLangInfo { code: "tr", name: "Turkish", native_name: "Türkçe", builtin: false },
    SymbolLangInfo { code: "zh", name: "Chinese (Simplified)", native_name: "简体中文", builtin: false },
    SymbolLangInfo { code: "ja", name: "Japanese", native_name: "日本語", builtin: false },
    SymbolLangInfo { code: "ko", name: "Korean", native_name: "한국어", builtin: false },
    SymbolLangInfo { code: "hi", name: "Hindi", native_name: "हिन्दी", builtin: false },
    SymbolLangInfo { code: "nl", name: "Dutch", native_name: "Nederlands", builtin: false },
    SymbolLangInfo { code: "pl", name: "Polish", native_name: "Polski", builtin: false },
    SymbolLangInfo { code: "uk", name: "Ukrainian", native_name: "Українська", builtin: false },
    SymbolLangInfo { code: "sv", name: "Swedish", native_name: "Svenska", builtin: false },
    SymbolLangInfo { code: "el", name: "Greek", native_name: "Ελληνικά", builtin: false },
    SymbolLangInfo { code: "he", name: "Hebrew", native_name: "עברית", builtin: false },
    SymbolLangInfo { code: "id", name: "Indonesian", native_name: "Bahasa Indonesia", builtin: false },
    SymbolLangInfo { code: "vi", name: "Vietnamese", native_name: "Tiếng Việt", builtin: false },
    SymbolLangInfo { code: "th", name: "Thai", native_name: "ไทย", builtin: false },
    SymbolLangInfo { code: "cs", name: "Czech", native_name: "Čeština", builtin: false },
];

pub const EMOJI_CATEGORIES: &[&str] = &[
    "All",
    "Smileys & Emotion",
    "People & Body",
    "Animals & Nature",
    "Food & Drink",
    "Travel & Places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
];

pub const SYMBOL_CATEGORIES: &[&str] = &[
    "All",
    "Dashes & Lines",
    "Stars & Marks",
    "Shapes & Blocks",
    "Punctuation & Quotes",
    "Box Drawing",
    "Currency",
    "Technical & Keyboard",
    "Enclosed & Circled",
];

pub const MATH_CATEGORIES: &[&str] = &[
    "All",
    "Operators",
    "Relations",
    "Greek",
    "Calculus & Letterlike",
    "Logic & Sets",
    "Geometry & Brackets",
    "Arrows",
    "Scripts & Fractions",
];

/// Curated priority entries with friendly everyday search aliases so the most useful
/// symbols always appear at the top of their category before the full Unicode block expansion.
struct PrioritySpec {
    ch: char,
    category: &'static str,
    aliases: &'static str,
}

/// Official Unicode block ranges automatically expanded via `unicode_names2` (zero manual glyph listing).
struct BlockSpec {
    start: u32,
    end: u32,
    category: &'static str,
    extra_keywords: &'static str,
}

const GENERAL_PRIORITY: &[PrioritySpec] = &[
    // Dashes, Hyphens & Underlines
    PrioritySpec { ch: '\u{2010}', category: "Dashes & Lines", aliases: "hyphen short dash" },
    PrioritySpec { ch: '\u{2011}', category: "Dashes & Lines", aliases: "non-breaking hyphen dash" },
    PrioritySpec { ch: '\u{2012}', category: "Dashes & Lines", aliases: "figure dash hyphen number" },
    PrioritySpec { ch: '\u{2013}', category: "Dashes & Lines", aliases: "en dash medium hyphen range" },
    PrioritySpec { ch: '\u{2014}', category: "Dashes & Lines", aliases: "em dash long hyphen" },
    PrioritySpec { ch: '\u{2015}', category: "Dashes & Lines", aliases: "horizontal bar long dash quotation" },
    PrioritySpec { ch: '\u{2E3A}', category: "Dashes & Lines", aliases: "two-em dash extra long hyphen" },
    PrioritySpec { ch: '\u{2E3B}', category: "Dashes & Lines", aliases: "three-em dash longest hyphen divider" },
    PrioritySpec { ch: '\u{2212}', category: "Dashes & Lines", aliases: "minus sign dash hyphen" },
    PrioritySpec { ch: '\u{3030}', category: "Dashes & Lines", aliases: "wavy dash squiggle" },
    PrioritySpec { ch: '_', category: "Dashes & Lines", aliases: "underscore underline low line" },
    PrioritySpec { ch: '\u{FF3F}', category: "Dashes & Lines", aliases: "fullwidth underscore long underline wide low line" },
    PrioritySpec { ch: '\u{2017}', category: "Dashes & Lines", aliases: "double underline double low line" },
    PrioritySpec { ch: '\u{203E}', category: "Dashes & Lines", aliases: "overline macron top line" },
    PrioritySpec { ch: '\u{23AF}', category: "Dashes & Lines", aliases: "horizontal line extension long bar" },
    PrioritySpec { ch: '\u{2500}', category: "Dashes & Lines", aliases: "light horizontal line divider" },
    PrioritySpec { ch: '\u{2501}', category: "Dashes & Lines", aliases: "heavy thick horizontal line divider" },
    PrioritySpec { ch: '\u{2550}', category: "Dashes & Lines", aliases: "double horizontal line divider" },
    PrioritySpec { ch: '\u{2504}', category: "Dashes & Lines", aliases: "dashed horizontal line" },
    PrioritySpec { ch: '\u{2502}', category: "Dashes & Lines", aliases: "vertical line bar pipe" },
    PrioritySpec { ch: '\u{2503}', category: "Dashes & Lines", aliases: "heavy thick vertical line bar" },
    PrioritySpec { ch: '\u{2551}', category: "Dashes & Lines", aliases: "double vertical line bar" },
    PrioritySpec { ch: '\u{00A6}', category: "Dashes & Lines", aliases: "broken vertical bar pipe" },
    // Stars & Marks
    PrioritySpec { ch: '★', category: "Stars & Marks", aliases: "star filled black star rating favorite" },
    PrioritySpec { ch: '☆', category: "Stars & Marks", aliases: "star outline white star rating" },
    PrioritySpec { ch: '✦', category: "Stars & Marks", aliases: "four pointed star sparkle" },
    PrioritySpec { ch: '✧', category: "Stars & Marks", aliases: "white four pointed star sparkle" },
    PrioritySpec { ch: '✶', category: "Stars & Marks", aliases: "six pointed star" },
    PrioritySpec { ch: '✴', category: "Stars & Marks", aliases: "eight pointed star" },
    PrioritySpec { ch: '✳', category: "Stars & Marks", aliases: "eight spoked asterisk star" },
    PrioritySpec { ch: '✱', category: "Stars & Marks", aliases: "heavy asterisk star" },
    PrioritySpec { ch: '❄', category: "Stars & Marks", aliases: "snowflake star" },
    PrioritySpec { ch: '✓', category: "Stars & Marks", aliases: "check checkmark tick yes done" },
    PrioritySpec { ch: '✔', category: "Stars & Marks", aliases: "heavy check checkmark tick yes done" },
    PrioritySpec { ch: '✕', category: "Stars & Marks", aliases: "cross x cancel multiply close" },
    PrioritySpec { ch: '✖', category: "Stars & Marks", aliases: "heavy cross x cancel close" },
    PrioritySpec { ch: '✗', category: "Stars & Marks", aliases: "ballot x cross no wrong" },
    PrioritySpec { ch: '✘', category: "Stars & Marks", aliases: "heavy ballot x cross no wrong" },
    PrioritySpec { ch: '☐', category: "Stars & Marks", aliases: "checkbox unchecked ballot box todo" },
    PrioritySpec { ch: '☑', category: "Stars & Marks", aliases: "checkbox checked ballot box done" },
    PrioritySpec { ch: '☒', category: "Stars & Marks", aliases: "checkbox x crossed ballot box" },
    PrioritySpec { ch: '♥', category: "Stars & Marks", aliases: "heart suit love" },
    PrioritySpec { ch: '♡', category: "Stars & Marks", aliases: "white heart outline love" },
    PrioritySpec { ch: '♠', category: "Stars & Marks", aliases: "spade card suit" },
    PrioritySpec { ch: '♣', category: "Stars & Marks", aliases: "club card suit" },
    PrioritySpec { ch: '♦', category: "Stars & Marks", aliases: "diamond card suit" },
    // Shapes & Blocks
    PrioritySpec { ch: '■', category: "Shapes & Blocks", aliases: "square filled box block" },
    PrioritySpec { ch: '□', category: "Shapes & Blocks", aliases: "square outline empty box" },
    PrioritySpec { ch: '▪', category: "Shapes & Blocks", aliases: "small square bullet" },
    PrioritySpec { ch: '▫', category: "Shapes & Blocks", aliases: "small white square bullet" },
    PrioritySpec { ch: '▬', category: "Shapes & Blocks", aliases: "rectangle filled horizontal bar" },
    PrioritySpec { ch: '▭', category: "Shapes & Blocks", aliases: "rectangle outline white horizontal" },
    PrioritySpec { ch: '▮', category: "Shapes & Blocks", aliases: "vertical rectangle filled bar" },
    PrioritySpec { ch: '▯', category: "Shapes & Blocks", aliases: "vertical rectangle outline bar" },
    PrioritySpec { ch: '▰', category: "Shapes & Blocks", aliases: "parallelogram filled" },
    PrioritySpec { ch: '▱', category: "Shapes & Blocks", aliases: "parallelogram outline" },
    PrioritySpec { ch: '●', category: "Shapes & Blocks", aliases: "circle filled dot bullet" },
    PrioritySpec { ch: '○', category: "Shapes & Blocks", aliases: "circle outline ring hollow" },
    PrioritySpec { ch: '◉', category: "Shapes & Blocks", aliases: "fisheye target circle radio" },
    PrioritySpec { ch: '◎', category: "Shapes & Blocks", aliases: "bullseye concentric circle" },
    PrioritySpec { ch: '▲', category: "Shapes & Blocks", aliases: "triangle up filled arrow" },
    PrioritySpec { ch: '△', category: "Shapes & Blocks", aliases: "triangle up outline" },
    PrioritySpec { ch: '▶', category: "Shapes & Blocks", aliases: "triangle right play filled" },
    PrioritySpec { ch: '▷', category: "Shapes & Blocks", aliases: "triangle right outline" },
    PrioritySpec { ch: '▼', category: "Shapes & Blocks", aliases: "triangle down filled" },
    PrioritySpec { ch: '▽', category: "Shapes & Blocks", aliases: "triangle down outline" },
    PrioritySpec { ch: '◀', category: "Shapes & Blocks", aliases: "triangle left filled" },
    PrioritySpec { ch: '◁', category: "Shapes & Blocks", aliases: "triangle left outline" },
    PrioritySpec { ch: '◆', category: "Shapes & Blocks", aliases: "diamond filled rhombus" },
    PrioritySpec { ch: '◇', category: "Shapes & Blocks", aliases: "diamond outline rhombus" },
    PrioritySpec { ch: '░', category: "Shapes & Blocks", aliases: "light shade block progress" },
    PrioritySpec { ch: '▒', category: "Shapes & Blocks", aliases: "medium shade block progress" },
    PrioritySpec { ch: '▓', category: "Shapes & Blocks", aliases: "dark shade block progress" },
    PrioritySpec { ch: '█', category: "Shapes & Blocks", aliases: "full block solid bar progress" },
    // Punctuation & Quotes
    PrioritySpec { ch: '…', category: "Punctuation & Quotes", aliases: "ellipsis three dots" },
    PrioritySpec { ch: '•', category: "Punctuation & Quotes", aliases: "bullet dot list" },
    PrioritySpec { ch: '·', category: "Punctuation & Quotes", aliases: "middle dot interpunct" },
    PrioritySpec { ch: '◦', category: "Punctuation & Quotes", aliases: "white bullet circle list" },
    PrioritySpec { ch: '‣', category: "Punctuation & Quotes", aliases: "triangular bullet list" },
    PrioritySpec { ch: '‘', category: "Punctuation & Quotes", aliases: "left single quote curly" },
    PrioritySpec { ch: '’', category: "Punctuation & Quotes", aliases: "right single quote apostrophe curly" },
    PrioritySpec { ch: '“', category: "Punctuation & Quotes", aliases: "left double quote curly" },
    PrioritySpec { ch: '”', category: "Punctuation & Quotes", aliases: "right double quote curly" },
    PrioritySpec { ch: '«', category: "Punctuation & Quotes", aliases: "left guillemet angle quote" },
    PrioritySpec { ch: '»', category: "Punctuation & Quotes", aliases: "right guillemet angle quote" },
    PrioritySpec { ch: '§', category: "Punctuation & Quotes", aliases: "section legal law" },
    PrioritySpec { ch: '¶', category: "Punctuation & Quotes", aliases: "pilcrow paragraph" },
    PrioritySpec { ch: '†', category: "Punctuation & Quotes", aliases: "dagger footnote" },
    PrioritySpec { ch: '‡', category: "Punctuation & Quotes", aliases: "double dagger footnote" },
    PrioritySpec { ch: '‽', category: "Punctuation & Quotes", aliases: "interrobang question exclamation" },
    PrioritySpec { ch: '¿', category: "Punctuation & Quotes", aliases: "inverted question spanish" },
    PrioritySpec { ch: '¡', category: "Punctuation & Quotes", aliases: "inverted exclamation spanish" },
    // Currency
    PrioritySpec { ch: '$', category: "Currency", aliases: "dollar usd currency money" },
    PrioritySpec { ch: '€', category: "Currency", aliases: "euro eur currency money" },
    PrioritySpec { ch: '£', category: "Currency", aliases: "pound gbp sterling currency money" },
    PrioritySpec { ch: '¥', category: "Currency", aliases: "yen yuan jpy cny currency money" },
    PrioritySpec { ch: '¢', category: "Currency", aliases: "cent currency money" },
    PrioritySpec { ch: '₹', category: "Currency", aliases: "rupee inr currency money" },
    PrioritySpec { ch: '₿', category: "Currency", aliases: "bitcoin btc crypto currency" },
    // Technical & Keyboard
    PrioritySpec { ch: '©', category: "Technical & Keyboard", aliases: "copyright legal" },
    PrioritySpec { ch: '®', category: "Technical & Keyboard", aliases: "registered trademark legal" },
    PrioritySpec { ch: '™', category: "Technical & Keyboard", aliases: "trademark tm legal" },
    PrioritySpec { ch: '℠', category: "Technical & Keyboard", aliases: "service mark sm legal" },
    PrioritySpec { ch: '№', category: "Technical & Keyboard", aliases: "numero number sign" },
    PrioritySpec { ch: '⌘', category: "Technical & Keyboard", aliases: "command cmd mac keyboard" },
    PrioritySpec { ch: '⌥', category: "Technical & Keyboard", aliases: "option alt mac keyboard" },
    PrioritySpec { ch: '⇧', category: "Technical & Keyboard", aliases: "shift key keyboard" },
    PrioritySpec { ch: '⌃', category: "Technical & Keyboard", aliases: "control ctrl key keyboard" },
    PrioritySpec { ch: '⏎', category: "Technical & Keyboard", aliases: "return enter key keyboard" },
    PrioritySpec { ch: '⌫', category: "Technical & Keyboard", aliases: "backspace delete key keyboard" },
    PrioritySpec { ch: '⇥', category: "Technical & Keyboard", aliases: "tab key keyboard" },
    PrioritySpec { ch: '⎋', category: "Technical & Keyboard", aliases: "escape esc key keyboard" },
    PrioritySpec { ch: '␣', category: "Technical & Keyboard", aliases: "space bar key keyboard" },
];

const GENERAL_BLOCKS: &[BlockSpec] = &[
    // Dashes & Horizontal/Vertical bars only (cleanly separated from quotes)
    BlockSpec { start: 0x2010, end: 0x2017, category: "Dashes & Lines", extra_keywords: "dash hyphen line underline" },
    // Quotes, bullets, daggers, ellipses, supplemental punctuation
    BlockSpec { start: 0x2018, end: 0x2027, category: "Punctuation & Quotes", extra_keywords: "quote bullet dagger punctuation" },
    BlockSpec { start: 0x2030, end: 0x205E, category: "Punctuation & Quotes", extra_keywords: "punctuation quote mark" },
    BlockSpec { start: 0x2E00, end: 0x2E4F, category: "Punctuation & Quotes", extra_keywords: "supplemental punctuation dash" },
    // Dingbats (stars, checkmarks, crosses, ornaments; excluding circled numbers 2776..2793 & arrows 2794..27BF)
    BlockSpec { start: 0x2700, end: 0x2775, category: "Stars & Marks", extra_keywords: "dingbat star check cross mark" },
    BlockSpec { start: 0x2600, end: 0x26FF, category: "Stars & Marks", extra_keywords: "misc symbol weather music chess" },
    // Shapes & Block Elements
    BlockSpec { start: 0x25A0, end: 0x25FF, category: "Shapes & Blocks", extra_keywords: "shape geometry square rectangle circle triangle diamond" },
    BlockSpec { start: 0x2580, end: 0x259F, category: "Shapes & Blocks", extra_keywords: "block shade bar progress" },
    // Box Drawing
    BlockSpec { start: 0x2500, end: 0x257F, category: "Box Drawing", extra_keywords: "box line border corner table frame" },
    // Currency Symbols
    BlockSpec { start: 0x20A0, end: 0x20CF, category: "Currency", extra_keywords: "currency money sign" },
    // Technical & Keyboard
    BlockSpec { start: 0x2300, end: 0x23FF, category: "Technical & Keyboard", extra_keywords: "technical keyboard symbol control" },
    BlockSpec { start: 0x2400, end: 0x2426, category: "Technical & Keyboard", extra_keywords: "control picture ascii key" },
    // Enclosed & Circled (including Dingbat negative circled digits ❶–❿)
    BlockSpec { start: 0x2460, end: 0x24FF, category: "Enclosed & Circled", extra_keywords: "circled enclosed number letter" },
    BlockSpec { start: 0x2776, end: 0x2793, category: "Enclosed & Circled", extra_keywords: "circled number dingbat" },
];

const MATH_PRIORITY: &[PrioritySpec] = &[
    // Operators
    PrioritySpec { ch: '±', category: "Operators", aliases: "plus minus pm" },
    PrioritySpec { ch: '∓', category: "Operators", aliases: "minus plus mp" },
    PrioritySpec { ch: '−', category: "Operators", aliases: "minus subtract" },
    PrioritySpec { ch: '×', category: "Operators", aliases: "times multiply cross" },
    PrioritySpec { ch: '÷', category: "Operators", aliases: "divide obelus" },
    PrioritySpec { ch: '·', category: "Operators", aliases: "middle dot product multiply" },
    PrioritySpec { ch: '⋅', category: "Operators", aliases: "dot operator product" },
    PrioritySpec { ch: '∘', category: "Operators", aliases: "compose composition ring" },
    PrioritySpec { ch: '⊕', category: "Operators", aliases: "oplus direct sum xor" },
    PrioritySpec { ch: '⊗', category: "Operators", aliases: "otimes tensor product" },
    PrioritySpec { ch: '⊙', category: "Operators", aliases: "odot hadamard product" },
    PrioritySpec { ch: '√', category: "Operators", aliases: "sqrt square root radical" },
    PrioritySpec { ch: '∛', category: "Operators", aliases: "cbrt cube root" },
    PrioritySpec { ch: '∜', category: "Operators", aliases: "fourth root" },
    PrioritySpec { ch: '∞', category: "Operators", aliases: "infinity inf endless" },
    PrioritySpec { ch: '°', category: "Operators", aliases: "degree angle celsius fahrenheit" },
    PrioritySpec { ch: '‰', category: "Operators", aliases: "permille thousand" },
    PrioritySpec { ch: '‱', category: "Operators", aliases: "basis point permyriad" },
    PrioritySpec { ch: '′', category: "Operators", aliases: "prime derivative feet minutes" },
    PrioritySpec { ch: '″', category: "Operators", aliases: "double prime inches seconds" },
    PrioritySpec { ch: '‖', category: "Operators", aliases: "norm parallel double bar" },
    // Relations
    PrioritySpec { ch: '≠', category: "Relations", aliases: "not equal neq !=" },
    PrioritySpec { ch: '≈', category: "Relations", aliases: "approx approximately roughly" },
    PrioritySpec { ch: '≃', category: "Relations", aliases: "simeq asymptotically equal" },
    PrioritySpec { ch: '≅', category: "Relations", aliases: "congruent isomorphic cong" },
    PrioritySpec { ch: '≡', category: "Relations", aliases: "identical equivalent congruent mod" },
    PrioritySpec { ch: '≢', category: "Relations", aliases: "not identical equivalent" },
    PrioritySpec { ch: '≔', category: "Relations", aliases: "defined as colon equals assignment" },
    PrioritySpec { ch: '≤', category: "Relations", aliases: "leq <= less equal" },
    PrioritySpec { ch: '≥', category: "Relations", aliases: "geq >= greater equal" },
    PrioritySpec { ch: '≪', category: "Relations", aliases: "much less than" },
    PrioritySpec { ch: '≫', category: "Relations", aliases: "much greater than" },
    PrioritySpec { ch: '∝', category: "Relations", aliases: "proportional to" },
    PrioritySpec { ch: '⊥', category: "Relations", aliases: "perpendicular orthogonal bottom" },
    PrioritySpec { ch: '∥', category: "Relations", aliases: "parallel to" },
    PrioritySpec { ch: '⊢', category: "Relations", aliases: "turnstile proves derives" },
    PrioritySpec { ch: '⊨', category: "Relations", aliases: "models entails true" },
    // Greek essentials first
    PrioritySpec { ch: 'α', category: "Greek", aliases: "alpha greek" },
    PrioritySpec { ch: 'β', category: "Greek", aliases: "beta greek" },
    PrioritySpec { ch: 'γ', category: "Greek", aliases: "gamma greek" },
    PrioritySpec { ch: 'δ', category: "Greek", aliases: "delta greek" },
    PrioritySpec { ch: 'ε', category: "Greek", aliases: "epsilon greek" },
    PrioritySpec { ch: 'θ', category: "Greek", aliases: "theta angle greek" },
    PrioritySpec { ch: 'λ', category: "Greek", aliases: "lambda wavelength greek" },
    PrioritySpec { ch: 'μ', category: "Greek", aliases: "mu micro mean greek" },
    PrioritySpec { ch: 'π', category: "Greek", aliases: "pi 3.14 circle greek" },
    PrioritySpec { ch: 'ρ', category: "Greek", aliases: "rho density greek" },
    PrioritySpec { ch: 'σ', category: "Greek", aliases: "sigma std dev greek" },
    PrioritySpec { ch: 'τ', category: "Greek", aliases: "tau torque greek" },
    PrioritySpec { ch: 'φ', category: "Greek", aliases: "phi golden ratio greek" },
    PrioritySpec { ch: 'ψ', category: "Greek", aliases: "psi wave greek" },
    PrioritySpec { ch: 'ω', category: "Greek", aliases: "omega angular greek" },
    PrioritySpec { ch: 'Δ', category: "Greek", aliases: "capital delta change difference" },
    PrioritySpec { ch: 'Σ', category: "Greek", aliases: "capital sigma sum" },
    PrioritySpec { ch: 'Π', category: "Greek", aliases: "capital pi product" },
    PrioritySpec { ch: 'Ω', category: "Greek", aliases: "capital omega ohm resistance" },
    // Calculus & Letterlike
    PrioritySpec { ch: '∂', category: "Calculus & Letterlike", aliases: "partial derivative del" },
    PrioritySpec { ch: '∇', category: "Calculus & Letterlike", aliases: "nabla gradient divergence curl del" },
    PrioritySpec { ch: '∫', category: "Calculus & Letterlike", aliases: "integral integrate calculus" },
    PrioritySpec { ch: '∬', category: "Calculus & Letterlike", aliases: "double integral surface" },
    PrioritySpec { ch: '∭', category: "Calculus & Letterlike", aliases: "triple integral volume" },
    PrioritySpec { ch: '∮', category: "Calculus & Letterlike", aliases: "contour closed integral" },
    PrioritySpec { ch: '∑', category: "Calculus & Letterlike", aliases: "sum summation sigma series" },
    PrioritySpec { ch: '∏', category: "Calculus & Letterlike", aliases: "product pi series" },
    PrioritySpec { ch: 'ℏ', category: "Calculus & Letterlike", aliases: "hbar planck quantum" },
    PrioritySpec { ch: 'ℓ', category: "Calculus & Letterlike", aliases: "ell length liters" },
    PrioritySpec { ch: 'ℜ', category: "Calculus & Letterlike", aliases: "real part complex Re" },
    PrioritySpec { ch: 'ℑ', category: "Calculus & Letterlike", aliases: "imaginary part complex Im" },
    PrioritySpec { ch: 'ℵ', category: "Calculus & Letterlike", aliases: "aleph null infinity cardinality" },
    // Logic & Sets
    PrioritySpec { ch: '∈', category: "Logic & Sets", aliases: "in element member set" },
    PrioritySpec { ch: '∉', category: "Logic & Sets", aliases: "not in element set" },
    PrioritySpec { ch: '∅', category: "Logic & Sets", aliases: "empty null set" },
    PrioritySpec { ch: '⊂', category: "Logic & Sets", aliases: "subset set" },
    PrioritySpec { ch: '⊃', category: "Logic & Sets", aliases: "superset set" },
    PrioritySpec { ch: '⊆', category: "Logic & Sets", aliases: "subset equal set" },
    PrioritySpec { ch: '⊇', category: "Logic & Sets", aliases: "superset equal set" },
    PrioritySpec { ch: '∪', category: "Logic & Sets", aliases: "union cup set" },
    PrioritySpec { ch: '∩', category: "Logic & Sets", aliases: "intersection cap set" },
    PrioritySpec { ch: '∖', category: "Logic & Sets", aliases: "set minus difference" },
    PrioritySpec { ch: '∀', category: "Logic & Sets", aliases: "for all universal quantifier" },
    PrioritySpec { ch: '∃', category: "Logic & Sets", aliases: "there exists existential quantifier" },
    PrioritySpec { ch: '∄', category: "Logic & Sets", aliases: "does not exist" },
    PrioritySpec { ch: '¬', category: "Logic & Sets", aliases: "not negation logic" },
    PrioritySpec { ch: '∧', category: "Logic & Sets", aliases: "and conjunction logic" },
    PrioritySpec { ch: '∨', category: "Logic & Sets", aliases: "or disjunction logic" },
    PrioritySpec { ch: '∴', category: "Logic & Sets", aliases: "therefore proof" },
    PrioritySpec { ch: '∵', category: "Logic & Sets", aliases: "because since proof" },
    PrioritySpec { ch: '∎', category: "Logic & Sets", aliases: "qed tombstone end proof" },
    PrioritySpec { ch: 'ℕ', category: "Logic & Sets", aliases: "natural numbers N set" },
    PrioritySpec { ch: 'ℤ', category: "Logic & Sets", aliases: "integers Z set" },
    PrioritySpec { ch: 'ℚ', category: "Logic & Sets", aliases: "rational numbers Q set" },
    PrioritySpec { ch: 'ℝ', category: "Logic & Sets", aliases: "real numbers R set" },
    PrioritySpec { ch: 'ℂ', category: "Logic & Sets", aliases: "complex numbers C set" },
    PrioritySpec { ch: '𝔼', category: "Logic & Sets", aliases: "expected value expectation E" },
    // Geometry & Brackets
    PrioritySpec { ch: '∠', category: "Geometry & Brackets", aliases: "angle geometry" },
    PrioritySpec { ch: '∟', category: "Geometry & Brackets", aliases: "right angle 90" },
    PrioritySpec { ch: '⟨', category: "Geometry & Brackets", aliases: "langle bra inner product" },
    PrioritySpec { ch: '⟩', category: "Geometry & Brackets", aliases: "rangle ket inner product" },
    PrioritySpec { ch: '⌊', category: "Geometry & Brackets", aliases: "lfloor floor" },
    PrioritySpec { ch: '⌋', category: "Geometry & Brackets", aliases: "rfloor floor" },
    PrioritySpec { ch: '⌈', category: "Geometry & Brackets", aliases: "lceil ceil ceiling" },
    PrioritySpec { ch: '⌉', category: "Geometry & Brackets", aliases: "rceil ceil ceiling" },
    PrioritySpec { ch: '⟦', category: "Geometry & Brackets", aliases: "double bracket semantic" },
    PrioritySpec { ch: '⟧', category: "Geometry & Brackets", aliases: "double bracket semantic" },
    // Arrows
    PrioritySpec { ch: '→', category: "Arrows", aliases: "right arrow to maps" },
    PrioritySpec { ch: '←', category: "Arrows", aliases: "left arrow from" },
    PrioritySpec { ch: '↑', category: "Arrows", aliases: "up arrow" },
    PrioritySpec { ch: '↓', category: "Arrows", aliases: "down arrow" },
    PrioritySpec { ch: '↔', category: "Arrows", aliases: "left right arrow bidirectional" },
    PrioritySpec { ch: '⇒', category: "Arrows", aliases: "implies right double arrow" },
    PrioritySpec { ch: '⇐', category: "Arrows", aliases: "implied by left double arrow" },
    PrioritySpec { ch: '⇔', category: "Arrows", aliases: "iff if and only if equivalent" },
    PrioritySpec { ch: '↦', category: "Arrows", aliases: "maps to function arrow" },
    PrioritySpec { ch: '⇌', category: "Arrows", aliases: "equilibrium harpoons chemistry" },
    PrioritySpec { ch: '➜', category: "Arrows", aliases: "heavy right arrow" },
    // Scripts & Fractions
    PrioritySpec { ch: '²', category: "Scripts & Fractions", aliases: "squared power 2 superscript" },
    PrioritySpec { ch: '³', category: "Scripts & Fractions", aliases: "cubed power 3 superscript" },
    PrioritySpec { ch: '¹', category: "Scripts & Fractions", aliases: "power 1 superscript" },
    PrioritySpec { ch: '⁰', category: "Scripts & Fractions", aliases: "power 0 superscript" },
    PrioritySpec { ch: '½', category: "Scripts & Fractions", aliases: "1/2 half fraction" },
    PrioritySpec { ch: '¼', category: "Scripts & Fractions", aliases: "1/4 quarter fraction" },
    PrioritySpec { ch: '¾', category: "Scripts & Fractions", aliases: "3/4 three quarters fraction" },
    PrioritySpec { ch: '⁄', category: "Scripts & Fractions", aliases: "fraction slash" },
];

const MATH_BLOCKS: &[BlockSpec] = &[
    // Greek & Coptic (uppercase, lowercase, and math variants)
    BlockSpec { start: 0x0391, end: 0x03C9, category: "Greek", extra_keywords: "greek letter" },
    BlockSpec { start: 0x03D0, end: 0x03D6, category: "Greek", extra_keywords: "greek variant symbol" },
    BlockSpec { start: 0x03F0, end: 0x03F5, category: "Greek", extra_keywords: "greek variant symbol" },
    // Mathematical Operators (split semantically)
    BlockSpec { start: 0x2200, end: 0x220F, category: "Logic & Sets", extra_keywords: "logic set quantifier" },
    BlockSpec { start: 0x2210, end: 0x2226, category: "Operators", extra_keywords: "math operator arithmetic" },
    BlockSpec { start: 0x2227, end: 0x2233, category: "Calculus & Letterlike", extra_keywords: "integral calculus logic" },
    BlockSpec { start: 0x2234, end: 0x228B, category: "Relations", extra_keywords: "relation compare equal subset" },
    BlockSpec { start: 0x228C, end: 0x22FF, category: "Operators", extra_keywords: "math operator set logic" },
    // Letterlike math/science symbols (excluding commercial marks ™ ℠ № ℡ which belong in Symbols)
    BlockSpec { start: 0x2100, end: 0x214F, category: "Calculus & Letterlike", extra_keywords: "letterlike math constant" },
    // Arrows + Dingbat Arrows + Supplemental Arrows-A & B
    BlockSpec { start: 0x2190, end: 0x21FF, category: "Arrows", extra_keywords: "arrow direction" },
    BlockSpec { start: 0x2794, end: 0x27BE, category: "Arrows", extra_keywords: "arrow dingbat pointer" },
    BlockSpec { start: 0x27F0, end: 0x27FF, category: "Arrows", extra_keywords: "long arrow" },
    BlockSpec { start: 0x2900, end: 0x297F, category: "Arrows", extra_keywords: "supplemental arrow" },
    // Miscellaneous Mathematical Symbols-A & B (brackets, angles, geometry)
    BlockSpec { start: 0x27C0, end: 0x27EF, category: "Geometry & Brackets", extra_keywords: "math bracket geometry" },
    BlockSpec { start: 0x2980, end: 0x29FF, category: "Geometry & Brackets", extra_keywords: "math bracket delimiter geometry" },
    // Supplemental Mathematical Operators
    BlockSpec { start: 0x2A00, end: 0x2AFF, category: "Operators", extra_keywords: "supplemental math operator" },
    // Superscripts, Subscripts & Fractions
    BlockSpec { start: 0x2070, end: 0x209F, category: "Scripts & Fractions", extra_keywords: "superscript subscript power index" },
    BlockSpec { start: 0x2150, end: 0x218B, category: "Scripts & Fractions", extra_keywords: "fraction roman numeral" },
];

// --- CLDR Multi-Language Annotation Storage ---

pub fn cldr_dir() -> PathBuf {
    app_data_dir().join("cldr")
}

pub fn is_symbol_lang_installed(code: &str) -> bool {
    if code == "en" {
        return true;
    }
    cldr_dir().join(format!("{code}.json.gz")).exists()
}

pub fn symbol_lang_size_bytes(code: &str) -> Option<u64> {
    if code == "en" {
        return Some(CLDR_EN_GZ.len() as u64);
    }
    fs::metadata(cldr_dir().join(format!("{code}.json.gz")))
        .ok()
        .map(|m| m.len())
}

pub fn list_installed_symbol_langs() -> Vec<String> {
    let mut out = vec!["en".to_string()];
    if let Ok(entries) = fs::read_dir(cldr_dir()) {
        let mut extras: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json.gz").map(str::to_string)
            })
            .filter(|c| c != "en")
            .collect();
        extras.sort();
        out.extend(extras);
    }
    out
}

fn strip_variation_selectors(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\u{FE0F}' && c != '\u{FE0E}')
        .collect()
}

fn load_gz_map(bytes: &[u8], out: &mut HashMap<String, Vec<String>>) {
    let mut dec = GzDecoder::new(bytes);
    let mut json_str = String::new();
    if dec.read_to_string(&mut json_str).is_err() {
        return;
    }
    let Ok(parsed) = serde_json::from_str::<HashMap<String, Vec<String>>>(&json_str) else {
        return;
    };
    for (glyph, kws) in parsed {
        let key = strip_variation_selectors(&glyph);
        let entry = out.entry(key).or_default();
        for kw in kws {
            let trimmed = kw.trim();
            if !trimmed.is_empty() && !entry.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
                entry.push(trimmed.to_string());
            }
        }
    }
}

fn build_cldr_index() -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::with_capacity(4096);
    load_gz_map(CLDR_EN_GZ, &mut map);

    if let Ok(entries) = fs::read_dir(cldr_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".json.gz"))
                .unwrap_or(false)
            {
                if let Ok(bytes) = fs::read(&path) {
                    load_gz_map(&bytes, &mut map);
                }
            }
        }
    }
    map
}

fn cldr_index() -> &'static RwLock<HashMap<String, Vec<String>>> {
    static INDEX: OnceLock<RwLock<HashMap<String, Vec<String>>>> = OnceLock::new();
    INDEX.get_or_init(|| RwLock::new(build_cldr_index()))
}

/// Reloads the in-memory CLDR multi-language keyword index after downloading or deleting a pack.
pub fn reload_cldr_annotations() {
    let fresh = build_cldr_index();
    if let Ok(mut guard) = cldr_index().write() {
        *guard = fresh;
    }
}

/// Downloads an official Unicode CLDR language pack (`annotations.json`, `annotationsDerived.json`,
/// and `territories.json`) for multi-language emoji & symbol search and caches it compressed on disk.
pub fn download_symbol_language(code: &str) -> Result<PathBuf> {
    let code = code.trim();
    if code.is_empty()
        || code == "en"
        || !code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(CoreError::InvalidInput(format!(
            "Invalid symbol language code: {code}"
        )));
    }

    let dir = cldr_dir();
    fs::create_dir_all(&dir)?;

    let mut merged: HashMap<String, Vec<String>> = HashMap::new();
    let skin_tones: [char; 5] = ['\u{1F3FB}', '\u{1F3FC}', '\u{1F3FD}', '\u{1F3FE}', '\u{1F3FF}'];

    let fetch_json = |url: &str| -> Result<serde_json::Value> {
        let resp = ureq::get(url)
            .timeout(std::time::Duration::from_secs(30))
            .call()
            .map_err(|e| CoreError::InvalidInput(format!("Download failed ({url}): {e}")))?;
        let text = resp
            .into_string()
            .map_err(|e| CoreError::InvalidInput(format!("Read failed: {e}")))?;
        serde_json::from_str(&text)
            .map_err(|e| CoreError::InvalidInput(format!("Invalid CLDR JSON: {e}")))
    };

    // 1. Primary CLDR annotations (required)
    let ann_url = format!("{CLDR_JSON_BASE}/cldr-annotations-full/annotations/{code}/annotations.json");
    let ann_val = fetch_json(&ann_url)?;
    if let Some(obj) = ann_val
        .get("annotations")
        .and_then(|a| a.get("annotations"))
        .and_then(|a| a.as_object())
    {
        for (glyph, v) in obj {
            let entry = merged.entry(glyph.clone()).or_default();
            for field in ["tts", "default"] {
                if let Some(arr) = v.get(field).and_then(|x| x.as_array()) {
                    for item in arr.iter().filter_map(|x| x.as_str()) {
                        let s = item.trim();
                        if !s.is_empty() && !entry.iter().any(|e| e == s) {
                            entry.push(s.to_string());
                        }
                    }
                }
            }
        }
    }

    // 2. Derived CLDR annotations (flags, keycaps, etc.; best-effort, skip skin tones to keep tiny)
    let drv_url = format!(
        "{CLDR_JSON_BASE}/cldr-annotations-derived-full/annotationsDerived/{code}/annotations.json"
    );
    if let Ok(drv_val) = fetch_json(&drv_url) {
        if let Some(obj) = drv_val
            .get("annotationsDerived")
            .and_then(|a| a.get("annotations"))
            .and_then(|a| a.as_object())
        {
            for (glyph, v) in obj {
                if glyph.chars().any(|c| skin_tones.contains(&c)) {
                    continue;
                }
                let entry = merged.entry(glyph.clone()).or_default();
                for field in ["tts", "default"] {
                    if let Some(arr) = v.get(field).and_then(|x| x.as_array()) {
                        for item in arr.iter().filter_map(|x| x.as_str()) {
                            let s = item.trim();
                            if !s.is_empty() && !entry.iter().any(|e| e == s) {
                                entry.push(s.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. Localized country/territory names for flag emojis (best-effort)
    let terr_url = format!("{CLDR_JSON_BASE}/cldr-localenames-full/main/{code}/territories.json");
    if let Ok(terr_val) = fetch_json(&terr_url) {
        if let Some(obj) = terr_val
            .get("main")
            .and_then(|m| m.get(code))
            .and_then(|m| m.get("localeDisplayNames"))
            .and_then(|m| m.get("territories"))
            .and_then(|m| m.as_object())
        {
            for (tcode, tname) in obj {
                let Some(name) = tname.as_str() else {
                    continue;
                };
                let base = tcode.split("-alt-").next().unwrap_or(tcode);
                if base.len() == 2 && base.chars().all(|c| c.is_ascii_uppercase()) {
                    let flag: String = base
                        .bytes()
                        .filter_map(|b| char::from_u32(0x1F1E6 + (b - b'A') as u32))
                        .collect();
                    let entry = merged.entry(flag).or_default();
                    if !entry.iter().any(|e| e == name) {
                        entry.push(name.to_string());
                    }
                }
            }
        }
    }

    if merged.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "No CLDR annotations found for language '{code}'"
        )));
    }

    let raw = serde_json::to_vec(&merged)
        .map_err(|e| CoreError::InvalidInput(format!("Serialize failed: {e}")))?;
    let dest = dir.join(format!("{code}.json.gz"));
    let tmp = dir.join(format!(".{code}.json.gz.tmp.{}", Uuid::new_v4()));

    let mut enc = GzEncoder::new(File::create(&tmp)?, Compression::best());
    enc.write_all(&raw)?;
    enc.finish()?;

    fs::rename(&tmp, &dest)?;
    reload_cldr_annotations();
    tracing::info!(
        "Installed CLDR symbol language pack '{code}' ({} glyphs) at {}",
        merged.len(),
        dest.display()
    );
    Ok(dest)
}

/// Deletes a user-downloaded CLDR symbol language pack from disk and updates the search index.
pub fn remove_symbol_language(code: &str) -> Result<()> {
    if code == "en" {
        return Err(CoreError::InvalidInput(
            "Built-in English language pack cannot be deleted".into(),
        ));
    }
    let path = cldr_dir().join(format!("{code}.json.gz"));
    if path.exists() {
        fs::remove_file(&path)?;
        tracing::info!("Removed CLDR symbol language pack '{code}'");
    }
    reload_cldr_annotations();
    Ok(())
}

// --- Unicode Catalog Builders ---

fn is_printable_symbol(ch: char) -> bool {
    if ch.is_control() || ch.is_whitespace() {
        return false;
    }
    let cp = ch as u32;
    // Skip invisible format, bidi, zero-width, and non-math commercial marks handled elsewhere
    if (0x200B..=0x200F).contains(&cp)
        || (0x2028..=0x202F).contains(&cp)
        || (0x2060..=0x206F).contains(&cp)
    {
        return false;
    }
    unicode_names2::name(ch).is_some()
}

fn is_commercial_letterlike(ch: char) -> bool {
    matches!(ch, '™' | '℠' | '№' | '℡' | '℻' | '℁' | '℀' | '℅' | '℆' | '℞' | '℟' | '℣' | '℗')
}

fn title_case_unicode_name(raw: &str) -> String {
    raw.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut out = String::with_capacity(word.len());
                    out.push(first);
                    for c in chars {
                        out.push(c.to_ascii_lowercase());
                    }
                    out
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_entry(ch: char, category: &str, extra_keywords: &str) -> Option<SymbolEntry> {
    if !is_printable_symbol(ch) {
        return None;
    }
    let raw_name = unicode_names2::name(ch)?.to_string();
    let name = title_case_unicode_name(&raw_name);
    let codepoint = format!("U+{:04X}", ch as u32);
    let keywords = if extra_keywords.is_empty() {
        format!(
            "{} {}",
            raw_name.to_ascii_lowercase(),
            codepoint.to_ascii_lowercase()
        )
    } else {
        format!(
            "{} {} {}",
            extra_keywords,
            raw_name.to_ascii_lowercase(),
            codepoint.to_ascii_lowercase()
        )
    };
    Some(SymbolEntry {
        glyph: ch.to_string(),
        name,
        category: category.to_string(),
        keywords,
        codepoint,
        is_emoji: false,
    })
}

fn build_catalog(
    priorities: &[PrioritySpec],
    blocks: &[BlockSpec],
    skip_commercial_letterlike: bool,
) -> Vec<SymbolEntry> {
    let mut seen: HashSet<char> = HashSet::new();
    let mut entries = Vec::with_capacity(1200);

    for p in priorities {
        if seen.insert(p.ch) {
            if let Some(entry) = build_entry(p.ch, p.category, p.aliases) {
                entries.push(entry);
            }
        }
    }

    for b in blocks {
        for cp in b.start..=b.end {
            let Some(ch) = char::from_u32(cp) else {
                continue;
            };
            if skip_commercial_letterlike && is_commercial_letterlike(ch) {
                continue;
            }
            if seen.insert(ch) {
                if let Some(entry) = build_entry(ch, b.category, b.extra_keywords) {
                    entries.push(entry);
                }
            }
        }
    }

    entries
}

fn general_symbols_catalog() -> &'static [SymbolEntry] {
    static CATALOG: OnceLock<Vec<SymbolEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| build_catalog(GENERAL_PRIORITY, GENERAL_BLOCKS, false))
}

fn math_symbols_catalog() -> &'static [SymbolEntry] {
    static CATALOG: OnceLock<Vec<SymbolEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| build_catalog(MATH_PRIORITY, MATH_BLOCKS, true))
}

fn emoji_group_name(g: emojis::Group) -> &'static str {
    match g {
        emojis::Group::SmileysAndEmotion => "Smileys & Emotion",
        emojis::Group::PeopleAndBody => "People & Body",
        emojis::Group::AnimalsAndNature => "Animals & Nature",
        emojis::Group::FoodAndDrink => "Food & Drink",
        emojis::Group::TravelAndPlaces => "Travel & Places",
        emojis::Group::Activities => "Activities",
        emojis::Group::Objects => "Objects",
        emojis::Group::Symbols => "Symbols",
        emojis::Group::Flags => "Flags",
    }
}

fn emoji_catalog() -> &'static [SymbolEntry] {
    static CATALOG: OnceLock<Vec<SymbolEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        emojis::iter()
            .map(|e| {
                let codepoint = e
                    .as_str()
                    .chars()
                    .next()
                    .map(|c| format!("U+{:04X}", c as u32))
                    .unwrap_or_default();
                SymbolEntry {
                    glyph: e.as_str().to_string(),
                    name: e.name().to_string(),
                    category: emoji_group_name(e.group()).to_string(),
                    keywords: e.shortcode().unwrap_or("").to_string(),
                    codepoint,
                    is_emoji: true,
                }
            })
            .collect()
    })
}

fn glyph_lookup_map() -> &'static HashMap<String, SymbolEntry> {
    static MAP: OnceLock<HashMap<String, SymbolEntry>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for entry in general_symbols_catalog()
            .iter()
            .chain(math_symbols_catalog().iter())
        {
            map.entry(entry.glyph.clone())
                .or_insert_with(|| entry.clone());
        }
        map
    })
}

// --- Ranked Fuzzy Search Engine (CLDR + nucleo-matcher) ---

fn score_entry(
    entry: &SymbolEntry,
    cldr_kws: Option<&Vec<String>>,
    raw_q: &str,
    q_lc: &str,
    tokens: &[&str],
    pattern: &Pattern,
    matcher: &mut Matcher,
    buf: &mut Vec<char>,
) -> Option<u32> {
    if entry.glyph == raw_q {
        return Some(200_000);
    }

    let name_lc = entry.name.to_lowercase();
    let kw_lc = entry.keywords.to_lowercase();
    let cp_lc = entry.codepoint.to_lowercase();

    // Tier 1: Exact match on name, shortcode, codepoint, or any CLDR keyword/synonym
    if name_lc == q_lc || (!kw_lc.is_empty() && kw_lc == q_lc) || cp_lc == q_lc {
        return Some(150_000);
    }
    if let Some(cldr) = cldr_kws {
        for kw in cldr {
            if kw.to_lowercase() == q_lc {
                return Some(140_000);
            }
        }
    }

    // Build combined searchable text (name + local keywords + CLDR multi-language keywords)
    let mut combined = String::with_capacity(
        name_lc.len() + kw_lc.len() + cp_lc.len() + 64,
    );
    combined.push_str(&name_lc);
    if !kw_lc.is_empty() {
        combined.push(' ');
        combined.push_str(&kw_lc);
    }
    if !cp_lc.is_empty() {
        combined.push(' ');
        combined.push_str(&cp_lc);
    }
    if let Some(cldr) = cldr_kws {
        for kw in cldr {
            combined.push(' ');
            combined.push_str(&kw.to_lowercase());
        }
    }

    // Tier 2: Every query token matches as a word prefix (e.g. "amer" -> "america", "em d" -> "em dash")
    let all_word_prefix = tokens.iter().all(|tok| {
        combined
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.starts_with(tok))
    });
    if all_word_prefix {
        // Bonus if name itself starts with the query
        let bonus = if name_lc.starts_with(q_lc) { 10_000 } else { 0 };
        return Some(80_000 + bonus);
    }

    // Tier 3: Every query token is a substring
    if tokens.iter().all(|tok| combined.contains(tok)) {
        let bonus = if name_lc.contains(q_lc) { 5_000 } else { 0 };
        return Some(50_000 + bonus);
    }

    // Tier 4: Fuzzy match via nucleo-matcher (typo tolerance for queries >= 3 chars)
    if q_lc.chars().count() >= 3 {
        buf.clear();
        let hay = Utf32Str::new(&combined, buf);
        if let Some(fuzzy) = pattern.score(hay, matcher) {
            // Require a strong fuzzy match so unrelated glyphs don't clutter results
            if fuzzy >= 45 {
                return Some(fuzzy.min(29_999));
            }
        }
    }

    None
}

fn search_catalog_ranked(
    catalog: &[SymbolEntry],
    query: &str,
    category: &str,
    limit: usize,
) -> Vec<SymbolEntry> {
    let raw_q = query.trim();
    if raw_q.is_empty() {
        return catalog
            .iter()
            .filter(|e| category == "All" || e.category == category)
            .take(limit)
            .cloned()
            .collect();
    }

    let q_lc = raw_q.to_lowercase();
    let tokens: Vec<&str> = q_lc.split_whitespace().collect();
    let pattern = Pattern::parse(&q_lc, CaseMatching::Ignore, Normalization::Smart);
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buf: Vec<char> = Vec::with_capacity(128);

    let cldr_guard = cldr_index().read().ok();
    let mut scored: Vec<(u32, usize, &SymbolEntry)> = Vec::new();

    for (idx, entry) in catalog.iter().enumerate() {
        if category != "All" && entry.category != category {
            continue;
        }
        let cldr_kws = cldr_guard.as_ref().and_then(|map| {
            map.get(&entry.glyph)
                .or_else(|| map.get(&strip_variation_selectors(&entry.glyph)))
        });
        if let Some(score) = score_entry(
            entry,
            cldr_kws,
            raw_q,
            &q_lc,
            &tokens,
            &pattern,
            &mut matcher,
            &mut buf,
        ) {
            scored.push((score, idx, entry));
        }
    }

    // Sort highest score first; preserve curated order on ties
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, e)| e.clone())
        .collect()
}

pub fn search_emojis(query: &str, category: &str, limit: usize) -> Vec<SymbolEntry> {
    search_catalog_ranked(emoji_catalog(), query, category, limit)
}

pub fn search_general_symbols(query: &str, category: &str) -> Vec<SymbolEntry> {
    search_catalog_ranked(general_symbols_catalog(), query, category, usize::MAX)
}

pub fn search_math_symbols(query: &str, category: &str) -> Vec<SymbolEntry> {
    search_catalog_ranked(math_symbols_catalog(), query, category, usize::MAX)
}

/// Searches across General Symbols, Math Symbols, and Emojis with unified relevance ranking.
pub fn search_all_symbols(query: &str, limit: usize) -> Vec<SymbolEntry> {
    let raw_q = query.trim();
    if raw_q.is_empty() {
        return Vec::new();
    }
    let q_lc = raw_q.to_lowercase();
    let tokens: Vec<&str> = q_lc.split_whitespace().collect();
    let pattern = Pattern::parse(&q_lc, CaseMatching::Ignore, Normalization::Smart);
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buf: Vec<char> = Vec::with_capacity(128);

    let cldr_guard = cldr_index().read().ok();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut scored: Vec<(u32, usize, &SymbolEntry)> = Vec::new();

    for (idx, entry) in general_symbols_catalog()
        .iter()
        .chain(math_symbols_catalog().iter())
        .chain(emoji_catalog().iter())
        .enumerate()
    {
        if !seen.insert(entry.glyph.as_str()) {
            continue;
        }
        let cldr_kws = cldr_guard.as_ref().and_then(|map| {
            map.get(&entry.glyph)
                .or_else(|| map.get(&strip_variation_selectors(&entry.glyph)))
        });
        if let Some(score) = score_entry(
            entry,
            cldr_kws,
            raw_q,
            &q_lc,
            &tokens,
            &pattern,
            &mut matcher,
            &mut buf,
        ) {
            scored.push((score, idx, entry));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, e)| e.clone())
        .collect()
}

/// Looks up the full metadata (name, category, Unicode codepoint) for any glyph (used by Recent tab).
pub fn lookup_symbol_entry(glyph: &str, kind: &str) -> SymbolEntry {
    if let Some(entry) = glyph_lookup_map().get(glyph) {
        return entry.clone();
    }
    if let Some(e) = emojis::get(glyph) {
        let codepoint = glyph
            .chars()
            .next()
            .map(|c| format!("U+{:04X}", c as u32))
            .unwrap_or_default();
        return SymbolEntry {
            glyph: glyph.to_string(),
            name: e.name().to_string(),
            category: emoji_group_name(e.group()).to_string(),
            keywords: e.shortcode().unwrap_or("").to_string(),
            codepoint,
            is_emoji: true,
        };
    }
    let ch = glyph.chars().next();
    let codepoint = ch
        .map(|c| format!("U+{:04X}", c as u32))
        .unwrap_or_default();
    let name = ch
        .and_then(unicode_names2::name)
        .map(|n| title_case_unicode_name(&n.to_string()))
        .unwrap_or_else(|| {
            if kind == "emoji" {
                "Recent Emoji".into()
            } else {
                "Recent Symbol".into()
            }
        });
    SymbolEntry {
        glyph: glyph.to_string(),
        name,
        category: "Recent".to_string(),
        keywords: String::new(),
        codepoint,
        is_emoji: kind == "emoji",
    }
}

use std::path::Path;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};

use crate::models::{ClipboardItem, ClipboardItemType};

/// Smartly classifies a plain-text clipboard payload into `Link`, `Color`, `File`, or `Text`.
pub fn classify_text(raw: &str) -> ClipboardItemType {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\n') {
        // Multi-line text could still be a list of file:// URIs
        if !trimmed.is_empty() && trimmed.lines().all(|l| l.trim().starts_with("file://")) {
            return ClipboardItemType::File;
        }
        return ClipboardItemType::Text;
    }

    if parse_color_rgb(trimmed).is_some() {
        return ClipboardItemType::Color;
    }

    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && url::Url::parse(trimmed).is_ok()
    {
        return ClipboardItemType::Link;
    }

    if trimmed.starts_with("file://")
        || (trimmed.starts_with('/') && trimmed.len() > 1 && Path::new(trimmed).exists())
    {
        return ClipboardItemType::File;
    }

    ClipboardItemType::Text
}

/// Extracts a concise host/domain label from a URL string.
pub fn extract_url_domain(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    parsed.host_str().map(|h| h.trim_start_matches("www.").to_string())
}

/// Parses `#RGB`, `#RRGGBB`, `#RRGGBBAA`, `rgb(r, g, b)`, `rgba(r, g, b, a)`, or `hsl(h, s%, l%)`
/// into an `(r, g, b)` triple.
pub fn parse_color_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let s = raw.trim();

    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                Some((r, g, b))
            }
            6 | 8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some((r, g, b))
            }
            _ => None,
        };
    }

    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let r = parts[0].parse::<u8>().ok()?;
            let g = parts[1].parse::<u8>().ok()?;
            let b = parts[2].parse::<u8>().ok()?;
            return Some((r, g, b));
        }
    }

    if let Some(inner) = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let h = parts[0].trim_end_matches("deg").parse::<f32>().ok()?;
            let sat = parts[1].trim_end_matches('%').parse::<f32>().ok()? / 100.0;
            let light = parts[2].trim_end_matches('%').parse::<f32>().ok()? / 100.0;
            if (0.0..=360.0).contains(&h)
                && (0.0..=1.0).contains(&sat)
                && (0.0..=1.0).contains(&light)
            {
                return Some(hsl_to_rgb(h, sat, light));
            }
        }
    }

    None
}

pub fn format_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn format_rgb(r: u8, g: u8, b: u8) -> String {
    format!("rgb({r}, {g}, {b})")
}

pub fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let l = (max + min) / 2.0;
    let s = if delta == 0.0 {
        0.0
    } else {
        delta / (1.0 - (2.0 * l - 1.0).abs())
    };
    let mut h = if delta == 0.0 {
        0.0
    } else if (max - rf).abs() < f32::EPSILON {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if (max - gf).abs() < f32::EPSILON {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    (h.round() as u16 % 360, (s * 100.0).round() as u8, (l * 100.0).round() as u8)
}

pub fn format_hsl(r: u8, g: u8, b: u8) -> String {
    let (h, s, l) = rgb_to_hsl(r, g, b);
    format!("hsl({h}, {s}%, {l}%)")
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTransform {
    Uppercase,
    Lowercase,
    TitleCase,
    TrimWhitespace,
    PrettyJson,
    MinifyJson,
    UrlEncode,
    UrlDecode,
    Base64Encode,
    Base64Decode,
    StripHtml,
}

impl TextTransform {
    pub const ALL: &'static [TextTransform] = &[
        Self::Uppercase,
        Self::Lowercase,
        Self::TitleCase,
        Self::TrimWhitespace,
        Self::PrettyJson,
        Self::MinifyJson,
        Self::UrlEncode,
        Self::UrlDecode,
        Self::Base64Encode,
        Self::Base64Decode,
        Self::StripHtml,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Uppercase => "UPPERCASE",
            Self::Lowercase => "lowercase",
            Self::TitleCase => "Title Case",
            Self::TrimWhitespace => "Trim Whitespace",
            Self::PrettyJson => "Pretty JSON",
            Self::MinifyJson => "Minify JSON",
            Self::UrlEncode => "URL Encode",
            Self::UrlDecode => "URL Decode",
            Self::Base64Encode => "Base64 Encode",
            Self::Base64Decode => "Base64 Decode",
            Self::StripHtml => "Strip HTML Tags",
        }
    }
}

pub fn apply_text_transform(input: &str, transform: TextTransform) -> Result<String, String> {
    match transform {
        TextTransform::Uppercase => Ok(input.to_uppercase()),
        TextTransform::Lowercase => Ok(input.to_lowercase()),
        TextTransform::TitleCase => {
            let mut out = String::with_capacity(input.len());
            let mut capitalize_next = true;
            for ch in input.chars() {
                if ch.is_whitespace() || ch == '-' || ch == '_' {
                    capitalize_next = true;
                    out.push(ch);
                } else if capitalize_next {
                    for u in ch.to_uppercase() {
                        out.push(u);
                    }
                    capitalize_next = false;
                } else {
                    for l in ch.to_lowercase() {
                        out.push(l);
                    }
                }
            }
            Ok(out)
        }
        TextTransform::TrimWhitespace => {
            let cleaned = input
                .lines()
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            Ok(cleaned)
        }
        TextTransform::PrettyJson => {
            let v: serde_json::Value =
                serde_json::from_str(input.trim()).map_err(|e| format!("Invalid JSON: {e}"))?;
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
        }
        TextTransform::MinifyJson => {
            let v: serde_json::Value =
                serde_json::from_str(input.trim()).map_err(|e| format!("Invalid JSON: {e}"))?;
            serde_json::to_string(&v).map_err(|e| e.to_string())
        }
        TextTransform::UrlEncode => {
            Ok(utf8_percent_encode(input, NON_ALPHANUMERIC).to_string())
        }
        TextTransform::UrlDecode => percent_decode_str(input)
            .decode_utf8()
            .map(|s| s.into_owned())
            .map_err(|e| format!("Invalid UTF-8 in URL decode: {e}")),
        TextTransform::Base64Encode => Ok(B64.encode(input.as_bytes())),
        TextTransform::Base64Decode => {
            let bytes = B64
                .decode(input.trim().as_bytes())
                .map_err(|e| format!("Invalid Base64: {e}"))?;
            String::from_utf8(bytes).map_err(|e| format!("Decoded bytes are not UTF-8: {e}"))
        }
        TextTransform::StripHtml => {
            let mut out = String::with_capacity(input.len());
            let mut in_tag = false;
            for ch in input.chars() {
                match ch {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    _ if !in_tag => out.push(ch),
                    _ => {}
                }
            }
            Ok(out)
        }
    }
}

/// Fuzzy-filters and ranks clipboard items across `content`, `preview`, `source_app`, and `ocr_text`.
pub fn fuzzy_filter_items(items: Vec<ClipboardItem>, query: &str) -> Vec<ClipboardItem> {
    let q = query.trim();
    if q.is_empty() {
        return items;
    }

    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);
    let mut buf = Vec::new();

    let mut scored: Vec<(u32, bool, i64, ClipboardItem)> = items
        .into_iter()
        .filter_map(|item| {
            let mut best: Option<u32> = None;
            let haystacks = [
                Some(item.content.as_str()),
                item.preview.as_deref(),
                item.source_app.as_deref(),
                item.ocr_text.as_deref(),
            ];
            for h in haystacks.into_iter().flatten() {
                if h.is_empty() {
                    continue;
                }
                if let Some(score) = pattern.score(Utf32Str::new(h, &mut buf), &mut matcher) {
                    best = Some(best.map_or(score, |b| b.max(score)));
                }
            }
            best.map(|s| (s, item.is_pinned, item.timestamp, item))
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    scored.into_iter().map(|(_, _, _, item)| item).collect()
}

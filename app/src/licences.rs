//! The licences of what Glyph is built on, as lines for the settings.

use crate::NoticeLine;

const NOTICES: &str = include_str!("../../THIRD-PARTY.md");

/// The room for a line, in heights of its letters.
const LINE: f32 = 36.0;
/// Licences come broken at 50 to 80 characters. A line that has no room for the next word goes on in the next one.
const FULL: usize = 48;

pub fn lines() -> Vec<NoticeLine> {
    page(NOTICES)
}

/// The Markdown without its marks, each paragraph broken anew for the narrow page.
fn page(notices: &str) -> Vec<NoticeLine> {
    let mut lines = Vec::new();
    // The paragraph so far, and how long the last line of it was.
    let (mut paragraph, mut last) = (String::new(), 0);
    let mut fenced = false;
    for line in notices.lines() {
        let fence = line.starts_with("```");
        fenced ^= fence;
        let heading = line.trim_start_matches('#').strip_prefix(' ').filter(|_| !fenced && line.starts_with('#'));
        let text = if fence { String::new() } else { plain(line) };
        let words = text.trim();
        let first = words.split(' ').next().unwrap_or_default();
        let own = first.starts_with(['-', '*', '(', '|'])
            || (first.len() < 4 && first.ends_with(['.', ')']))
            || first == "Copyright";
        if heading.is_none() && !words.is_empty() && !own && last + first.chars().count() >= FULL {
            paragraph.push(' ');
            paragraph.push_str(words);
        } else {
            broken(&std::mem::take(&mut paragraph), &mut lines);
            // One empty line is enough, and none comes first.
            let gap = words.is_empty() && lines.last().is_some_and(|line| !line.text.is_empty());
            if gap {
                lines.push(NoticeLine::default());
            } else if let Some(name) = heading {
                lines.push(NoticeLine { text: name.into(), heading: true });
            } else {
                paragraph = text.trim_end().into();
            }
        }
        last = if heading.is_some() || words.is_empty() { 0 } else { line.trim().chars().count() };
    }
    broken(&paragraph, &mut lines);
    lines
}

/// `[name](address)` as "name (address)", and no marks of code or bold words.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(middle) = rest.find("](") {
        let (before, after) = (&rest[..middle], &rest[middle + 2..]);
        let (Some(start), Some(end)) = (before.rfind('['), after.find(')')) else { break };
        out += &format!("{}{} ({})", &before[..start], &before[start + 1..], &after[..end]);
        rest = &after[end + 1..];
    }
    out += rest;
    out.retain(|c| c != '`');
    // A row of stars is the frame of a text.
    if out.contains("***") { out } else { out.replace("**", "") }
}

/// Adds the paragraph as lines that fit, each with its indentation.
fn broken(paragraph: &str, lines: &mut Vec<NoticeLine>) {
    let words = paragraph.trim_start();
    // Centred titles stand far to the right.
    let indent = " ".repeat((paragraph.len() - words.len()).min(24));
    let margin: f32 = indent.chars().map(width).sum();
    let (mut line, mut used) = (indent.clone(), margin);
    let mut next = |line: &mut String, used: &mut f32| {
        lines.push(NoticeLine { text: std::mem::replace(line, indent.clone()).into(), heading: false });
        *used = margin;
    };
    for word in words.split_whitespace() {
        if used > margin {
            if used + width(' ') + word.chars().map(width).sum::<f32>() > LINE {
                next(&mut line, &mut used);
            } else {
                line.push(' ');
                used += width(' ');
            }
        }
        for c in word.chars() {
            // An address may be longer than a line.
            if used + width(c) > LINE {
                next(&mut line, &mut used);
            }
            line.push(c);
            used += width(c);
        }
    }
    if used > margin {
        next(&mut line, &mut used);
    }
}

/// How wide the font of the window draws it at most, in heights of a letter.
fn width(c: char) -> f32 {
    match c {
        ' ' | 'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' | '(' | ')' | '[' | ']' => 0.27,
        'f' | 'r' | 't' | '-' | '"' | '*' | '/' => 0.42,
        'M' | 'W' | 'm' | 'w' | '@' | '%' => 0.9,
        'A'..='Z' => 0.7,
        _ => 0.59,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_file_fits_the_page_however_its_lines_end() {
        let unix = NOTICES.replace("\r\n", "\n");
        let lines = page(&unix);
        assert!(lines == page(&unix.replace('\n', "\r\n")), "CRLF changes the page");
        // Only the marks of Markdown and the room between words may differ.
        let kept =
            |text: &str| text.chars().filter(|c| !c.is_whitespace() && !"#`*[]".contains(*c)).collect::<String>();
        let there: String = unix.lines().filter(|line| !line.starts_with("```")).map(kept).collect();
        let shown: String = lines.iter().map(|line| kept(&line.text)).collect();
        assert!(there == shown, "text is lost or added");
        for line in &lines {
            assert!(line.text.chars().map(width).sum::<f32>() <= LINE, "too wide: {}", line.text);
        }
        // Every other part lies outside the fences, where a `#` marks a heading.
        let names = unix.split("```").step_by(2).flat_map(str::lines).filter(|line| line.starts_with('#'));
        let names: Vec<&str> = names.map(|line| line.trim_start_matches('#').trim_start()).collect();
        let headings: Vec<&str> = lines.iter().filter(|line| line.heading).map(|line| line.text.as_str()).collect();
        assert!(!names.is_empty());
        assert_eq!(headings, names);
    }
}

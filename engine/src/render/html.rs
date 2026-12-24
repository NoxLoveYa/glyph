//! A drawing as a web page of its own: text that stays text, nothing loaded and nothing run.

use std::fmt::Write as _;

use crate::look::{Font, Ink, Look};

/// What follows the look's font where the reader doesn't have it.
const FONTS: &str = r#"ui-monospace,"Cascadia Mono",Consolas,Menlo,"DejaVu Sans Mono",monospace"#;
/// For dots and blocks. Windows 11 has the first, which has them all, and its blocks fill the line.
const DRAWN_FONTS: &str = r#""Cascadia Mono","Cascadia Code","DejaVu Sans Mono",Menlo,monospace"#;
/// Pixels: in the first of those a cell is 6 x 12 with what `OVERLAP` takes off.
const DRAWN_SIZE: f32 = 10.6;
/// How far each of them goes into the next, by its width, so that soft edges leave no lines between blocks.
const OVERLAP: f32 = 0.034;

/// `cells` are the colour and the place among `characters` of each cell, row by row. `aspect` is the height of a cell
/// by its width.
pub(super) fn page(cells: &[u8], columns: u32, characters: &[char], look: &Look, aspect: f32) -> String {
    let name = match &look.font {
        Font::Named(name) => name.into(),
        Font::File(path) => path.file_stem().unwrap_or_default().to_string_lossy(),
    };
    let (fonts, size, overlap) = if look.style.uses_font() {
        (format!("\"{}\",{FONTS}", in_css(&name)), 10.0, 0.0)
    } else {
        (DRAWN_FONTS.into(), DRAWN_SIZE, OVERLAP)
    };
    let spacing = if overlap > 0.0 { format!("letter-spacing:-{overlap}ch;") } else { String::new() };
    let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
    let one = matches!(look.ink, Ink::One(_));
    let ink = if let Ink::One(colour) = look.ink { format!("color:{};", hex(colour)) } else { String::new() };
    // `ch` is the width of a character in whichever font is used, so the cells keep their proportion. No ligatures:
    // each character has its cell.
    let mut page = format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>Glyph</title><style>\n\
         body{{margin:0;background:{}}}\n\
         pre{{margin:0;padding:16px;{ink}font-family:{fonts};font-size:{size}px;line-height:{:.4}ch;{spacing}\
         font-variant-ligatures:none;font-kerning:none}}\n\
         </style></head><body><pre>",
        hex(look.ground),
        aspect * (1.0 - overlap),
    );
    for (number, line) in cells.chunks_exact(columns as usize * 4).enumerate() {
        if number > 0 {
            page.push('\n');
        }
        let mut colour = None;
        for &[r, g, b, place] in line.as_chunks::<4>().0 {
            if !one && colour != Some([r, g, b]) {
                if colour.is_some() {
                    page.push_str("</span>");
                }
                colour = Some([r, g, b]);
                let _ = write!(page, "<span style=\"color:{}\">", hex([r, g, b]));
            }
            match characters[usize::from(place)] {
                '&' => page.push_str("&amp;"),
                '<' => page.push_str("&lt;"),
                '>' => page.push_str("&gt;"),
                '"' => page.push_str("&quot;"),
                other => page.push(other),
            }
        }
        if colour.is_some() {
            page.push_str("</span>");
        }
    }
    page.push_str("</pre></body></html>\n");
    page
}

/// For a quoted CSS string: everything that could end the string or the style sheet goes by its number.
fn in_css(name: &str) -> String {
    let mut safe = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
            safe.push(c);
        } else {
            let _ = write!(safe, "\\{:x} ", u32::from(c));
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_escaped_and_each_row_is_a_line() {
        let characters = ['<', '&', '"', 'a'];
        let cells = [[255, 0, 0, 0], [255, 0, 0, 1], [0, 0, 255, 2], [0, 0, 255, 3], [0, 0, 255, 3], [0, 0, 255, 3]];
        let mut look = Look { font: Font::Named("</style><b a=\"&\\".into()), ground: [1, 2, 3], ..Look::default() };
        let page = page(cells.as_flattened(), 3, &characters, &look, 2.0);
        let (head, pre) = page.split_once("<pre>").unwrap();
        assert!(head.contains(r#"font-family:"\3c \2f style\3e \3c b a\3d \22 \26 \5c ",ui-monospace"#), "{head}");
        assert!(head.contains("background:#010203") && head.contains("line-height:2.0000ch"), "{head}");
        let lines = [
            r##"<span style="color:#ff0000">&lt;&amp;</span><span style="color:#0000ff">&quot;</span>"##,
            r##"<span style="color:#0000ff">aaa</span></pre></body></html>"##,
        ];
        assert_eq!(pre.trim_end(), lines.join("\n"));

        look.ink = Ink::One([10, 200, 90]);
        let one = super::page(cells.as_flattened(), 3, &characters, &look, 2.0);
        assert!(one.contains("color:#0ac85a;") && !one.contains("<span"), "{one}");
        assert!(one.contains("<pre>&lt;&amp;&quot;\naaa</pre>"), "{one}");
    }
}

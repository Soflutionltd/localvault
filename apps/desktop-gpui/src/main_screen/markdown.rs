//! The notes of an entry written in Markdown, as the shipped app's `renderMarkdownSafe()` reads
//! them: headings, lists, tasks, quotes, code, rules, and bold, italic, code and links inside a
//! line. Nothing else is understood, and nothing of the note is ever run.

use std::ops::Range;

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Inline {
    Text(String),
    Strong(String),
    Emphasis(String),
    Code(String),
    Link { label: String, url: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ListItem {
    /// A task of a list: done or not. `None` for a plain item.
    pub task: Option<bool>,
    pub text: Vec<Inline>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Block {
    Code(String),
    Rule,
    Heading { level: u8, text: Vec<Inline> },
    Quote(Vec<Inline>),
    List { ordered: bool, items: Vec<ListItem> },
    /// The lines of a paragraph: each one starts on its own line.
    Paragraph(Vec<Vec<Inline>>),
}

/// The text up to the next `stop`, when there is at least one character before it.
fn until(text: &str, stop: char) -> Option<&str> {
    let end = text.find(stop)?;
    (end > 0).then(|| &text[..end])
}

/// One token of a line at the start of `text`, and how many bytes it takes.
fn token(text: &str) -> Option<(Inline, usize)> {
    if let Some(rest) = text.strip_prefix("**")
        && let Some(inner) = until(rest, '*')
        && rest[inner.len()..].starts_with("**")
    {
        return Some((Inline::Strong(inner.to_string()), inner.len() + 4));
    }
    if let Some(rest) = text.strip_prefix('`')
        && let Some(inner) = until(rest, '`')
    {
        return Some((Inline::Code(inner.to_string()), inner.len() + 2));
    }
    if let Some(rest) = text.strip_prefix('*')
        && let Some(inner) = until(rest, '*')
    {
        return Some((Inline::Emphasis(inner.to_string()), inner.len() + 2));
    }
    let rest = text.strip_prefix('[')?;
    let label = until(rest, ']')?;
    let target = rest[label.len()..].strip_prefix("](")?;
    let address = target.strip_prefix("https://").or_else(|| target.strip_prefix("http://"))?;
    let end = address.find(|character: char| character.is_whitespace() || character == ')')?;
    if end == 0 || !address[end..].starts_with(')') {
        return None;
    }
    let url = &target[..target.len() - address.len() + end];
    Some((Inline::Link { label: label.to_string(), url: url.to_string() }, label.len() + url.len() + 4))
}

/// `appendInline()`: a line cut into plain text and the four things it may hold.
pub(super) fn inline(text: &str) -> Vec<Inline> {
    let mut parts = Vec::new();
    let mut plain = String::new();
    let mut at = 0;
    while at < text.len() {
        if let Some((part, taken)) = token(&text[at..]) {
            if !plain.is_empty() {
                parts.push(Inline::Text(std::mem::take(&mut plain)));
            }
            parts.push(part);
            at += taken;
        } else {
            let character = text[at..].chars().next().unwrap_or_default();
            plain.push(character);
            at += character.len_utf8().max(1);
        }
    }
    if !plain.is_empty() {
        parts.push(Inline::Text(plain));
    }
    parts
}

/// `/^\s*([-*_])\1{2,}\s*$/`: three or more of the same mark, alone on the line.
fn is_rule(line: &str) -> bool {
    let marks = line.trim();
    let Some(first) = marks.chars().next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && marks.len() >= 3 && marks.chars().all(|character| character == first)
}

/// `/^(#{1,3})\s+(.+)$/`: one to three `#`, a space, then the title.
fn heading(line: &str) -> Option<(u8, &str)> {
    let level = line.chars().take_while(|character| *character == '#').count();
    if !(1..=3).contains(&level) {
        return None;
    }
    let rest = &line[level..];
    let title = rest.trim_start();
    if title.len() == rest.len() {
        return None;
    }
    if !title.is_empty() {
        return Some((level as u8, title));
    }
    // Only spaces after the marks: the pattern keeps the last one as the title when there are two.
    let last = rest.char_indices().next_back().map(|(index, _)| index)?;
    (last > 0).then(|| (level as u8, &rest[last..]))
}

/// `/^\s*>\s?/`: what follows the mark of a quote.
fn quoted(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('>')?;
    let mut characters = rest.chars();
    Some(match characters.next() {
        Some(character) if character.is_whitespace() => characters.as_str(),
        _ => rest,
    })
}

/// `/^\s*[-*+]\s+/`: what follows the mark of a list.
fn bullet(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix(['-', '*', '+'])?;
    let text = rest.trim_start();
    (text.len() < rest.len()).then_some(text)
}

/// `/^\s*\d+\.\s+/`: what follows the number of a list.
fn numbered(line: &str) -> Option<&str> {
    let start = line.trim_start();
    let digits = start.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let rest = start[digits..].strip_prefix('.')?;
    let text = rest.trim_start();
    (text.len() < rest.len()).then_some(text)
}

/// `/^\[([ xX])\]\s*(.*)$/`: a task of a list, done or not, and its text.
fn task(text: &str) -> Option<(bool, &str)> {
    let mut characters = text.strip_prefix('[')?.chars();
    let done = match characters.next()? {
        ' ' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    Some((done, characters.as_str().strip_prefix(']')?.trim_start()))
}

/// Whether a line ends the paragraph before it, as the web build's last pattern tells.
fn starts_a_block(line: &str) -> bool {
    let after_marks = line.trim_start_matches('#');
    let marks = line.len() - after_marks.len();
    let heading_like = (1..=3).contains(&marks) && after_marks.starts_with(char::is_whitespace);
    heading_like || line.starts_with("```") || bullet(line).is_some() || numbered(line).is_some() || quoted(line).is_some() || is_rule(line)
}

/// `renderMarkdownSafe()`: the blocks of a note, in order.
pub(super) fn blocks(raw: &str) -> Vec<Block> {
    let text = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let mut blocks = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if line.trim().starts_with("```") {
            at += 1;
            let mut code = Vec::new();
            while at < lines.len() && !lines[at].trim().starts_with("```") {
                code.push(lines[at]);
                at += 1;
            }
            at += 1;
            blocks.push(Block::Code(code.join("\n")));
        } else if is_rule(line) {
            blocks.push(Block::Rule);
            at += 1;
        } else if let Some((level, title)) = heading(line) {
            blocks.push(Block::Heading { level, text: inline(title) });
            at += 1;
        } else if quoted(line).is_some() {
            let mut quote = Vec::new();
            while let Some(text) = lines.get(at).and_then(|line| quoted(line)) {
                quote.push(text);
                at += 1;
            }
            blocks.push(Block::Quote(inline(&quote.join(" "))));
        } else if bullet(line).is_some() {
            let mut items = Vec::new();
            while let Some(text) = lines.get(at).and_then(|line| bullet(line)) {
                items.push(match task(text) {
                    Some((done, text)) => ListItem { task: Some(done), text: inline(text) },
                    None => ListItem { task: None, text: inline(text) },
                });
                at += 1;
            }
            blocks.push(Block::List { ordered: false, items });
        } else if numbered(line).is_some() {
            let mut items = Vec::new();
            while let Some(text) = lines.get(at).and_then(|line| numbered(line)) {
                items.push(ListItem { task: None, text: inline(text) });
                at += 1;
            }
            blocks.push(Block::List { ordered: true, items });
        } else if line.trim().is_empty() {
            at += 1;
        } else {
            // The first line always belongs to the paragraph: a line the web build can neither
            // read as a block nor as text (`# ` alone) is shown as it was typed.
            let mut paragraph = vec![inline(line)];
            at += 1;
            while at < lines.len() && !lines[at].trim().is_empty() && !starts_a_block(lines[at]) {
                paragraph.push(inline(lines[at]));
                at += 1;
            }
            blocks.push(Block::Paragraph(paragraph));
        }
    }
    blocks
}

/// The text of a run of inline parts with what styles it: the plain string, the styled ranges,
/// the ranges in the monospaced face, and the links.
struct Marked {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    mono: Vec<(Range<usize>, SharedString)>,
    links: Vec<(Range<usize>, String)>,
}

fn styled(lines: &[Vec<Inline>]) -> Marked {
    let mut out = Marked { text: String::new(), highlights: Vec::new(), mono: Vec::new(), links: Vec::new() };
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.text.push('\n');
        }
        for part in line {
            let start = out.text.len();
            match part {
                Inline::Text(text) => out.text.push_str(text),
                Inline::Strong(text) => {
                    out.text.push_str(text);
                    out.highlights.push((start..out.text.len(), HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() }));
                }
                Inline::Emphasis(text) => {
                    out.text.push_str(text);
                    out.highlights.push((start..out.text.len(), HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() }));
                }
                Inline::Code(text) => {
                    out.text.push_str(text);
                    out.highlights.push((
                        start..out.text.len(),
                        HighlightStyle { background_color: Some(rgb(crate::ui::sidebar_color()).into()), ..Default::default() },
                    ));
                    out.mono.push((start..out.text.len(), FONT_MONO.into()));
                }
                Inline::Link { label, url } => {
                    out.text.push_str(label);
                    out.highlights.push((
                        start..out.text.len(),
                        HighlightStyle {
                            color: Some(rgb(accent_color()).into()),
                            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(rgb(accent_color()).into()), wavy: false }),
                            ..Default::default()
                        },
                    ));
                    out.links.push((start..out.text.len(), url.clone()));
                }
            }
        }
    }
    out
}

/// The text of one block: its links open in the browser, as `target="_blank"` does.
fn text_of(id: ElementId, lines: &[Vec<Inline>]) -> AnyElement {
    let Marked { text, highlights, mono, links } = styled(lines);
    let drawn = StyledText::new(text).with_highlights(highlights).with_font_family_overrides(mono);
    if links.is_empty() {
        return drawn.into_any_element();
    }
    let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    InteractiveText::new(id, drawn)
        .on_click(ranges, move |index, _, cx| {
            if let Some(url) = urls.get(index) {
                cx.open_url(url);
            }
        })
        .into_any_element()
}

/// `.markdown-body`: the note drawn block by block.
pub(super) fn note(raw: &str) -> Div {
    let mut body = div().flex().flex_col().gap(px(8.)).text_size(px(13.5)).line_height(relative(1.55)).text_color(rgb(ink_color()));
    for (index, block) in blocks(raw).into_iter().enumerate() {
        let id = |line: usize| ElementId::from(("markdown", index * 1000 + line));
        body = body.child(match block {
            Block::Code(code) => div()
                .id(("markdown-code", index))
                .overflow_x_scroll()
                .py(px(10.))
                .px(px(12.))
                .rounded(px(8.))
                .bg(rgb(crate::ui::sidebar_color()))
                .border_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .font_family(FONT_MONO)
                .text_size(px(12.))
                .whitespace_nowrap()
                .children(code.split('\n').map(|line| div().child(if line.is_empty() { "\u{a0}".to_string() } else { line.replace(' ', "\u{a0}") })))
                .into_any_element(),
            Block::Rule => div().h(px(1.)).my(px(4.)).bg(neutral_tint(BORDER_ALPHA)).into_any_element(),
            Block::Heading { level, text } => div()
                .mt(px(4.))
                .font_weight(FontWeight::BOLD)
                .text_size(px(match level {
                    1 => 16.,
                    2 => 14.5,
                    _ => 13.5,
                }))
                .child(text_of(id(0), &[text]))
                .into_any_element(),
            Block::Quote(text) => div()
                .py(px(6.))
                .px(px(12.))
                .border_l_3()
                .border_color(rgb(accent_color()))
                .bg(rgb(crate::ui::sidebar_color()))
                .rounded_r(px(8.))
                .text_color(rgb(secondary_color()))
                .child(text_of(id(0), &[text]))
                .into_any_element(),
            Block::List { ordered, items } => {
                let mut list = div().flex().flex_col().gap(px(3.));
                for (line, item) in items.into_iter().enumerate() {
                    let mark = match item.task {
                        Some(done) => div()
                            .w(px(16.))
                            .flex_none()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(accent_color()))
                            .child(if done { "✓" } else { "○" }),
                        None => div().w(px(20.)).flex_none().pr(px(6.)).text_right().child(if ordered {
                            format!("{}.", line + 1)
                        } else {
                            "•".to_string()
                        }),
                    };
                    list = list.child(
                        div()
                            .flex()
                            .items_start()
                            .when(item.task.is_some(), |row| row.pl(px(4.)))
                            .child(mark)
                            .child(div().flex_1().min_w_0().child(text_of(id(line), &[item.text]))),
                    );
                }
                list.into_any_element()
            }
            Block::Paragraph(lines) => div().child(text_of(id(0), &lines)).into_any_element(),
        });
    }
    body
}

#[cfg(test)]
mod tests {
    use super::{Block, Inline, ListItem, blocks, inline};

    fn text(value: &str) -> Inline {
        Inline::Text(value.into())
    }

    #[test]
    fn a_line_is_cut_into_bold_italic_code_and_links() {
        assert_eq!(
            inline("Un **mot** en *pente*, du `code` et [un lien](https://exemple.fr/a?b=1)."),
            vec![
                text("Un "),
                Inline::Strong("mot".into()),
                text(" en "),
                Inline::Emphasis("pente".into()),
                text(", du "),
                Inline::Code("code".into()),
                text(" et "),
                Inline::Link { label: "un lien".into(), url: "https://exemple.fr/a?b=1".into() },
                text("."),
            ]
        );
        // What is not closed, or holds nothing, stays as typed.
        assert_eq!(inline("2 * 3 = 6"), vec![text("2 * 3 = 6")]);
        assert_eq!(inline("**** et ``"), vec![text("**** et ``")]);
        assert_eq!(inline("**ouvert"), vec![text("**ouvert")]);
        // A link is only a link to the web: nothing else is made clickable.
        assert_eq!(inline("[x](javascript:alert(1))"), vec![text("[x](javascript:alert(1))")]);
        assert_eq!(inline("[x](file:///etc/passwd)"), vec![text("[x](file:///etc/passwd)")]);
        assert_eq!(inline("[x](https://)"), vec![text("[x](https://)")]);
        assert_eq!(inline("[x](https://exemple.fr y)"), vec![text("[x](https://exemple.fr y)")]);
        // Accents are whole characters.
        assert_eq!(inline("é**à**ù"), vec![text("é"), Inline::Strong("à".into()), text("ù")]);
        // A star left alone is text.
        assert_eq!(inline("***a***"), vec![text("*"), Inline::Strong("a".into()), text("*")]);
        assert_eq!(inline("[x](https://a//)"), vec![Inline::Link { label: "x".into(), url: "https://a//".into() }]);
    }

    #[test]
    fn a_note_is_cut_into_the_blocks_the_web_build_draws() {
        let note = "# Titre\r\n## Sous-titre\n### Petit\n#### Trop\n\nPremière ligne\nseconde **ligne**\n\n- un\n* deux\n+ [x] fait\n- [ ] à faire\n\n1. premier\n2. second\n\n> cité\n>suite\n\n---\n```\nlet a = 1;\n\n  b\n```\nfin";
        assert_eq!(
            blocks(note),
            vec![
                Block::Heading { level: 1, text: vec![text("Titre")] },
                Block::Heading { level: 2, text: vec![text("Sous-titre")] },
                Block::Heading { level: 3, text: vec![text("Petit")] },
                Block::Paragraph(vec![vec![text("#### Trop")]]),
                Block::Paragraph(vec![vec![text("Première ligne")], vec![text("seconde "), Inline::Strong("ligne".into())]]),
                Block::List {
                    ordered: false,
                    items: vec![
                        ListItem { task: None, text: vec![text("un")] },
                        ListItem { task: None, text: vec![text("deux")] },
                        ListItem { task: Some(true), text: vec![text("fait")] },
                        ListItem { task: Some(false), text: vec![text("à faire")] },
                    ],
                },
                Block::List {
                    ordered: true,
                    items: vec![ListItem { task: None, text: vec![text("premier")] }, ListItem { task: None, text: vec![text("second")] }],
                },
                Block::Quote(vec![text("cité suite")]),
                Block::Rule,
                Block::Code("let a = 1;\n\n  b".into()),
                Block::Paragraph(vec![vec![text("fin")]]),
            ]
        );
    }

    #[test]
    fn odd_lines_never_stop_the_reading() {
        // A paragraph stops where a block starts, without a blank line between them.
        assert_eq!(
            blocks("texte\n- puce"),
            vec![Block::Paragraph(vec![vec![text("texte")]]), Block::List { ordered: false, items: vec![ListItem { task: None, text: vec![text("puce")] }] }]
        );
        // `# ` with nothing after it is no heading: it is shown as typed, and the reading goes on.
        assert_eq!(blocks("# \nsuite"), vec![Block::Paragraph(vec![vec![text("# ")], vec![text("suite")]])]);
        assert_eq!(blocks("#  "), vec![Block::Heading { level: 1, text: vec![text(" ")] }]);
        // A code block that is never closed runs to the end.
        assert_eq!(blocks("```\ncode"), vec![Block::Code("code".into())]);
        assert_eq!(blocks("***"), vec![Block::Rule]);
        assert_eq!(blocks("-- -"), vec![Block::Paragraph(vec![vec![text("-- -")]])]);
        assert_eq!(blocks("1.sans espace"), vec![Block::Paragraph(vec![vec![text("1.sans espace")]])]);
        assert!(blocks("").is_empty());
        assert!(blocks("\n \n").is_empty());
    }
}

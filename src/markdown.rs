use crate::theme;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

#[derive(Default)]
struct RenderState {
    lines: Vec<Line<'static>>,
    current: Vec<Span<'static>>,
    bold: usize,
    italic: usize,
    strike: usize,
    link: usize,
    quote: usize,
    list_stack: Vec<Option<u64>>,
    item_prefix_pending: bool,
    code_block: bool,
    table: Option<TableState>,
    width: usize,
}

#[derive(Default)]
struct TableState {
    row: Vec<String>,
    cell: Option<String>,
    header_pending: bool,
}

pub fn render(markdown: &str, width: usize) -> Vec<Line<'static>> {
    let mut state = RenderState {
        width: width.max(20),
        ..RenderState::default()
    };
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_TABLES);
    let parser = Parser::new_ext(markdown, options);
    for event in parser {
        handle_event(&mut state, event);
    }
    state.flush();
    trim_trailing_blank_lines(state.lines)
}

fn handle_event(state: &mut RenderState, event: Event<'_>) {
    match event {
        Event::Start(tag) => start_tag(state, &tag),
        Event::End(tag) => end_tag(state, tag),
        Event::Text(text) => push_text(state, &text, inline_style(state, false)),
        Event::Code(text) => {
            let style = Style::default().fg(theme::TEAL).bg(theme::PANEL_RAISED);
            push_text(
                state,
                &format!(" {text} "),
                style.patch(inline_style(state, false)),
            );
        }
        Event::SoftBreak => push_text(state, " ", inline_style(state, false)),
        Event::HardBreak => state.flush(),
        Event::Rule => {
            state.flush();
            state.lines.push(Line::from(Span::styled(
                "─".repeat(state.width.min(72)),
                Style::default().fg(theme::FAINT),
            )));
        }
        Event::TaskListMarker(checked) => {
            push_text(
                state,
                if checked { "[x] " } else { "[ ] " },
                Style::default().fg(theme::TEAL),
            );
        }
        Event::Html(_)
        | Event::InlineHtml(_)
        | Event::FootnoteReference(_)
        | Event::InlineMath(_)
        | Event::DisplayMath(_) => {}
    }
}

fn start_tag(state: &mut RenderState, tag: &Tag<'_>) {
    match tag {
        Tag::Heading { level, .. } => {
            state.flush();
            let color = match *level {
                pulldown_cmark::HeadingLevel::H1 => theme::ACCENT,
                pulldown_cmark::HeadingLevel::H2 => theme::ACCENT_SOFT,
                _ => theme::TEAL,
            };
            state.current.push(Span::styled(
                "",
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ));
            state.bold += 1;
        }
        Tag::BlockQuote(_) => {
            state.flush();
            state.quote += 1;
        }
        Tag::CodeBlock(_) => {
            state.flush();
            state.code_block = true;
        }
        Tag::List(start) => {
            state.flush();
            state.list_stack.push(*start);
        }
        Tag::Item => {
            state.flush();
            let depth = state.list_stack.len().saturating_sub(1);
            let indent = "  ".repeat(depth);
            let marker = match state.list_stack.last().copied().flatten() {
                Some(start) => {
                    if let Some(Some(next)) = state.list_stack.last_mut() {
                        *next = start.saturating_add(1);
                    }
                    format!("{start}. ")
                }
                None => "• ".to_owned(),
            };
            state.current.push(Span::styled(
                format!("{indent}{marker}"),
                Style::default().fg(theme::ACCENT_SOFT),
            ));
            state.item_prefix_pending = true;
        }
        Tag::Emphasis => state.italic += 1,
        Tag::Strong => state.bold += 1,
        Tag::Strikethrough => state.strike += 1,
        Tag::Link { .. } => state.link += 1,
        Tag::Table(_) => {
            state.flush();
            state.table = Some(TableState::default());
        }
        Tag::TableHead => {
            if let Some(table) = state.table.as_mut() {
                table.header_pending = true;
                table.row.clear();
            }
        }
        Tag::TableRow => {
            if let Some(table) = state.table.as_mut() {
                table.row.clear();
            }
        }
        Tag::TableCell => {
            if let Some(table) = state.table.as_mut() {
                table.cell = Some(String::new());
            }
        }
        Tag::Paragraph
        | Tag::Image { .. }
        | Tag::HtmlBlock
        | Tag::FootnoteDefinition(_)
        | Tag::DefinitionList
        | Tag::DefinitionListTitle
        | Tag::DefinitionListDefinition
        | Tag::Superscript
        | Tag::Subscript
        | Tag::MetadataBlock(_) => {}
    }
}

fn end_tag(state: &mut RenderState, tag: TagEnd) {
    match tag {
        TagEnd::Paragraph => {
            state.flush();
            state.blank();
        }
        TagEnd::Heading(_) => {
            state.bold = state.bold.saturating_sub(1);
            state.flush();
            state.blank();
        }
        TagEnd::BlockQuote(_) => {
            state.quote = state.quote.saturating_sub(1);
            state.flush();
            state.blank();
        }
        TagEnd::CodeBlock => {
            state.code_block = false;
            state.blank();
        }
        TagEnd::List(_) => {
            state.list_stack.pop();
            state.flush();
            if state.list_stack.is_empty() {
                state.blank();
            }
        }
        TagEnd::Item => {
            state.flush();
        }
        TagEnd::Emphasis => state.italic = state.italic.saturating_sub(1),
        TagEnd::Strong => state.bold = state.bold.saturating_sub(1),
        TagEnd::Strikethrough => state.strike = state.strike.saturating_sub(1),
        TagEnd::Link => state.link = state.link.saturating_sub(1),
        TagEnd::TableCell => {
            if let Some(table) = state.table.as_mut()
                && let Some(cell) = table.cell.take()
            {
                table.row.push(cell.trim().to_owned());
            }
        }
        TagEnd::TableHead | TagEnd::TableRow => {
            if let Some(table) = state.table.as_mut() {
                let row = std::mem::take(&mut table.row);
                if !row.is_empty() {
                    let text = row.join(" │ ");
                    let style = if table.header_pending {
                        table.header_pending = false;
                        Style::default()
                            .fg(theme::TEAL)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme::TEXT)
                    };
                    state.lines.push(Line::from(Span::styled(text, style)));
                }
            }
        }
        TagEnd::Table => {
            state.table = None;
            state.blank();
        }
        TagEnd::Image
        | TagEnd::HtmlBlock
        | TagEnd::FootnoteDefinition
        | TagEnd::DefinitionList
        | TagEnd::DefinitionListTitle
        | TagEnd::DefinitionListDefinition
        | TagEnd::Superscript
        | TagEnd::Subscript
        | TagEnd::MetadataBlock(_) => {}
    }
}

fn push_text(state: &mut RenderState, text: &str, style: Style) {
    if let Some(table) = state.table.as_mut()
        && let Some(cell) = table.cell.as_mut()
    {
        cell.push_str(text);
        cell.push(' ');
        return;
    }
    if state.code_block {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                state.flush();
            }
            if !line.is_empty() {
                state.current.push(Span::styled(
                    line.to_owned(),
                    Style::default().fg(theme::MUTED).bg(theme::PANEL),
                ));
            }
        }
        return;
    }
    for (index, part) in text.split('\n').enumerate() {
        if index > 0 {
            state.flush();
        }
        if !part.is_empty() {
            state.current.push(Span::styled(part.to_owned(), style));
        }
    }
}

fn inline_style(state: &RenderState, code: bool) -> Style {
    let mut style = Style::default().fg(theme::TEXT);
    if state.quote > 0 {
        style = style.fg(theme::MUTED);
    }
    if state.bold > 0 {
        style = style.add_modifier(Modifier::BOLD);
    }
    if state.italic > 0 {
        style = style.add_modifier(Modifier::ITALIC);
    }
    if state.strike > 0 {
        style = style.add_modifier(Modifier::CROSSED_OUT);
    }
    if state.link > 0 {
        style = style.add_modifier(Modifier::UNDERLINED).fg(theme::TEAL);
    }
    if code {
        style = style.bg(theme::PANEL_RAISED);
    }
    style
}

impl RenderState {
    fn flush(&mut self) {
        if self.current.is_empty() {
            return;
        }
        let mut spans = std::mem::take(&mut self.current);
        if self.quote > 0 {
            let mut quoted = vec![Span::styled(
                "│ ".to_owned(),
                Style::default().fg(theme::FAINT),
            )];
            quoted.append(&mut spans);
            spans = quoted;
        }
        if self.item_prefix_pending {
            self.item_prefix_pending = false;
        }
        self.lines.push(Line::from(spans));
    }

    fn blank(&mut self) {
        if self.lines.last().is_some_and(|line| line.spans.is_empty()) {
            return;
        }
        self.lines.push(Line::default());
    }
}

fn trim_trailing_blank_lines(mut lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    while lines.last().is_some_and(|line| line.spans.is_empty()) {
        lines.pop();
    }
    lines
}

pub fn plain_text(markdown: &str) -> String {
    render(markdown, 100)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(lines: &[Line<'static>]) -> String {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn renders_headings_paragraphs_bullets_and_code() {
        let markdown = "# Limits\n\nA **limit** is *local*.\n\n- one\n- two\n\n```\nx = 1\n```\n";
        let text = text_of(&render(markdown, 80));
        assert!(text.contains("Limits"));
        assert!(text.contains("A limit is local."));
        assert!(text.contains("• one"));
        assert!(text.contains("x = 1"));
    }

    #[test]
    fn renders_inline_code_and_links() {
        let text = text_of(&render(
            "Use `cargo test` and [docs](https://example.com).",
            80,
        ));
        assert!(text.contains("cargo test"));
        assert!(text.contains("docs"));
    }

    #[test]
    fn handles_tables_without_panicking() {
        let table = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        let text = text_of(&render(table, 80));
        assert!(text.contains('a'));
        assert!(text.contains('1'));
    }
}

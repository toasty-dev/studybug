use crate::theme;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct TextInput {
    lines: Vec<String>,
    row: usize,
    col: usize,
    anchor: Option<(usize, usize)>,
    geometry: Option<InputGeometry>,
    pub code: bool,
    pub multiline: bool,
    pub masked: bool,
    pub placeholder: String,
    pub slash_highlight: bool,
    scroll: usize,
}

#[derive(Clone, Debug)]
struct InputGeometry {
    area: Rect,
    scroll: usize,
    single_offset: usize,
    visual: Vec<VisualLine>,
}

#[derive(Clone, Debug)]
struct VisualLine {
    row: usize,
    start: usize,
    end: usize,
    text: String,
}

impl TextInput {
    pub fn single(placeholder: impl Into<String>) -> Self {
        Self {
            lines: vec![String::new()],
            row: 0,
            col: 0,
            anchor: None,
            geometry: None,
            code: false,
            multiline: false,
            masked: false,
            placeholder: placeholder.into(),
            slash_highlight: false,
            scroll: 0,
        }
    }

    pub fn multiline(placeholder: impl Into<String>) -> Self {
        Self {
            multiline: true,
            ..Self::single(placeholder)
        }
    }

    pub fn enable_slash_highlight(&mut self) {
        self.slash_highlight = true;
    }

    pub fn masked(placeholder: impl Into<String>) -> Self {
        Self {
            masked: true,
            ..Self::single(placeholder)
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn set_text(&mut self, text: &str) {
        self.lines = text.split('\n').map(str::to_owned).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.row = self.lines.len() - 1;
        self.col = self.lines[self.row].chars().count();
        self.anchor = None;
        self.geometry = None;
        self.scroll = 0;
    }

    pub fn clear(&mut self) {
        self.lines = vec![String::new()];
        self.row = 0;
        self.col = 0;
        self.anchor = None;
        self.geometry = None;
        self.scroll = 0;
    }

    pub fn new_code_line(&mut self) {
        let prefix: String = self.lines[self.row].chars().take(self.col).collect();
        let indent: String = prefix.chars().take_while(|c| c.is_whitespace()).collect();
        self.insert_str("\n");
        self.insert_str(&indent);
        if prefix.trim_end().ends_with([':', '{']) {
            self.insert_str("    ");
        }
    }

    pub fn insert_str(&mut self, value: &str) {
        self.delete_selection();
        self.anchor = None;
        for character in value.chars() {
            if character == '\r' {
                continue;
            }
            if character == '\n' && !self.multiline {
                self.insert(' ');
            } else {
                self.insert(character);
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let control = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char(character) if control && character.eq_ignore_ascii_case(&'a') => {
                self.select_all();
                true
            }
            // Terminals send Ctrl+Backspace as BS (Ctrl+H) and many send Ctrl+W.
            KeyCode::Char(character)
                if control && matches!(character.to_ascii_lowercase(), 'h' | 'w') =>
            {
                if !self.delete_selection() {
                    self.delete_word_left();
                }
                self.anchor = None;
                true
            }
            KeyCode::Char(character) if !control => {
                if character.is_control() {
                    return false;
                }
                self.delete_selection();
                self.insert(character);
                self.anchor = None;
                true
            }
            KeyCode::Enter if self.multiline => {
                self.delete_selection();
                self.insert('\n');
                self.anchor = None;
                true
            }
            KeyCode::Backspace => {
                if !self.delete_selection() {
                    if control {
                        self.delete_word_left();
                    } else {
                        self.backspace();
                    }
                }
                self.anchor = None;
                true
            }
            KeyCode::Delete => {
                if !self.delete_selection() {
                    if control {
                        self.delete_word_right();
                    } else {
                        self.delete();
                    }
                }
                self.anchor = None;
                true
            }
            KeyCode::Left => {
                if shift {
                    self.begin_selection();
                } else {
                    self.anchor = None;
                }
                if control {
                    self.move_word_left();
                } else {
                    self.move_left();
                }
                self.normalize_selection();
                true
            }
            KeyCode::Right => {
                if shift {
                    self.begin_selection();
                } else {
                    self.anchor = None;
                }
                if control {
                    self.move_word_right();
                } else {
                    self.move_right();
                }
                self.normalize_selection();
                true
            }
            KeyCode::Up if self.multiline => {
                if shift {
                    self.begin_selection();
                } else {
                    self.anchor = None;
                }
                self.move_up();
                self.normalize_selection();
                true
            }
            KeyCode::Down if self.multiline => {
                if shift {
                    self.begin_selection();
                } else {
                    self.anchor = None;
                }
                self.move_down();
                self.normalize_selection();
                true
            }
            KeyCode::Home => {
                if shift {
                    self.begin_selection();
                } else {
                    self.anchor = None;
                }
                if control {
                    self.row = 0;
                    self.col = 0;
                } else {
                    self.col = 0;
                }
                self.normalize_selection();
                true
            }
            KeyCode::End => {
                if shift {
                    self.begin_selection();
                } else {
                    self.anchor = None;
                }
                if control {
                    self.row = self.lines.len() - 1;
                }
                self.col = self.lines[self.row].chars().count();
                self.normalize_selection();
                true
            }
            _ => false,
        }
    }

    fn begin_selection(&mut self) {
        if self.anchor.is_none() {
            self.anchor = Some((self.row, self.col));
        }
    }

    fn normalize_selection(&mut self) {
        if self.anchor == Some((self.row, self.col)) {
            self.anchor = None;
        }
    }

    fn select_all(&mut self) {
        self.anchor = Some((0, 0));
        self.row = self.lines.len() - 1;
        self.col = self.lines[self.row].chars().count();
        self.normalize_selection();
    }

    fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.anchor?;
        let cursor = (self.row, self.col);
        if anchor == cursor {
            return None;
        }
        Some(if anchor < cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        })
    }

    fn delete_selection(&mut self) -> bool {
        let Some(((start_row, start_col), (end_row, end_col))) = self.selection_range() else {
            return false;
        };
        if start_row == end_row {
            let line = &mut self.lines[start_row];
            let start = char_index_to_byte(line, start_col);
            let end = char_index_to_byte(line, end_col);
            line.replace_range(start..end, "");
        } else {
            let tail = {
                let line = &self.lines[end_row];
                let index = char_index_to_byte(line, end_col);
                line[index..].to_owned()
            };
            let head_end = char_index_to_byte(&self.lines[start_row], start_col);
            self.lines[start_row].truncate(head_end);
            self.lines[start_row].push_str(&tail);
            self.lines.drain(start_row + 1..=end_row);
        }
        self.row = start_row;
        self.col = start_col;
        self.anchor = None;
        true
    }

    fn delete_word_left(&mut self) {
        if self.col == 0 {
            if self.row == 0 {
                return;
            }
            let current = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.lines[self.row].chars().count();
            self.lines[self.row].push_str(&current);
        }
        let characters: Vec<char> = self.lines[self.row].chars().collect();
        let mut start = self.col.min(characters.len());
        while start > 0 && characters[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !characters[start - 1].is_whitespace() {
            start -= 1;
        }
        let line = &mut self.lines[self.row];
        let from = char_index_to_byte(line, start);
        let to = char_index_to_byte(line, self.col.min(characters.len()));
        line.replace_range(from..to, "");
        self.col = start;
    }

    fn delete_word_right(&mut self) {
        if self.col >= self.lines[self.row].chars().count() {
            if self.row + 1 >= self.lines.len() {
                return;
            }
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].push_str(&next);
        }
        let characters: Vec<char> = self.lines[self.row].chars().collect();
        let mut end = self.col.min(characters.len());
        while end < characters.len() && characters[end].is_whitespace() {
            end += 1;
        }
        while end < characters.len() && !characters[end].is_whitespace() {
            end += 1;
        }
        let line = &mut self.lines[self.row];
        let from = char_index_to_byte(line, self.col);
        let to = char_index_to_byte(line, end);
        line.replace_range(from..to, "");
    }

    fn move_word_left(&mut self) {
        if self.col == 0 {
            if self.row == 0 {
                return;
            }
            self.row -= 1;
            self.col = self.lines[self.row].chars().count();
        }
        let characters: Vec<char> = self.lines[self.row].chars().collect();
        let mut position = self.col.min(characters.len());
        while position > 0 && characters[position - 1].is_whitespace() {
            position -= 1;
        }
        while position > 0 && !characters[position - 1].is_whitespace() {
            position -= 1;
        }
        self.col = position;
    }

    fn move_word_right(&mut self) {
        let characters: Vec<char> = self.lines[self.row].chars().collect();
        let mut position = self.col.min(characters.len());
        while position < characters.len() && !characters[position].is_whitespace() {
            position += 1;
        }
        while position < characters.len() && characters[position].is_whitespace() {
            position += 1;
        }
        if position == characters.len() && self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        } else {
            self.col = position;
        }
    }

    fn insert(&mut self, character: char) {
        if character == '\n' {
            let rest = self.split_off_current();
            self.lines.insert(self.row + 1, rest);
            self.row += 1;
            self.col = 0;
            return;
        }
        let line = &mut self.lines[self.row];
        let index = char_index_to_byte(line, self.col);
        line.insert(index, character);
        self.col += 1;
    }

    fn split_off_current(&mut self) -> String {
        let line = &mut self.lines[self.row];
        let index = char_index_to_byte(line, self.col);
        let rest = line[index..].to_owned();
        line.truncate(index);
        rest
    }

    fn backspace(&mut self) {
        if self.col > 0 {
            let line = &mut self.lines[self.row];
            let end = char_index_to_byte(line, self.col);
            let start = char_index_to_byte(line, self.col - 1);
            line.replace_range(start..end, "");
            self.col -= 1;
        } else if self.row > 0 {
            let current = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.lines[self.row].chars().count();
            self.lines[self.row].push_str(&current);
        }
    }

    fn delete(&mut self) {
        let line_len = self.lines[self.row].chars().count();
        if self.col < line_len {
            let line = &mut self.lines[self.row];
            let start = char_index_to_byte(line, self.col);
            let end = char_index_to_byte(line, self.col + 1);
            line.replace_range(start..end, "");
        } else if self.row + 1 < self.lines.len() {
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].push_str(&next);
        }
    }

    fn move_left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.lines[self.row].chars().count();
        }
    }

    fn move_right(&mut self) {
        let line_len = self.lines[self.row].chars().count();
        if self.col < line_len {
            self.col += 1;
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    fn move_up(&mut self) {
        if self.row > 0 {
            self.row -= 1;
            self.col = self.col.min(self.lines[self.row].chars().count());
        }
    }

    fn move_down(&mut self) {
        if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = self.col.min(self.lines[self.row].chars().count());
        }
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }

    pub fn is_cursor_at_end(&self) -> bool {
        self.row + 1 == self.lines.len() && self.col == self.lines[self.row].chars().count()
    }

    /// Replace a live transcription segment starting at `start`.
    ///
    /// Returns the number of characters now occupied by `text`.
    pub fn replace_live(&mut self, start: (usize, usize), length: usize, text: &str) -> usize {
        self.row = start.0.min(self.lines.len() - 1);
        self.col = start.1.min(self.lines[self.row].chars().count());
        self.anchor = Some((self.row, self.col));
        for _ in 0..length {
            self.move_right();
        }
        self.delete_selection();
        self.insert_str(text);
        self.anchor = None;
        text.chars().count()
    }

    pub fn contains(&self, point: (u16, u16)) -> bool {
        self.geometry.as_ref().is_some_and(|geometry| {
            point.0 >= geometry.area.x
                && point.0 < geometry.area.right()
                && point.1 >= geometry.area.y
                && point.1 < geometry.area.bottom()
        })
    }

    /// Move the caret to a rendered cell and optionally extend the selection.
    pub fn set_cursor_from_point(&mut self, x: u16, y: u16, extend: bool) -> bool {
        let Some((row, col)) = self.cursor_from_point(x, y) else {
            return false;
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some((self.row, self.col));
            }
        } else {
            self.anchor = Some((row, col));
        }
        self.row = row;
        self.col = col;
        self.normalize_selection();
        true
    }

    fn cursor_from_point(&self, x: u16, y: u16) -> Option<(usize, usize)> {
        let geometry = self.geometry.as_ref()?;
        if x < geometry.area.x
            || x >= geometry.area.right()
            || y < geometry.area.y
            || y >= geometry.area.bottom()
        {
            return None;
        }
        let offset_x = usize::from(x - geometry.area.x);
        if !self.multiline {
            let line_len = self.lines[0].chars().count();
            let col = geometry
                .single_offset
                .saturating_add(offset_x)
                .min(line_len);
            return Some((0, col));
        }
        if geometry.visual.is_empty() {
            return Some((0, 0));
        }
        let index = geometry
            .scroll
            .saturating_add(usize::from(y - geometry.area.y))
            .min(geometry.visual.len() - 1);
        let line = &geometry.visual[index];
        Some((line.row, line.start.saturating_add(offset_x).min(line.end)))
    }

    pub fn visual_line_count(&self, width: usize) -> usize {
        let width = width.max(1);
        self.text()
            .split('\n')
            .map(|line| wrap_plain(line, width).len().max(1))
            .sum()
    }

    pub fn desired_height(&self, width: usize, max: u16) -> u16 {
        let desired = self
            .visual_line_count(width)
            .saturating_add(2)
            .try_into()
            .unwrap_or(u16::MAX);
        desired.clamp(3, max.max(3))
    }

    fn display_char(&self, character: char) -> char {
        if self.masked { '•' } else { character }
    }

    fn slash_end(&self, row: usize) -> Option<usize> {
        if !self.slash_highlight || row != 0 {
            return None;
        }
        let line = &self.lines[0];
        if !line.starts_with('/') {
            return None;
        }
        Some(
            line.find(char::is_whitespace)
                .map_or_else(|| line.chars().count(), |byte| line[..byte].chars().count()),
        )
    }

    pub fn render(&mut self, frame: &mut Frame, area: Rect, focused: bool) -> Option<(u16, u16)> {
        if area.width < 3 || area.height < 3 {
            return None;
        }
        let border_style = if focused {
            Style::default().fg(theme::ACCENT)
        } else {
            Style::default().fg(theme::BORDER)
        };
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(border_style)
            .style(Style::default().bg(theme::PANEL));
        let mut inner = block.inner(area);
        frame.render_widget(block, area);
        let gutter = if self.code && inner.width >= 24 {
            let width = u16::try_from(self.lines.len().to_string().len() + 1).unwrap_or(5);
            let gutter = Rect::new(inner.x, inner.y, width, inner.height);
            inner.x += width;
            inner.width -= width;
            Some(gutter)
        } else {
            None
        };
        if inner.width == 0 || inner.height == 0 {
            return None;
        }
        let width = usize::from(inner.width);
        if !self.multiline {
            let raw = &self.lines[0];
            let display: String = raw.chars().map(|c| self.display_char(c)).collect();
            let show_placeholder = raw.is_empty() && !self.placeholder.is_empty();
            let cursor_col = self.col;
            let offset = if focused && cursor_col >= width {
                cursor_col - width + 1
            } else {
                0
            };
            let visible: String = display.chars().skip(offset).take(width).collect();
            self.geometry = Some(InputGeometry {
                area: inner,
                scroll: 0,
                single_offset: offset,
                visual: Vec::new(),
            });
            let line = if show_placeholder {
                Line::from(Span::styled(
                    self.placeholder.chars().take(width).collect::<String>(),
                    Style::default().fg(theme::FAINT),
                ))
            } else {
                let visual = VisualLine {
                    row: 0,
                    start: offset,
                    end: offset.saturating_add(visible.chars().count()),
                    text: visible,
                };
                styled_input_line(&visual, self.selection_range(), self.slash_end(0), false)
            };
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(theme::PANEL)),
                inner,
            );
            return Some((
                inner.x + u16::try_from(cursor_col.saturating_sub(offset)).unwrap_or(0),
                inner.y,
            ));
        }

        let text = self.text();
        let display: String = if self.masked {
            text.chars()
                .map(|character| if character == '\n' { '\n' } else { '•' })
                .collect()
        } else {
            text.clone()
        };
        let (visual_lines, cursor_line, cursor_col) =
            visual_cursor(&display, self.row, self.col, width);
        let total = visual_lines.len();
        if focused {
            if cursor_line < self.scroll {
                self.scroll = cursor_line;
            } else if cursor_line >= self.scroll + usize::from(inner.height) {
                self.scroll = cursor_line + 1 - usize::from(inner.height);
            }
        }
        let max_scroll = total.saturating_sub(usize::from(inner.height));
        self.scroll = self.scroll.min(max_scroll);
        self.geometry = Some(InputGeometry {
            area: inner,
            scroll: self.scroll,
            single_offset: 0,
            visual: visual_lines.clone(),
        });
        if let Some(gutter) = gutter {
            let numbers = visual_lines
                .iter()
                .skip(self.scroll)
                .take(usize::from(inner.height))
                .map(|line| {
                    if line.start == 0 {
                        Line::from((line.row + 1).to_string())
                    } else {
                        Line::default()
                    }
                })
                .collect::<Vec<_>>();
            frame.render_widget(
                Paragraph::new(numbers).style(Style::default().fg(theme::FAINT)),
                gutter,
            );
        }
        let empty = !self.code && text.trim().is_empty();
        let selection = self.selection_range();
        let lines: Vec<Line<'static>> = if empty && !self.placeholder.is_empty() {
            wrap_plain(&self.placeholder, width)
                .into_iter()
                .take(usize::from(inner.height))
                .map(|line| Line::from(Span::styled(line, Style::default().fg(theme::FAINT))))
                .collect()
        } else {
            visual_lines
                .iter()
                .skip(self.scroll)
                .take(usize::from(inner.height))
                .map(|line| styled_input_line(line, selection, self.slash_end(line.row), self.code))
                .collect()
        };
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme::PANEL)),
            inner,
        );
        if focused {
            let y = inner.y + u16::try_from(cursor_line.saturating_sub(self.scroll)).unwrap_or(0);
            if y < inner.y + inner.height {
                return Some((inner.x + u16::try_from(cursor_col).unwrap_or(0), y));
            }
        }
        None
    }
}

fn styled_input_line(
    line: &VisualLine,
    selection: Option<((usize, usize), (usize, usize))>,
    slash_end: Option<usize>,
    code: bool,
) -> Line<'static> {
    if line.text.is_empty() {
        return Line::default();
    }
    let mut spans = Vec::new();
    let mut current = String::new();
    let mut current_style = None;
    let mut quote = None;
    for (offset, character) in line.text.chars().enumerate() {
        let quoted = quote.is_some() || matches!(character, '\'' | '"' | '`');
        if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && quoted {
            quote = Some(character);
        }
        let index = line.start.saturating_add(offset);
        let selected = selection.is_some_and(|((start_row, start_col), (end_row, end_col))| {
            if line.row < start_row || line.row > end_row {
                false
            } else if start_row == end_row {
                index >= start_col && index < end_col
            } else if line.row == start_row {
                index >= start_col
            } else if line.row == end_row {
                index < end_col
            } else {
                true
            }
        });
        let style = if selected {
            Style::default().fg(theme::TEXT).bg(theme::SELECTED)
        } else if code && quoted {
            Style::default().fg(theme::TEAL)
        } else if code && (character.is_ascii_digit() || "(){}[]".contains(character)) {
            Style::default().fg(theme::ACCENT)
        } else if slash_end.is_some_and(|end| index < end) {
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::TEXT)
        };
        if current_style.is_some_and(|existing| existing != style) {
            spans.push(Span::styled(
                std::mem::take(&mut current),
                current_style.unwrap_or_default(),
            ));
        }
        current_style = Some(style);
        current.push(character);
    }
    if !current.is_empty() {
        spans.push(Span::styled(current, current_style.unwrap_or_default()));
    }
    Line::from(spans)
}

pub fn char_index_to_byte(value: &str, char_index: usize) -> usize {
    value
        .char_indices()
        .nth(char_index)
        .map_or(value.len(), |(index, _)| index)
}

fn visual_cursor(
    text: &str,
    row: usize,
    col: usize,
    width: usize,
) -> (Vec<VisualLine>, usize, usize) {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut cursor_line = 0;
    let mut cursor_col = 0;
    for (index, logical) in text.split('\n').enumerate() {
        let (wrapped, ranges) = wrap_line(logical, width);
        let base = lines.len();
        for ((start, end), text) in ranges.iter().zip(wrapped) {
            lines.push(VisualLine {
                row: index,
                start: *start,
                end: *end,
                text,
            });
        }
        if index == row {
            let (line, column) = ranges
                .iter()
                .enumerate()
                .find_map(|(line, (start, end))| {
                    (*start..=*end)
                        .contains(&col)
                        .then_some((line, col.saturating_sub(*start)))
                })
                .or_else(|| {
                    ranges
                        .iter()
                        .enumerate()
                        .find(|(_, (start, _))| col < *start)
                        .map(|(line, _)| (line, 0))
                })
                .unwrap_or_else(|| {
                    let line = ranges.len().saturating_sub(1);
                    let end = ranges.get(line).map_or(0, |(_, end)| *end);
                    (line, end)
                });
            cursor_line = base + line;
            cursor_col = column;
        }
    }
    if lines.is_empty() {
        lines.push(VisualLine {
            row: 0,
            start: 0,
            end: 0,
            text: String::new(),
        });
    }
    (lines, cursor_line, cursor_col)
}

pub fn wrap_plain(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for logical in text.split('\n') {
        out.extend(wrap_line(logical, width).0);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrap_line(line: &str, width: usize) -> (Vec<String>, Vec<(usize, usize)>) {
    let width = width.max(1);
    let characters: Vec<char> = line.chars().collect();
    if characters.is_empty() {
        return (vec![String::new()], vec![(0, 0)]);
    }
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < characters.len() {
        let remaining = characters.len() - start;
        if remaining <= width {
            ranges.push((start, characters.len()));
            break;
        }
        let limit = start + width;
        let space = (start..limit)
            .rev()
            .find(|index| characters[*index].is_whitespace());
        if let Some(space) = space {
            if space == start {
                start += 1;
                continue;
            }
            ranges.push((start, space));
            start = space + 1;
        } else {
            ranges.push((start, limit));
            start = limit;
        }
    }
    let lines = ranges
        .iter()
        .map(|(start, end)| characters[*start..*end].iter().collect())
        .collect();
    (lines, ranges)
}

pub fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let width = width.max(4);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let word_len = word.chars().count();
            let line_len = line.chars().count();
            if !line.is_empty() && line_len + 1 + word_len > width {
                out.push(std::mem::take(&mut line));
            }
            if word_len > width {
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                let chars: Vec<char> = word.chars().collect();
                for chunk in chars.chunks(width) {
                    out.push(chunk.iter().collect());
                }
                continue;
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() || out.is_empty() {
            out.push(line);
        }
    }
    out
}

pub fn wrap_styled(lines: &[Line<'static>], width: usize) -> Vec<Line<'static>> {
    if width == 0 {
        return lines.to_vec();
    }
    let mut out = Vec::new();
    for line in lines {
        let mut chars: Vec<(char, Style)> = Vec::new();
        for span in &line.spans {
            for character in span.content.chars() {
                chars.push((character, span.style));
            }
        }
        if chars.is_empty() {
            out.push(Line::default());
            continue;
        }
        let mut index = 0;
        while index < chars.len() {
            while index < chars.len() && chars[index].0 == ' ' {
                index += 1;
            }
            if index >= chars.len() {
                break;
            }
            let mut end = (index + width).min(chars.len());
            if end < chars.len()
                && let Some(space) = chars[index..end]
                    .iter()
                    .rposition(|(character, _)| *character == ' ')
                && space > 0
            {
                end = index + space;
            }
            while end > index && chars[end - 1].0 == ' ' {
                end -= 1;
            }
            if end == index {
                end = (index + width).min(chars.len());
            }
            out.push(styled_line(&chars[index..end]));
            index = end;
            while index < chars.len() && chars[index].0 == ' ' {
                index += 1;
            }
        }
    }
    if out.is_empty() {
        out.push(Line::default());
    }
    out
}

fn styled_line(chars: &[(char, Style)]) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut current = String::new();
    let mut current_style: Option<Style> = None;
    for (character, style) in chars {
        if current_style.is_some_and(|existing| existing != *style) {
            spans.push(Span::styled(
                std::mem::take(&mut current),
                current_style.unwrap_or_default(),
            ));
        }
        current_style = Some(*style);
        current.push(*character);
    }
    if !current.is_empty() {
        spans.push(Span::styled(current, current_style.unwrap_or_default()));
    }
    Line::from(spans)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
    Muted,
}

pub fn draw_button(frame: &mut Frame, area: Rect, label: &str, kind: ButtonKind, enabled: bool) {
    let (border, background, foreground) = if enabled {
        match kind {
            ButtonKind::Primary => (theme::ACCENT, theme::ACCENT, theme::BACKDROP),
            ButtonKind::Secondary => (theme::BORDER, theme::PANEL_RAISED, theme::TEXT),
            ButtonKind::Danger => (theme::ERROR, theme::PANEL, theme::ERROR),
            ButtonKind::Muted => (theme::FAINT, theme::PANEL, theme::MUTED),
        }
    } else {
        (theme::FAINT, theme::PANEL, theme::FAINT)
    };
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(background));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let style = Style::default()
        .fg(foreground)
        .bg(background)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(
        Paragraph::new(Span::styled(label.to_owned(), style))
            .alignment(Alignment::Center)
            .style(Style::default().bg(background)),
        inner,
    );
}

pub fn draw_field_label(frame: &mut Frame, area: Rect, label: &str, focused: bool) {
    let style = Style::default()
        .fg(if focused { theme::ACCENT } else { theme::MUTED })
        .add_modifier(Modifier::BOLD);
    frame.render_widget(Paragraph::new(Span::styled(label.to_owned(), style)), area);
}

#[derive(Clone, Debug)]
pub struct PickerEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub struct FilePicker {
    pub cwd: PathBuf,
    pub entries: Vec<PickerEntry>,
    pub index: usize,
    pub scroll: usize,
}

impl FilePicker {
    pub fn new(start: &Path) -> Self {
        let mut picker = Self {
            cwd: start.to_path_buf(),
            entries: Vec::new(),
            index: 0,
            scroll: 0,
        };
        picker.reload();
        picker
    }

    pub fn reload(&mut self) {
        self.entries.clear();
        if let Some(parent) = self.cwd.parent() {
            self.entries.push(PickerEntry {
                path: parent.to_path_buf(),
                name: "..".to_owned(),
                is_dir: true,
            });
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        if let Ok(read_dir) = fs::read_dir(&self.cwd) {
            for entry in read_dir.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    dirs.push(PickerEntry {
                        path,
                        name,
                        is_dir: true,
                    });
                } else if file_type.is_file() && supported_lesson_file(&path) {
                    files.push(PickerEntry {
                        path,
                        name,
                        is_dir: false,
                    });
                }
                if dirs.len() + files.len() > 5000 {
                    break;
                }
            }
        }
        dirs.sort_by_key(|a| a.name.to_lowercase());
        files.sort_by_key(|a| a.name.to_lowercase());
        self.entries.extend(dirs);
        self.entries.extend(files);
        self.index = self.index.min(self.entries.len().saturating_sub(1));
        self.scroll = self.scroll.min(self.index);
    }

    pub fn move_up(&mut self) {
        if self.index > 0 {
            self.index -= 1;
        }
    }

    pub fn move_down(&mut self) {
        if self.index + 1 < self.entries.len() {
            self.index += 1;
        }
    }

    pub fn current(&self) -> Option<&PickerEntry> {
        self.entries.get(self.index)
    }

    pub fn enter_current(&mut self) -> Option<PathBuf> {
        let entry = self.current()?.clone();
        if entry.is_dir {
            self.cwd = entry.path;
            self.index = 0;
            self.scroll = 0;
            self.reload();
            None
        } else {
            Some(entry.path)
        }
    }

    pub fn keep_visible(&mut self, height: usize) {
        let height = height.max(1);
        if self.index < self.scroll {
            self.scroll = self.index;
        } else if self.index >= self.scroll + height {
            self.scroll = self.index + 1 - height;
        }
    }
}

pub fn supported_lesson_file(path: &Path) -> bool {
    crate::import::is_supported_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_command_lines_are_styled() {
        let line = VisualLine {
            row: 0,
            start: 0,
            end: 27,
            text: "/model deepseek-v4.1-flash".to_owned(),
        };
        let styled = styled_input_line(&line, None, Some(6), false);
        assert_eq!(styled.spans[0].content.as_ref(), "/model");
        assert_eq!(styled.spans[1].content.as_ref(), " deepseek-v4.1-flash");
        let plain = styled_input_line(
            &VisualLine {
                row: 1,
                start: 0,
                end: 13,
                text: "ordinary goal".to_owned(),
            },
            None,
            None,
            false,
        );
        assert_eq!(plain.spans.len(), 1);
    }

    #[test]
    fn text_input_edits_and_moves() {
        let mut input = TextInput::multiline("placeholder");
        input.insert('a');
        input.insert('b');
        input.insert('\n');
        input.insert('c');
        assert_eq!(input.text(), "ab\nc");
        input.move_up();
        assert_eq!((input.row, input.col), (0, 1));
        input.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        input.backspace();
        assert_eq!(input.text(), "a\nc");
        input.move_down();
        input.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        input.backspace();
        assert_eq!(input.text(), "ac");
    }

    #[test]
    fn wrapping_is_stable() {
        assert_eq!(wrap_plain("abcdef", 3), vec!["abc", "def"]);
        assert_eq!(wrap_plain("hello world", 7), vec!["hello", "world"]);
        assert_eq!(wrap_plain("abc def ghi", 8), vec!["abc def", "ghi"]);
        assert_eq!(wrap_words("one two three", 7), vec!["one two", "three"]);
        assert_eq!(wrap_plain("a\n\nb", 10), vec!["a", "", "b"]);
    }

    #[test]
    fn word_wrap_keeps_cursor_on_the_word() {
        let (lines, line, column) = visual_cursor("hello world", 0, 8, 7);
        let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(text, vec!["hello", "world"]);
        assert_eq!((line, column), (1, 2));
    }

    #[test]
    fn control_keys_move_and_delete_words() {
        let mut input = TextInput::single("");
        input.set_text("hello world");
        input.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
        assert_eq!((input.row, input.col), (0, 6));
        input.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL));
        assert_eq!(input.text(), "world");
        input.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        input.handle_key(KeyEvent::new(KeyCode::Delete, KeyModifiers::CONTROL));
        assert_eq!(input.text(), "");
    }

    #[test]
    fn terminal_ctrl_backspace_aliases_delete_words() {
        for key in ['h', 'w'] {
            let mut input = TextInput::single("");
            input.set_text("hello world");
            input.handle_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL));
            assert_eq!(input.text(), "hello ", "Ctrl+{key}");
        }
    }

    #[test]
    fn shift_selection_deletes_as_one_range() {
        let mut input = TextInput::single("");
        input.set_text("hello world");
        for _ in 0..5 {
            input.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        }
        assert_eq!(input.selection_range(), Some(((0, 6), (0, 11))));
        input.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(input.text(), "hello ");
        assert_eq!(input.selection_range(), None);
    }

    #[test]
    fn live_transcription_replaces_its_own_segment() {
        let mut input = TextInput::single("");
        input.set_text("hello ");
        let anchor = input.cursor();
        let length = input.replace_live(anchor, 0, "wor");
        assert_eq!(input.text(), "hello wor");
        input.replace_live(anchor, length, "world");
        assert_eq!(input.text(), "hello world");
        assert_eq!(input.cursor(), (0, 11));
    }

    #[test]
    fn mouse_points_map_to_text_positions() {
        let mut input = TextInput::multiline("");
        input.set_text("hello world");
        input.geometry = Some(InputGeometry {
            area: Rect::new(4, 2, 4, 2),
            scroll: 0,
            single_offset: 0,
            visual: vec![
                VisualLine {
                    row: 0,
                    start: 0,
                    end: 5,
                    text: "hello".to_owned(),
                },
                VisualLine {
                    row: 0,
                    start: 6,
                    end: 11,
                    text: "world".to_owned(),
                },
            ],
        });
        assert!(input.set_cursor_from_point(6, 2, false));
        assert_eq!((input.row, input.col), (0, 2));
        assert!(input.set_cursor_from_point(4, 3, true));
        assert_eq!(input.selection_range(), Some(((0, 2), (0, 6))));
    }

    #[test]
    fn styled_wrapping_keeps_text() {
        let lines = vec![Line::from(vec![
            Span::styled("hello ".to_owned(), Style::default().fg(theme::TEXT)),
            Span::styled("world".to_owned(), Style::default().fg(theme::ACCENT)),
        ])];
        let wrapped = wrap_styled(&lines, 7);
        let text = wrapped
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("hello"));
        assert!(text.contains("world"));
    }

    #[test]
    fn picker_shows_parent_first() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("lesson.md"), "x").unwrap();
        fs::write(dir.path().join("ignore.exe"), "x").unwrap();
        let picker = FilePicker::new(dir.path());
        assert_eq!(picker.entries[0].name, "..");
        assert!(picker.entries.iter().any(|entry| entry.name == "lesson.md"));
        assert!(
            !picker
                .entries
                .iter()
                .any(|entry| entry.name == "ignore.exe")
        );
    }
}

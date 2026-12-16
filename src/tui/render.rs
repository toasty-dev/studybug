use super::app::{
    Action, App, DeleteTarget, EFFORT_LEVELS, Focus, Hitbox, SLASH_COMMANDS, SettingsField, Tab,
    TreeRow, VisualCache, VisualMode,
};
use super::mascot;
use super::widgets::{
    ButtonKind, draw_button, draw_field_label, wrap_plain, wrap_styled, wrap_words,
};
use crate::graph;
use crate::graph::SubjectGraph;
use crate::lab::Operation;
use crate::markdown;
use crate::model::{LessonState, Phase};
use crate::store::short_time;
use crate::theme;
use crate::visuals;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, Gauge, Paragraph, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Sparkline,
};
use ratatui_image::StatefulImage;
use std::hash::{DefaultHasher, Hash, Hasher};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

impl App {
    pub fn render(&mut self, frame: &mut Frame) {
        self.hitboxes.clear();
        self.modal_hitboxes.clear();
        self.slider_rect = None;
        self.slider_bar_rect = None;
        self.library_list_rect = None;
        self.review_list_rect = None;
        self.map_list_rect = None;
        self.map_visual_rect = None;
        self.study_tree_rect = None;
        self.study_history_rect = None;
        self.cursor = None;
        let area = frame.area();
        frame.render_widget(
            Block::new().style(Style::default().bg(theme::BACKDROP)),
            area,
        );
        if area.width < 72 || area.height < 22 {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(
                        "StudyBug",
                        Style::default()
                            .fg(theme::ACCENT)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        "This view needs at least 72 by 22 characters.",
                        Style::default().fg(theme::MUTED),
                    )),
                ])
                .alignment(Alignment::Center),
                centered(area, area.width.min(60), 2),
            );
            return;
        }
        let chunks = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(area);
        self.render_header(frame, chunks[0]);
        self.render_tabs(frame, chunks[1]);
        match self.tab {
            Tab::Study => self.render_study(frame, chunks[2]),
            Tab::Library => self.render_library(frame, chunks[2]),
            Tab::Review => self.render_review(frame, chunks[2]),
            Tab::Map => self.render_map(frame, chunks[2]),
            Tab::Settings => self.render_settings(frame, chunks[2]),
        }
        self.render_footer(frame, chunks[3]);
        if self.busy {
            self.render_busy(frame, chunks[2]);
        }
        if self.picker.is_some() {
            self.render_picker(frame, area);
        }
        if self.confirm_finish {
            self.render_confirm(frame, area);
        }
        if let Some(target) = self.confirm_delete.clone() {
            self.render_confirm_delete(frame, area, &target);
        }
        if let Some(error) = self.session_error.clone() {
            self.render_error(frame, area, &error);
        }
        if let Some(preview) = self.diagram_preview.clone() {
            self.render_diagram_preview(frame, area, &preview);
        }
        if let Some(record) = self.history_preview.clone() {
            self.render_history_preview(frame, area, &record);
        }
        if let Some(help) = self.command_help.clone() {
            self.render_command_help(frame, area, &help);
        }
        if let Some(cursor) = self.cursor {
            frame.set_cursor_position(cursor);
        }
    }

    fn render_header(&mut self, frame: &mut Frame, area: Rect) {
        frame.render_widget(Block::new().style(Style::default().bg(theme::PANEL)), area);
        let left = Rect {
            x: area.x + 1,
            y: area.y,
            width: area.width.saturating_sub(2) / 2,
            height: 1,
        };
        let right = Rect {
            x: area.x + area.width / 2,
            y: area.y,
            width: (area.width / 2).saturating_sub(1),
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    "studybug",
                    Style::default()
                        .fg(theme::ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled("  learn by doing", Style::default().fg(theme::FAINT)),
            ]))
            .style(Style::default().bg(theme::PANEL)),
            left,
        );
        let provider_style = if self.tutor.is_some() {
            Style::default().fg(theme::MUTED)
        } else {
            Style::default().fg(theme::ERROR)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(self.provider_label(), provider_style))
                .alignment(Alignment::Right)
                .style(Style::default().bg(theme::PANEL)),
            right,
        );
    }

    fn render_tabs(&mut self, frame: &mut Frame, area: Rect) {
        frame.render_widget(
            Block::new().style(Style::default().bg(theme::BACKDROP)),
            area,
        );
        let mut x = area.x + 1;
        for tab in Tab::ALL {
            let label = format!(" {} ", tab.title());
            let width = u16::try_from(label.chars().count()).unwrap_or(1);
            if x + width > area.right() {
                break;
            }
            let rect = Rect {
                x,
                y: area.y,
                width,
                height: 1,
            };
            let style = if self.tab == tab {
                Style::default()
                    .fg(theme::BACKDROP)
                    .bg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::MUTED).bg(theme::PANEL)
            };
            frame.render_widget(
                Paragraph::new(Span::styled(label, style)).style(style),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::Tab(tab),
            });
            x += width + 1;
        }
    }

    fn render_footer(&mut self, frame: &mut Frame, area: Rect) {
        frame.render_widget(Block::new().style(Style::default().bg(theme::PANEL)), area);
        let message = self.toast.as_ref().map_or_else(
            || {
                if self.focus == Focus::Goal && self.goal.text().trim_start().starts_with('/') {
                    let body = self.goal.text();
                    let prefix = body.trim().trim_start_matches('/');
                    let prefix = prefix.split_whitespace().next().unwrap_or("");
                    let suggestions = SLASH_COMMANDS
                        .iter()
                        .filter(|(name, _)| name.starts_with(prefix))
                        .map(|(name, _)| format!("/{name}"))
                        .collect::<Vec<_>>()
                        .join("  ");
                    return if suggestions.is_empty() {
                        "Unknown command · /help".to_owned()
                    } else {
                        format!("{suggestions}  · Tab completes")
                    };
                }
                if let Some(text) = &self.dictation_live {
                    format!("Listening: {text}")
                } else if self.dictation_recorder.is_some() {
                    "Listening... press space again to stop".to_owned()
                } else if self.dictation_busy {
                    "Transcribing with Phonon...".to_owned()
                } else if self.busy && !self.busy_status.is_empty() {
                    self.busy_status.clone()
                } else {
                    self.store.root().display().to_string()
                }
            },
            |(message, _)| message.clone(),
        );
        let right = "ctrl+q quit";
        let width = area.width.saturating_sub(2) as usize;
        let text = fit_width(&message, width.saturating_sub(right.len() + 2));
        let pad = width.saturating_sub(text.width() + right.len() + 1);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(format!(" {text}"), Style::default().fg(theme::MUTED)),
                Span::raw(" ".repeat(pad)),
                Span::styled(right, Style::default().fg(theme::FAINT)),
            ]))
            .style(Style::default().bg(theme::PANEL)),
            area,
        );
    }

    fn render_mascot(&self, frame: &mut Frame, area: Rect) {
        let pose = mascot::for_view(
            self.busy,
            self.session_error.is_some(),
            self.view.as_ref().is_some_and(|view| view.done),
            self.view.as_ref().map(|view| view.phase),
            self.view
                .as_ref()
                .is_some_and(|view| view.question.is_some()),
        );
        let mascot = pose.mascot();
        let art_width = 10_u16;
        for (index, line) in mascot.art.iter().enumerate() {
            if area.y + index as u16 >= area.bottom() {
                break;
            }
            frame.render_widget(
                Paragraph::new(Span::styled(
                    *line,
                    Style::default().fg(theme::ACCENT).bg(theme::PANEL),
                )),
                Rect {
                    x: area.x + 1,
                    y: area.y + index as u16,
                    width: area.width.saturating_sub(1),
                    height: 1,
                },
            );
        }
        if area.width > art_width + 2 {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    fit_width(
                        mascot.prompt,
                        area.width.saturating_sub(art_width + 2) as usize,
                    ),
                    Style::default().fg(theme::TEAL).bg(theme::PANEL),
                )),
                Rect {
                    x: area.x + art_width,
                    y: area.y + 1,
                    width: area.width.saturating_sub(art_width),
                    height: 1,
                },
            );
        }
    }

    fn render_study(&mut self, frame: &mut Frame, area: Rect) {
        if self.view.as_ref().is_some_and(|v| v.lab.is_some()) {
            self.render_session(frame, area);
            return;
        }
        let chunks = Layout::horizontal([Constraint::Percentage(30), Constraint::Percentage(70)])
            .split(area);
        self.render_study_sidebar(frame, chunks[0]);
        let main = Rect {
            x: chunks[1].x + 1,
            y: chunks[1].y,
            width: chunks[1].width.saturating_sub(1),
            height: chunks[1].height,
        };
        if self.view.is_some() {
            self.render_session(frame, main);
        } else {
            self.render_intake(frame, main);
        }
    }

    fn render_study_sidebar(&mut self, frame: &mut Frame, area: Rect) {
        let rows =
            Layout::vertical([Constraint::Percentage(57), Constraint::Percentage(43)]).split(area);
        let can_delete = !self.tree_rows.is_empty() && self.session_tx.is_none();
        let tree_block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Line::from(vec![
                Span::styled(" Lessons ", Style::default().fg(theme::MUTED)),
                Span::styled(
                    " Delete ",
                    Style::default().fg(if can_delete {
                        theme::ERROR
                    } else {
                        theme::FAINT
                    }),
                ),
            ]))
            .style(Style::default().bg(theme::PANEL));
        let tree_inner = tree_block.inner(rows[0]);
        frame.render_widget(tree_block, rows[0]);
        if can_delete {
            self.hitboxes.push(Hitbox {
                rect: Rect {
                    x: rows[0].x + 10,
                    y: rows[0].y,
                    width: 8,
                    height: 1,
                },
                action: Action::DeleteSelected,
            });
        }
        self.study_tree_rect = Some(tree_inner);
        let height = tree_inner.height as usize;
        if height > 0 && !self.tree_rows.is_empty() {
            if self.study_tree_selected < self.study_tree_scroll {
                self.study_tree_scroll = self.study_tree_selected;
            } else if self.study_tree_selected >= self.study_tree_scroll + height {
                self.study_tree_scroll = self.study_tree_selected + 1 - height;
            }
        }
        for (index, row) in self
            .tree_rows
            .iter()
            .enumerate()
            .skip(self.study_tree_scroll)
            .take(height)
        {
            let y = tree_inner.y + (index - self.study_tree_scroll) as u16;
            let rect = Rect {
                x: tree_inner.x,
                y,
                width: tree_inner.width,
                height: 1,
            };
            let selected = index == self.study_tree_selected;
            let background = if selected {
                theme::SELECTED
            } else {
                theme::PANEL
            };
            let line = match row {
                TreeRow::Docker(env) => Line::styled(
                    format!("    └ Docker · {}", env.language),
                    Style::default().fg(theme::TEAL),
                ),
                TreeRow::Subject {
                    title, expanded, ..
                } => {
                    let arrow = if *expanded { "▾" } else { "▸" };
                    Line::from(Span::styled(
                        fit_width(&format!("{arrow} {title}"), tree_inner.width as usize),
                        Style::default().fg(if selected { theme::TEXT } else { theme::ACCENT }),
                    ))
                }
                TreeRow::Lesson { summary } => Line::from(Span::styled(
                    fit_width(&format!("  · {}", summary.title), tree_inner.width as usize),
                    Style::default().fg(if selected { theme::TEXT } else { theme::MUTED }),
                )),
            };
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(background)),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::StudyTreeRow(index),
            });
        }
        if self.tree_rows.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No lessons yet.",
                    Style::default().fg(theme::MUTED),
                )),
                tree_inner,
            );
        }

        let history_block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                " This session ",
                Style::default().fg(theme::MUTED),
            ))
            .style(Style::default().bg(theme::PANEL));
        let history_inner = history_block.inner(rows[1]);
        frame.render_widget(history_block, rows[1]);
        let history_area = if history_inner.height > 6 {
            let mascot_area = Rect {
                x: history_inner.x,
                y: history_inner.y,
                width: history_inner.width,
                height: 5,
            };
            self.render_mascot(frame, mascot_area);
            Rect {
                x: history_inner.x,
                y: history_inner.y + 5,
                width: history_inner.width,
                height: history_inner.height - 5,
            }
        } else {
            history_inner
        };
        self.study_history_rect = Some(history_area);
        let Some(view) = &self.view else {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No active conversation.",
                    Style::default().fg(theme::FAINT),
                )),
                history_area,
            );
            return;
        };
        if view.history.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No answers yet.",
                    Style::default().fg(theme::FAINT),
                )),
                history_area,
            );
            return;
        }
        let max_scroll = view.history.len().saturating_sub(1);
        self.study_history_scroll = self.study_history_scroll.min(max_scroll);
        let mut y = history_area.y;
        let mut index = self.study_history_scroll;
        while index < view.history.len() && y < history_area.bottom() {
            let item_y = y;
            let item = &view.history[index];
            let stage = match item.stage {
                crate::model::Stage::Measure => "Pretest",
                crate::model::Stage::Teach => "Teach",
                crate::model::Stage::Practice => "Practice",
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    fit_width(
                        &format!(
                            "#{} · {stage} · {}% · {}",
                            item.id,
                            item.confidence,
                            if item.correct { "correct" } else { "missed" }
                        ),
                        history_area.width as usize,
                    ),
                    Style::default().fg(if item.correct {
                        theme::SUCCESS
                    } else {
                        theme::ERROR
                    }),
                )),
                Rect {
                    x: history_area.x,
                    y,
                    width: history_area.width,
                    height: 1,
                },
            );
            y += 1;
            if y >= history_area.bottom() {
                break;
            }
            frame.render_widget(
                Paragraph::new(Span::styled(
                    fit_width(
                        &format!("  {}", item.prompt.replace('\n', " ")),
                        history_area.width as usize,
                    ),
                    Style::default().fg(theme::MUTED),
                )),
                Rect {
                    x: history_area.x,
                    y,
                    width: history_area.width,
                    height: 1,
                },
            );
            self.hitboxes.push(Hitbox {
                rect: Rect {
                    x: history_area.x,
                    y: item_y,
                    width: history_area.width,
                    height: y.saturating_sub(item_y).saturating_add(1).min(2),
                },
                action: Action::HistoryQuestion(index),
            });
            y += 1;
            index += 1;
        }
    }

    fn render_intake(&mut self, frame: &mut Frame, area: Rect) {
        let width = area.width.saturating_sub(4).min(92);
        let x = area.x + (area.width.saturating_sub(width)) / 2;
        let mut y = area.y + 1;
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    "Start a lesson",
                    Style::default()
                        .fg(theme::ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "   pretest first, then build",
                    Style::default().fg(theme::FAINT),
                ),
            ])),
            Rect {
                x,
                y,
                width,
                height: 1,
            },
        );
        y += 2;
        if y + 10 > area.bottom() {
            return;
        }
        draw_field_label(
            frame,
            Rect {
                x,
                y,
                width,
                height: 1,
            },
            "Goal",
            self.focus == Focus::Goal,
        );
        y += 1;
        self.render_named_input(
            frame,
            Focus::Goal,
            Rect {
                x,
                y,
                width,
                height: 6,
            },
        );
        y += 7;

        let attach_width = 15;
        draw_field_label(
            frame,
            Rect {
                x,
                y,
                width,
                height: 1,
            },
            "Attachments",
            false,
        );
        let attach_rect = Rect {
            x: x + width - attach_width,
            y,
            width: attach_width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                " + Attach files ",
                Style::default().fg(theme::TEAL).bg(theme::PANEL_RAISED),
            )),
            attach_rect,
        );
        self.hitboxes.push(Hitbox {
            rect: attach_rect,
            action: Action::AttachFiles,
        });
        y += 1;
        if self.attachments.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No files attached.",
                    Style::default().fg(theme::FAINT),
                )),
                Rect {
                    x,
                    y,
                    width,
                    height: 1,
                },
            );
            y += 1;
        } else {
            let max_rows = usize::from(area.bottom().saturating_sub(y).saturating_sub(7)).min(12);
            for (index, path) in self.attachments.iter().take(max_rows).enumerate() {
                let row = Rect {
                    x,
                    y,
                    width,
                    height: 1,
                };
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().to_string(),
                );
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        fit_width(&format!("  {name}"), width.saturating_sub(4) as usize),
                        Style::default().fg(theme::TEXT).bg(theme::PANEL),
                    )),
                    row,
                );
                let remove = Rect {
                    x: x + width - 3,
                    y,
                    width: 3,
                    height: 1,
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        " x ",
                        Style::default().fg(theme::ERROR).bg(theme::PANEL_RAISED),
                    )),
                    remove,
                );
                self.hitboxes.push(Hitbox {
                    rect: remove,
                    action: Action::RemoveAttachment(index),
                });
                y += 1;
            }
            if self.attachments.len() > max_rows {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!("  +{} more", self.attachments.len() - max_rows),
                        Style::default().fg(theme::MUTED),
                    )),
                    Rect {
                        x,
                        y,
                        width,
                        height: 1,
                    },
                );
                y += 1;
            }
        }
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Attached material shapes the plan and pace.",
                Style::default().fg(theme::FAINT),
            )),
            Rect {
                x,
                y,
                width,
                height: 1,
            },
        );
        y += 2;

        let subject_line = if let Some(subject) = &self.subject_override {
            format!("Subject: {subject}")
        } else {
            "Subject: chosen from your goal".to_owned()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                fit_width(&subject_line, width.saturating_sub(10) as usize),
                Style::default().fg(theme::ACCENT_SOFT),
            )),
            Rect {
                x,
                y,
                width: width.saturating_sub(10),
                height: 1,
            },
        );
        if self.subject_override.is_some() {
            let clear = Rect {
                x: x + width - 8,
                y,
                width: 8,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    " clear ",
                    Style::default().fg(theme::MUTED).bg(theme::PANEL_RAISED),
                )),
                clear,
            );
            self.hitboxes.push(Hitbox {
                rect: clear,
                action: Action::ClearSubjectOverride,
            });
        }
        y += 2;

        let start_enabled = self.tutor.is_some();
        self.button(
            frame,
            Rect {
                x,
                y,
                width: 26,
                height: 3,
            },
            "Start lesson",
            ButtonKind::Primary,
            start_enabled,
            Action::StartLesson,
        );
        let status_rect = Rect {
            x: x + 28,
            y: y + 1,
            width: width.saturating_sub(28),
            height: 1,
        };
        if self.tutor.is_some()
            && let Some(provider) = self
                .config
                .active()
                .filter(|provider| provider.is_configured())
        {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    fit_width(
                        &format!("Model: {} · {}", self.config.provider, provider.model),
                        status_rect.width as usize,
                    ),
                    Style::default().fg(theme::MUTED),
                )),
                status_rect,
            );
        } else {
            self.button(
                frame,
                Rect {
                    x: x + 28,
                    y,
                    width: 18,
                    height: 3,
                },
                "Settings",
                ButtonKind::Secondary,
                true,
                Action::OpenSettings,
            );
            if width > 52 {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        "No model provider configured.",
                        Style::default().fg(theme::ERROR),
                    )),
                    Rect {
                        x: x + 48,
                        y: y + 1,
                        width: width.saturating_sub(48),
                        height: 1,
                    },
                );
            }
        }
    }

    fn render_session(&mut self, frame: &mut Frame, area: Rect) {
        let Some(view) = self.view.clone() else {
            return;
        };
        let area = Rect {
            x: area.x + 1,
            y: area.y,
            width: area.width.saturating_sub(2),
            height: area.height,
        };
        if area.height < 8 || area.width < 30 {
            return;
        }
        if let Some((_, lab)) = &view.lab {
            let [title, work, console, buttons] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Min(4),
                Constraint::Length((area.height / 4).clamp(3, 8)),
                Constraint::Length(3),
            ])
            .areas(area);
            Self::render_session_title(frame, title, &view);
            let [lesson, editor] =
                Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
                    .areas(work);
            self.render_session_body(frame, lesson, &view);
            let focused = self.focus == Focus::Thinking;
            let cursor = self.thinking.render(frame, editor, focused);
            if focused {
                self.cursor = cursor;
            }
            self.hitboxes.push(Hitbox {
                rect: editor,
                action: Action::Focus(Focus::Thinking),
            });
            let (row, col) = self.thinking.cursor();
            frame.render_widget(
                Paragraph::new(format!(
                    " {} · {}:{} · Ctrl+S save ",
                    lab.language,
                    row + 1,
                    col + 1
                ))
                .style(Style::default().fg(theme::TEAL)),
                Rect::new(editor.x + 1, editor.y, editor.width.saturating_sub(2), 1),
            );
            let lines = wrap_plain(
                &self.lab_output,
                usize::from(console.width.saturating_sub(2)),
            );
            self.lab_scroll = self.lab_scroll.min(
                u16::try_from(lines.len())
                    .unwrap_or(u16::MAX)
                    .saturating_sub(console.height.saturating_sub(2)),
            );
            frame.render_widget(
                Paragraph::new(lines.join("\n"))
                    .scroll((self.lab_scroll, 0))
                    .block(
                        Block::bordered()
                            .title(" Output · PgUp/PgDn ")
                            .border_style(Style::default().fg(theme::BORDER)),
                    ),
                console,
            );
            let [run, docker, next, finish] =
                Layout::horizontal([Constraint::Ratio(1, 4); 4]).areas(buttons);
            let env = crate::lab::Environment::new(&view.lesson_path, &lab.language);
            let pending = self.docker_pending.contains(&env.name);
            self.button(
                frame,
                docker,
                if pending { "Docker ..." } else { "Docker" },
                ButtonKind::Secondary,
                true,
                Action::OpenDocker,
            );
            self.button(
                frame,
                run,
                "Run · F5",
                ButtonKind::Primary,
                !self.lab_running && !self.busy && !self.lab_load_failed && !pending,
                Action::RunLab,
            );
            self.button(
                frame,
                next,
                "Check",
                ButtonKind::Secondary,
                !self.busy,
                Action::Continue,
            );
            self.button(
                frame,
                finish,
                "Finish",
                ButtonKind::Secondary,
                !self.busy,
                Action::Finish,
            );
            return;
        }
        let has_question = view.question.is_some();
        let hint_height = if self.hint_text.is_some() { 2 } else { 0 };
        let prompt_lines = view.question.as_ref().map_or(0, |question| {
            limited_wrap(&question.prompt, area.width.saturating_sub(4) as usize, 4).len()
        });
        let option_lines: Vec<usize> = view.question.as_ref().map_or_else(Vec::new, |question| {
            question
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| {
                    limited_wrap(
                        &format!("{}. {}", index + 1, option),
                        area.width.saturating_sub(2) as usize,
                        3,
                    )
                    .len()
                })
                .collect()
        });
        let visual_height = view.question.as_ref().map_or(0, |question| {
            self.question_visual_height(question, area.width, area.height)
        });
        let formula_height = view.question.as_ref().map_or(0, |question| {
            if question.formulas.is_empty() {
                0
            } else {
                1 + question.formulas.iter().take(3).count() * 2
            }
        });
        let question_height = if has_question {
            let options_total: usize = option_lines.iter().map(|height| height + 1).sum();
            let content =
                u16::try_from(prompt_lines + 2 + formula_height + options_total).unwrap_or(24);
            content
                .saturating_add(visual_height)
                .saturating_add(u16::from(visual_height > 0))
        } else {
            0
        };
        let max_question = area.height.saturating_sub(12);
        let question_height = question_height.min(max_question);
        let thinking_max = area
            .height
            .saturating_sub(question_height)
            .saturating_sub(12)
            .clamp(3, 12);
        let thinking_height = if has_question {
            self.thinking
                .desired_height(area.width.saturating_sub(2) as usize, thinking_max)
        } else {
            3
        };
        let mut constraints = vec![
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
        ];
        if has_question {
            constraints.push(Constraint::Length(question_height));
        }
        if hint_height > 0 {
            constraints.push(Constraint::Length(hint_height));
        }
        if has_question {
            constraints.push(Constraint::Length(1));
            constraints.push(Constraint::Length(thinking_height));
        }
        constraints.push(Constraint::Length(3));
        let chunks = Layout::vertical(constraints).split(area);
        let mut index = 0;
        Self::render_session_title(frame, chunks[index], &view);
        index += 1;
        let pct = (view.progress * 100.0).round() as u16;
        frame.render_widget(
            Gauge::default()
                .ratio(f64::from(pct) / 100.0)
                .label(Span::styled(
                    format!("{pct}%"),
                    Style::default().fg(theme::TEXT),
                ))
                .gauge_style(
                    Style::default()
                        .bg(theme::PANEL_RAISED)
                        .fg(theme::ACCENT_SOFT),
                )
                .style(Style::default().bg(theme::BACKDROP)),
            chunks[index],
        );
        index += 1;
        self.render_session_body(frame, chunks[index], &view);
        index += 1;
        if has_question {
            self.render_question(frame, chunks[index], &view);
            index += 1;
        }
        if hint_height > 0 {
            self.render_hint(frame, chunks[index]);
            index += 1;
        }
        if has_question {
            self.render_slider(frame, chunks[index]);
            index += 1;
            let thinking_rect = chunks[index];
            let focused = self.focus == Focus::Thinking;
            let cursor = self.thinking.render(frame, thinking_rect, focused);
            if let Some(cursor) = cursor {
                self.cursor = Some(cursor);
            }
            self.hitboxes.push(Hitbox {
                rect: thinking_rect,
                action: Action::Focus(Focus::Thinking),
            });
            index += 1;
        }
        self.render_session_buttons(frame, chunks[index], &view);
    }

    fn render_session_title(frame: &mut Frame, area: Rect, view: &crate::session::SessionView) {
        let right = view.label.clone();
        let left = format!("{} · {}", view.subject, view.title);
        let width = area.width as usize;
        let left_width = width.saturating_sub(right.width() + 2);
        let left = fit_width(&left, left_width);
        let pad = width.saturating_sub(left.width() + right.width());
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(left, Style::default().fg(theme::TEXT)),
                Span::raw(" ".repeat(pad)),
                Span::styled(right, Style::default().fg(theme::ACCENT)),
            ])),
            area,
        );
    }

    fn render_session_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        view: &crate::session::SessionView,
    ) {
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        render_markdown_scrolled(
            frame,
            inner,
            &view.body,
            &mut self.body_scroll,
            theme::PANEL,
        );
    }

    fn question_visual_height(
        &self,
        question: &crate::model::QuestionSpec,
        width: u16,
        area_height: u16,
    ) -> u16 {
        if !question.has_visual() {
            return 0;
        }
        if self.image_picker.is_some() {
            let by_aspect = u16::try_from(u32::from(width) * 9 / 16).unwrap_or(12);
            by_aspect.clamp(6, 18).min(area_height / 2)
        } else {
            4
        }
    }

    fn render_question_visual(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        question: &crate::model::QuestionSpec,
    ) {
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                " Diagram ",
                Style::default().fg(theme::DIAGRAM_TEXT),
            ))
            .style(Style::default().bg(theme::DIAGRAM_BG));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.hitboxes.push(Hitbox {
            rect: area,
            action: Action::OpenQuestionDiagram,
        });
        if inner.width < 4 || inner.height == 0 {
            return;
        }
        let svg = match visuals::question_visual_svg(question) {
            Ok(Some(svg)) => svg,
            Ok(None) => return,
            Err(error) => {
                self.question_visual_cache = None;
                self.question_visual_error = Some(format!("{error:#}"));
                self.render_question_visual_fallback(frame, inner, question);
                return;
            }
        };
        if let Some(picker) = self.image_picker.clone() {
            let prepared = visuals::whiteboard_svg(&svg);
            let key = hash_text(&prepared);
            if self
                .question_visual_cache
                .as_ref()
                .is_none_or(|cache| cache.key != key)
            {
                match visuals::rasterize(&prepared) {
                    Ok(image) => {
                        let protocol = picker.new_resize_protocol(image);
                        self.question_visual_cache = Some(VisualCache { key, protocol });
                        self.question_visual_error = None;
                    }
                    Err(error) => {
                        self.question_visual_cache = None;
                        self.question_visual_error = Some(format!("{error:#}"));
                    }
                }
            }
            if let Some(cache) = self.question_visual_cache.as_mut() {
                frame.render_widget(Block::new().style(Style::default().bg(theme::PANEL)), inner);
                frame.render_stateful_widget(StatefulImage::default(), inner, &mut cache.protocol);
                return;
            }
        }
        self.render_question_visual_fallback(frame, inner, question);
    }

    fn render_question_visual_fallback(
        &self,
        frame: &mut Frame,
        area: Rect,
        question: &crate::model::QuestionSpec,
    ) {
        let text = if let Some(error) = &self.question_visual_error {
            format!("The diagram could not be rendered.\n{error}")
        } else if !question.visual_alt().trim().is_empty() {
            question.visual_alt().to_owned()
        } else {
            "This question has a diagram, but this terminal cannot display images.".to_owned()
        };
        frame.render_widget(
            Paragraph::new(text).style(
                Style::default()
                    .fg(theme::DIAGRAM_TEXT)
                    .bg(theme::DIAGRAM_BG),
            ),
            area,
        );
    }

    fn render_question(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        view: &crate::session::SessionView,
    ) {
        let Some(question) = view.question.as_ref() else {
            return;
        };
        if area.height == 0 {
            return;
        }
        let width = area.width as usize;
        let visual_height = self.question_visual_height(question, area.width, area.height);
        let mut y = area.y;
        if visual_height > 0 {
            let visual_rect = Rect {
                x: area.x,
                y,
                width: area.width,
                height: visual_height.min(area.height),
            };
            self.render_question_visual(frame, visual_rect, question);
            y = y.saturating_add(visual_rect.height).saturating_add(1);
        }
        let prompt_lines = limited_wrap(&question.prompt, width.saturating_sub(4), 4);
        let prompt_height = u16::try_from(prompt_lines.len() + 2).unwrap_or(4);
        let prompt_rect = Rect {
            x: area.x,
            y,
            width: area.width,
            height: prompt_height.min(area.bottom().saturating_sub(y)),
        };
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ACCENT_SOFT))
            .title(Span::styled(
                " Question ",
                Style::default().fg(theme::ACCENT_SOFT),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(prompt_rect);
        frame.render_widget(block, prompt_rect);
        frame.render_widget(
            Paragraph::new(
                prompt_lines
                    .into_iter()
                    .map(|line| Line::from(Span::styled(line, Style::default().fg(theme::TEXT))))
                    .collect::<Vec<_>>(),
            )
            .style(Style::default().bg(theme::PANEL)),
            inner,
        );
        let mut y = prompt_rect.bottom().saturating_add(1);
        if !question.formulas.is_empty() && y < area.bottom() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "Formulas",
                    Style::default()
                        .fg(theme::ACCENT)
                        .add_modifier(Modifier::BOLD),
                )),
                Rect {
                    x: area.x,
                    y,
                    width: area.width,
                    height: 1,
                },
            );
            y = y.saturating_add(1);
            for formula in question.formulas.iter().take(3) {
                if y + 2 > area.bottom() {
                    break;
                }
                let label = if formula.name.trim().is_empty() {
                    formula.expression.clone()
                } else {
                    format!("{} · {}", formula.name, formula.expression)
                };
                let label = limited_wrap(&label, width.saturating_sub(2), 1)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled("  ", Style::default().fg(theme::FAINT)),
                        Span::styled(
                            label,
                            Style::default()
                                .fg(theme::TEXT)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]))
                    .style(Style::default().bg(theme::PANEL)),
                    Rect {
                        x: area.x,
                        y,
                        width: area.width,
                        height: 1,
                    },
                );
                y = y.saturating_add(1);
                let why = limited_wrap(&formula.why, width.saturating_sub(4), 1)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        format!("    {why}"),
                        Style::default().fg(theme::MUTED),
                    ))
                    .style(Style::default().bg(theme::PANEL)),
                    Rect {
                        x: area.x,
                        y,
                        width: area.width,
                        height: 1,
                    },
                );
                y = y.saturating_add(1);
            }
        }
        for (index, option) in question.options.iter().enumerate() {
            if y >= area.bottom() {
                break;
            }
            let lines = limited_wrap(
                &format!("{}. {}", index + 1, option),
                width.saturating_sub(2),
                3,
            );
            let height = u16::try_from(lines.len()).unwrap_or(1);
            let rect = Rect {
                x: area.x,
                y,
                width: area.width,
                height,
            };
            let selected = self.selected_option == Some(index);
            let (background, foreground) = if selected {
                (theme::SELECTED, theme::TEXT)
            } else {
                (theme::PANEL, theme::MUTED)
            };
            frame.render_widget(
                Paragraph::new(
                    lines
                        .into_iter()
                        .map(|line| Line::from(Span::styled(line, Style::default().fg(foreground))))
                        .collect::<Vec<_>>(),
                )
                .style(Style::default().bg(background)),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::Option(index),
            });
            y = y.saturating_add(height).saturating_add(1);
        }
    }

    fn render_hint(&mut self, frame: &mut Frame, area: Rect) {
        let Some(hint) = &self.hint_text else {
            return;
        };
        let width = area.width.saturating_sub(2) as usize;
        let mut lines = limited_wrap(hint, width, 2);
        if lines.is_empty() {
            lines.push(String::new());
        }
        let mut spans = vec![Span::styled(
            if self.hint_remaining == 0 {
                "Hint  ".to_owned()
            } else {
                format!("Hint · {} more  ", self.hint_remaining)
            },
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        )];
        spans.push(Span::styled(
            lines.join(" "),
            Style::default().fg(theme::TEXT),
        ));
        frame.render_widget(
            Paragraph::new(Line::from(spans))
                .style(Style::default().bg(theme::PANEL_RAISED))
                .alignment(Alignment::Left),
            area,
        );
    }

    fn render_slider(&mut self, frame: &mut Frame, area: Rect) {
        if area.width < 20 {
            return;
        }
        let label_width = 11_u16;
        let percent_width = 5_u16;
        let bar_width = area.width.saturating_sub(label_width + percent_width + 3);
        let color = if self.confidence < 35 {
            theme::ERROR
        } else if self.confidence < 70 {
            theme::WARNING
        } else {
            theme::SUCCESS
        };
        let knob = if bar_width == 0 {
            0
        } else {
            (u32::from(self.confidence) * u32::from(bar_width.saturating_sub(1)) / 100) as u16
        };
        let filled = "█".repeat(knob as usize);
        let empty = "░".repeat(bar_width.saturating_sub(knob + 1) as usize);
        let bar_x = area.x + label_width + 1;
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("Confidence  ", Style::default().fg(theme::MUTED)),
                Span::styled(filled, Style::default().fg(color)),
                Span::styled("●", Style::default().fg(color)),
                Span::styled(empty, Style::default().fg(theme::FAINT)),
                Span::styled(
                    format!("  {:>3}%", self.confidence),
                    Style::default().fg(theme::TEXT),
                ),
            ])),
            area,
        );
        self.slider_rect = Some(area);
        self.slider_bar_rect = Some(Rect {
            x: bar_x,
            y: area.y,
            width: bar_width,
            height: 1,
        });
    }

    fn render_session_buttons(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        view: &crate::session::SessionView,
    ) {
        let gap = 1_u16;
        let three_width = area.width.saturating_sub(gap * 2) / 3;
        let three = |index: u16| Rect {
            x: area.x + index * (three_width + gap),
            y: area.y,
            width: three_width,
            height: 3,
        };
        let two_width = area.width.saturating_sub(gap) / 2;
        let two = |index: u16| Rect {
            x: area.x + index * (two_width + gap),
            y: area.y,
            width: two_width,
            height: 3,
        };
        if view.done {
            if view.next_lesson_title.is_some() {
                self.button(
                    frame,
                    three(0),
                    "Next lesson",
                    ButtonKind::Primary,
                    true,
                    Action::NextLesson,
                );
            } else {
                self.button(
                    frame,
                    three(0),
                    "New lesson",
                    ButtonKind::Primary,
                    true,
                    Action::NewLesson,
                );
            }
            self.button(
                frame,
                three(1),
                "Practice again",
                ButtonKind::Secondary,
                view.has_plan,
                Action::MorePractice,
            );
            self.button(
                frame,
                three(2),
                "Library",
                ButtonKind::Secondary,
                true,
                Action::Tab(Tab::Library),
            );
            return;
        }
        if view.question.is_some() {
            if view.phase == crate::model::Phase::Practice {
                self.button(
                    frame,
                    three(0),
                    "Submit",
                    ButtonKind::Primary,
                    self.selected_option.is_some() && !self.busy,
                    Action::Submit,
                );
                self.button(
                    frame,
                    three(1),
                    "Hint",
                    ButtonKind::Secondary,
                    view.hint_available && !self.busy,
                    Action::Hint,
                );
                self.button(
                    frame,
                    three(2),
                    "Finish",
                    ButtonKind::Muted,
                    !self.busy,
                    Action::Finish,
                );
            } else {
                self.button(
                    frame,
                    two(0),
                    "Submit",
                    ButtonKind::Primary,
                    self.selected_option.is_some() && !self.busy,
                    Action::Submit,
                );
                self.button(
                    frame,
                    two(1),
                    "Finish",
                    ButtonKind::Muted,
                    !self.busy,
                    Action::Finish,
                );
            }
        } else {
            self.button(
                frame,
                two(0),
                "Continue",
                ButtonKind::Primary,
                !self.busy,
                Action::Continue,
            );
            self.button(
                frame,
                two(1),
                "Finish",
                ButtonKind::Muted,
                !self.busy,
                Action::Finish,
            );
        }
    }

    fn render_library(&mut self, frame: &mut Frame, area: Rect) {
        let chunks = Layout::horizontal([Constraint::Percentage(36), Constraint::Percentage(64)])
            .split(area);
        let left = Rect {
            x: chunks[0].x,
            y: chunks[0].y,
            width: chunks[0].width.saturating_sub(1),
            height: chunks[0].height,
        };
        let right = chunks[1];
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(" Library ", Style::default().fg(theme::MUTED)))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(left);
        frame.render_widget(block, left);
        self.library_list_rect = Some(inner);
        let height = inner.height as usize;
        if height > 0 && !self.tree_rows.is_empty() {
            if self.library_selected < self.library_list_scroll {
                self.library_list_scroll = self.library_selected;
            } else if self.library_selected >= self.library_list_scroll + height {
                self.library_list_scroll = self.library_selected + 1 - height;
            }
        }
        for (index, row) in self
            .tree_rows
            .iter()
            .enumerate()
            .skip(self.library_list_scroll)
            .take(height)
        {
            let y = inner.y + (index - self.library_list_scroll) as u16;
            let rect = Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            };
            let selected = index == self.library_selected;
            let background = if selected {
                theme::SELECTED
            } else {
                theme::PANEL
            };
            let line = match row {
                TreeRow::Docker(env) => Line::styled(
                    format!("    └ Docker · {}", env.language),
                    Style::default().fg(theme::TEAL),
                ),
                TreeRow::Subject {
                    title,
                    expanded,
                    mastery,
                    ..
                } => {
                    let arrow = if *expanded { "▾" } else { "▸" };
                    let right = format!("{mastery:>3}%");
                    row_line(
                        &format!("{arrow} {title}"),
                        &right,
                        inner.width as usize,
                        if selected { theme::TEXT } else { theme::ACCENT },
                        if selected { theme::TEXT } else { theme::MUTED },
                    )
                }
                TreeRow::Lesson { summary } => {
                    let right = if summary.answers == 0 {
                        String::new()
                    } else {
                        format!("{}/{}", summary.correct, summary.answers)
                    };
                    row_line(
                        &format!("  · {}", summary.title),
                        &right,
                        inner.width as usize,
                        if selected { theme::TEXT } else { theme::MUTED },
                        theme::FAINT,
                    )
                }
            };
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(background)),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::TreeRow(index),
            });
        }
        if self.tree_rows.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No subjects yet.",
                    Style::default().fg(theme::MUTED),
                )),
                inner,
            );
        }
        let right_block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                format!(
                    " {} ",
                    fit_width(
                        &self.library_preview_title,
                        (right.width as usize).saturating_sub(4)
                    )
                ),
                Style::default().fg(theme::MUTED),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner_right = right_block.inner(right);
        frame.render_widget(right_block, right);
        let buttons_height = 3_u16;
        if inner_right.height > buttons_height + 1 {
            let body = Rect {
                x: inner_right.x,
                y: inner_right.y,
                width: inner_right.width,
                height: inner_right.height - buttons_height - 1,
            };
            if let Some(TreeRow::Docker(env)) = self.tree_rows.get(self.library_selected) {
                let pending = self.docker_pending.contains(&env.name);
                let status = self
                    .docker_status
                    .get(&env.name)
                    .map_or("Unknown", String::as_str);
                let can_pull = env
                    .image()
                    .is_ok_and(|image| !image.starts_with("studybug-lab-"));
                let text = format!("**Status:** {status}\n\n{}", self.library_preview);
                render_markdown_scrolled(
                    frame,
                    body,
                    &text,
                    &mut self.library_scroll,
                    theme::PANEL,
                );
                let buttons = Rect::new(
                    inner_right.x,
                    inner_right.bottom() - 3,
                    inner_right.width,
                    3,
                );
                let mut actions = vec![
                    ("Start", Operation::Start),
                    ("Stop", Operation::Stop),
                    ("Refresh", Operation::Status),
                ];
                if can_pull
                    && (status.starts_with("Error:")
                        || status == "Not created"
                        || status == "Deleted")
                {
                    actions.push(("Pull", Operation::Pull));
                }
                actions.push(("Delete", Operation::Delete));
                let count = actions.len() as u16;
                for (i, (label, op)) in actions.into_iter().enumerate() {
                    let width = buttons.width / count;
                    let rect = Rect::new(buttons.x + i as u16 * width, buttons.y, width, 3);
                    let kind = match op {
                        Operation::Start => ButtonKind::Primary,
                        Operation::Delete => ButtonKind::Danger,
                        _ => ButtonKind::Secondary,
                    };
                    self.button(frame, rect, label, kind, !pending, Action::Docker(op));
                }
                return;
            }
            render_markdown_scrolled(
                frame,
                body,
                &self.library_preview,
                &mut self.library_scroll,
                theme::PANEL,
            );
            let buttons = Rect {
                x: inner_right.x,
                y: inner_right.bottom() - buttons_height,
                width: inner_right.width,
                height: buttons_height,
            };
            let selected_lesson = self.selected_lesson_summary().is_some();
            let half = buttons.width.saturating_sub(1) / 2;
            if selected_lesson {
                self.button(
                    frame,
                    Rect {
                        x: buttons.x,
                        y: buttons.y,
                        width: half,
                        height: 3,
                    },
                    "Resume lesson",
                    ButtonKind::Primary,
                    true,
                    Action::ResumeLibrary,
                );
            } else {
                self.button(
                    frame,
                    Rect {
                        x: buttons.x,
                        y: buttons.y,
                        width: half,
                        height: 3,
                    },
                    "Study subject",
                    ButtonKind::Primary,
                    self.selected_subject_title().is_some(),
                    Action::StudyLibrary,
                );
            }
            self.button(
                frame,
                Rect {
                    x: buttons.x + half + 1,
                    y: buttons.y,
                    width: buttons.width.saturating_sub(half + 1),
                    height: 3,
                },
                "Refresh",
                ButtonKind::Secondary,
                true,
                Action::RefreshLibrary,
            );
        }
    }

    fn render_review(&mut self, frame: &mut Frame, area: Rect) {
        let chunks = Layout::horizontal([Constraint::Percentage(34), Constraint::Percentage(66)])
            .split(area);
        let left = Rect {
            x: chunks[0].x,
            y: chunks[0].y,
            width: chunks[0].width.saturating_sub(1),
            height: chunks[0].height,
        };
        let right = chunks[1];
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                " Sessions ",
                Style::default().fg(theme::MUTED),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(left);
        frame.render_widget(block, left);
        self.review_list_rect = Some(inner);
        let height = inner.height as usize;
        if height > 0 && !self.reviews.is_empty() {
            if self.review_selected < self.review_list_scroll {
                self.review_list_scroll = self.review_selected;
            } else if self.review_selected >= self.review_list_scroll + height {
                self.review_list_scroll = self.review_selected + 1 - height;
            }
        }
        for (index, summary) in self
            .reviews
            .iter()
            .enumerate()
            .skip(self.review_list_scroll)
            .take(height)
        {
            let y = inner.y + (index - self.review_list_scroll) as u16;
            let rect = Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            };
            let selected = index == self.review_selected;
            let background = if selected {
                theme::SELECTED
            } else {
                theme::PANEL
            };
            let date = short_time(&summary.updated);
            let date = date.split(' ').next().unwrap_or("");
            let score = if summary.answers == 0 {
                String::new()
            } else {
                format!("{}/{}", summary.correct, summary.answers)
            };
            let line = row_line(
                &format!("{date} · {}", summary.title),
                &score,
                inner.width as usize,
                if selected { theme::TEXT } else { theme::MUTED },
                theme::FAINT,
            );
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(background)),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::ReviewRow(index),
            });
        }
        if self.reviews.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No sessions yet.",
                    Style::default().fg(theme::MUTED),
                )),
                inner,
            );
        }
        let right_block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                " Session review ",
                Style::default().fg(theme::MUTED),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner_right = right_block.inner(right);
        frame.render_widget(right_block, right);
        let buttons_height = 3_u16;
        if inner_right.height > buttons_height + 6 {
            let spark_label = Rect {
                x: inner_right.x,
                y: inner_right.y,
                width: inner_right.width,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "Confidence across answers",
                    Style::default().fg(theme::FAINT),
                )),
                spark_label,
            );
            let spark_area = Rect {
                x: inner_right.x,
                y: inner_right.y + 1,
                width: inner_right.width,
                height: 3,
            };
            if !self.review_confidences.is_empty() {
                let data = self.review_confidences.clone();
                frame.render_widget(
                    Sparkline::default()
                        .data(data)
                        .max(100)
                        .style(Style::default().fg(theme::TEAL)),
                    spark_area,
                );
            }
            let body = Rect {
                x: inner_right.x,
                y: inner_right.y + 5,
                width: inner_right.width,
                height: inner_right.height.saturating_sub(buttons_height + 6),
            };
            render_markdown_scrolled(
                frame,
                body,
                &self.review_detail,
                &mut self.review_scroll,
                theme::PANEL,
            );
            let buttons = Rect {
                x: inner_right.x,
                y: inner_right.bottom() - buttons_height,
                width: inner_right.width,
                height: buttons_height,
            };
            let half = buttons.width.saturating_sub(1) / 2;
            self.button(
                frame,
                Rect {
                    x: buttons.x,
                    y: buttons.y,
                    width: half,
                    height: 3,
                },
                "Resume",
                ButtonKind::Primary,
                !self.reviews.is_empty(),
                Action::ResumeReview,
            );
            self.button(
                frame,
                Rect {
                    x: buttons.x + half + 1,
                    y: buttons.y,
                    width: buttons.width.saturating_sub(half + 1),
                    height: 3,
                },
                "Refresh",
                ButtonKind::Secondary,
                true,
                Action::RefreshReview,
            );
        }
    }

    fn render_map(&mut self, frame: &mut Frame, area: Rect) {
        let chunks = Layout::horizontal([Constraint::Percentage(30), Constraint::Percentage(70)])
            .split(area);
        let left = Rect {
            x: chunks[0].x,
            y: chunks[0].y,
            width: chunks[0].width.saturating_sub(1),
            height: chunks[0].height,
        };
        let right = chunks[1];
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                " Subjects ",
                Style::default().fg(theme::MUTED),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(left);
        frame.render_widget(block, left);
        self.map_list_rect = Some(inner);
        for (index, node) in self.graph.nodes.iter().enumerate() {
            let y = inner.y + index as u16;
            if y >= inner.bottom() {
                break;
            }
            let rect = Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            };
            let selected = index == self.map_selected;
            let background = if selected {
                theme::SELECTED
            } else {
                theme::PANEL
            };
            let bar = graph::mastery_bar(node.progress.mastery, 6);
            let line = row_line(
                &format!(
                    "{} {}",
                    fit_width(&node.title, (inner.width as usize).saturating_sub(9)),
                    bar
                ),
                "",
                inner.width as usize,
                if selected { theme::TEXT } else { theme::MUTED },
                theme::FAINT,
            );
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(background)),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::MapRow(index),
            });
        }
        if self.graph.nodes.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "No subjects yet.",
                    Style::default().fg(theme::MUTED),
                )),
                inner,
            );
        }
        let right_block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(
                " Visual map ",
                Style::default().fg(theme::MUTED),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner_right = right_block.inner(right);
        frame.render_widget(right_block, right);
        if inner_right.height > 8 {
            let rows = Layout::vertical([
                Constraint::Length(1),
                Constraint::Percentage(55),
                Constraint::Min(5),
                Constraint::Length(3),
            ])
            .split(inner_right);
            self.render_visual_modes(frame, rows[0]);
            self.render_map_visual(frame, rows[1]);
            render_markdown_scrolled(
                frame,
                rows[2],
                &self.map_detail,
                &mut self.map_scroll,
                theme::PANEL,
            );
            let buttons = rows[3];
            let half = buttons.width.saturating_sub(1) / 2;
            self.button(
                frame,
                Rect {
                    x: buttons.x,
                    y: buttons.y,
                    width: half,
                    height: 3,
                },
                "Study subject",
                ButtonKind::Primary,
                !self.graph.nodes.is_empty(),
                Action::StudyMapSubject,
            );
            self.button(
                frame,
                Rect {
                    x: buttons.x + half + 1,
                    y: buttons.y,
                    width: buttons.width.saturating_sub(half + 1),
                    height: 3,
                },
                "Refresh",
                ButtonKind::Secondary,
                true,
                Action::RefreshMap,
            );
        }
    }

    fn render_visual_modes(&mut self, frame: &mut Frame, area: Rect) {
        let chips = [
            (" Lesson flow ", VisualMode::Lesson),
            (" Subject graph ", VisualMode::Subjects),
        ];
        let mut x = area.x;
        for (label, mode) in chips {
            let width = u16::try_from(label.chars().count()).unwrap_or(1);
            if x + width > area.right() {
                break;
            }
            let rect = Rect {
                x,
                y: area.y,
                width,
                height: 1,
            };
            let style = if self.visual_mode == mode {
                Style::default()
                    .fg(theme::ACCENT)
                    .bg(theme::SELECTED)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::TEAL).bg(theme::PANEL)
            };
            frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::VisualMode(mode),
            });
            x = x.saturating_add(width + 1);
        }
        if let Some(picker) = &self.image_picker {
            let mode = format!("{:?}", picker.protocol_type()).to_lowercase();
            frame.render_widget(
                Paragraph::new(Span::styled(
                    format!("{mode} images"),
                    Style::default().fg(theme::FAINT),
                ))
                .alignment(Alignment::Right),
                area,
            );
        }
    }

    fn render_map_visual(&mut self, frame: &mut Frame, area: Rect) {
        let title = match self.visual_mode {
            VisualMode::Lesson => "Lesson flow",
            VisualMode::Subjects => "Subject graph",
        };
        let title = format!(" {title} · {:.0}% ", self.map_zoom * 100.0);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::BORDER))
            .title(Span::styled(title, Style::default().fg(theme::TEXT)))
            .style(Style::default().bg(theme::BACKDROP));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.map_visual_rect = Some(inner);
        if inner.width < 4 || inner.height < 3 {
            return;
        }
        frame.render_widget(
            Block::new().style(Style::default().bg(theme::BACKDROP)),
            inner,
        );
        let map = match self.visual_mode {
            VisualMode::Lesson => lesson_map_canvas(&self.map_lessons),
            VisualMode::Subjects => {
                subject_map_canvas(&self.graph, self.graph.nodes.get(self.map_selected))
            }
        };
        if map.cards.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    if self.visual_mode == VisualMode::Lesson {
                        "No lessons yet."
                    } else {
                        "No subjects yet."
                    },
                    Style::default().fg(theme::MUTED),
                ))
                .style(Style::default().bg(theme::BACKDROP)),
                inner,
            );
            return;
        }
        if (self.map_zoom - 1.0).abs() < f32::EPSILON
            && self.map_pan.0.abs() < f32::EPSILON
            && self.map_pan.1.abs() < f32::EPSILON
            && let Some((zoom, pan)) = fit_map(&map.cards, inner)
        {
            self.map_zoom = zoom;
            self.map_pan = pan;
        }
        let zoom = self.map_zoom.max(0.5);
        let pan = self.map_pan;
        {
            let buffer = frame.buffer_mut();
            for connector in &map.connectors {
                let Some((x1, y1)) =
                    map_center_screen(&map.cards[connector.from], inner, zoom, pan)
                else {
                    continue;
                };
                let Some((x2, y2)) = map_center_screen(&map.cards[connector.to], inner, zoom, pan)
                else {
                    continue;
                };
                draw_map_line(buffer, inner, x1, y1, x2, y2);
                if !connector.label.is_empty() {
                    let mx = i32::midpoint(x1, x2);
                    let my = i32::midpoint(y1, y2);
                    if mx >= i32::from(inner.x)
                        && mx < i32::from(inner.right())
                        && my >= i32::from(inner.y)
                        && my < i32::from(inner.bottom())
                    {
                        let max = usize::from(inner.right().saturating_sub(mx as u16)).min(20);
                        buffer.set_stringn(
                            mx as u16,
                            my as u16,
                            truncate_label(&connector.label, max),
                            max,
                            Style::default().fg(theme::MUTED).bg(theme::BACKDROP),
                        );
                    }
                }
            }
        }
        for card in &map.cards {
            let Some(rect) = map_card_screen(card, inner, zoom, pan) else {
                continue;
            };
            let focused = match &card.action {
                Action::MapLesson(id) => self.map_focus_lesson.as_deref() == Some(id.as_str()),
                Action::MapSubject(index) => *index == self.map_selected,
                _ => false,
            };
            frame.render_widget(Clear, rect);
            let node = Block::new()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(if focused {
                    theme::ACCENT
                } else {
                    theme::BORDER
                }))
                .style(Style::default().bg(theme::PANEL));
            let node_inner = node.inner(rect);
            frame.render_widget(node, rect);
            if node_inner.width < 2 || node_inner.height == 0 {
                continue;
            }
            let width = usize::from(node_inner.width);
            let mut lines = Vec::new();
            for line in wrap_words(&card.title, width).into_iter().take(2) {
                lines.push(Line::from(Span::styled(
                    line,
                    Style::default()
                        .fg(theme::TEXT)
                        .add_modifier(Modifier::BOLD),
                )));
            }
            for line in wrap_words(&card.subtitle, width).into_iter().take(1) {
                lines.push(Line::from(Span::styled(
                    line,
                    Style::default().fg(card.color),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines).style(Style::default().bg(theme::PANEL)),
                node_inner,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: card.action.clone(),
            });
        }
    }

    fn render_effort_slider(&mut self, frame: &mut Frame, area: Rect, focused: bool) {
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(if focused {
                theme::ACCENT
            } else {
                theme::BORDER
            }))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let count = EFFORT_LEVELS.len() as u16;
        let widths = inner.width / count;
        if widths == 0 {
            return;
        }
        for (index, label) in EFFORT_LEVELS.iter().enumerate() {
            let index = u16::try_from(index).unwrap_or(0);
            let x = inner.x + index * widths;
            let rect = Rect {
                x,
                y: inner.y,
                width: if index + 1 == count {
                    inner.right().saturating_sub(x)
                } else {
                    widths
                },
                height: 1,
            };
            let selected = usize::from(index) == self.settings.effort_index;
            let style = if selected {
                Style::default()
                    .fg(theme::BACKDROP)
                    .bg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::MUTED).bg(theme::PANEL)
            };
            frame.render_widget(
                Paragraph::new(Span::styled(format!(" {label} "), style))
                    .alignment(Alignment::Center),
                rect,
            );
            self.hitboxes.push(Hitbox {
                rect,
                action: Action::EffortSet(usize::from(index)),
            });
        }
    }

    fn render_dictation_toggle(&mut self, frame: &mut Frame, area: Rect, focused: bool) {
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(if focused {
                theme::ACCENT
            } else {
                theme::BORDER
            }))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let label = if self.settings.dictation_enabled {
            " On "
        } else {
            " Off "
        };
        let style = if self.settings.dictation_enabled {
            Style::default()
                .fg(theme::BACKDROP)
                .bg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::MUTED).bg(theme::PANEL_RAISED)
        };
        let width = u16::try_from(label.chars().count()).unwrap_or(4) + 2;
        let rect = Rect {
            x: inner.x,
            y: inner.y,
            width: width.min(inner.width),
            height: inner.height,
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        self.hitboxes.push(Hitbox {
            rect,
            action: Action::ToggleDictation,
        });
    }

    fn render_settings(&mut self, frame: &mut Frame, area: Rect) {
        let width = area.width.saturating_sub(4).min(92);
        let x = area.x + (area.width.saturating_sub(width)) / 2;
        let top = Rect {
            x,
            y: area.y,
            width,
            height: 3,
        };
        let third = width.saturating_sub(2) / 3;
        self.button(
            frame,
            Rect {
                x,
                y: top.y,
                width: third,
                height: 3,
            },
            "Save",
            ButtonKind::Primary,
            true,
            Action::SettingsSave,
        );
        self.button(
            frame,
            Rect {
                x: x + third + 1,
                y: top.y,
                width: third,
                height: 3,
            },
            "Test connection",
            ButtonKind::Secondary,
            true,
            Action::SettingsTest,
        );
        self.button(
            frame,
            Rect {
                x: x + 2 * (third + 1),
                y: top.y,
                width: width.saturating_sub(2 * (third + 1)),
                height: 3,
            },
            "Clear stored key",
            ButtonKind::Danger,
            self.secrets.has_key(self.settings.provider.text().trim()),
            Action::SettingsClearKey,
        );
        let status_rect = Rect {
            x,
            y: area.y + 3,
            width,
            height: 1,
        };
        let status_style = if self.settings_ok {
            Style::default().fg(theme::TEAL)
        } else {
            Style::default().fg(theme::ERROR)
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                fit_width(&self.settings_status, width as usize),
                status_style,
            )),
            status_rect,
        );
        let fields_area = Rect {
            x,
            y: area.y + 5,
            width,
            height: area.height.saturating_sub(5),
        };
        if fields_area.height < 4 {
            return;
        }
        if self.settings_total_height > 0 {
            self.settings_scroll = self.settings_scroll.min(
                self.settings_total_height
                    .saturating_sub(fields_area.height as usize),
            );
        }
        let provider = self.settings.provider.text().trim().to_owned();
        self.settings.api_key.placeholder = if self.secrets.has_key(&provider) {
            "stored key · blank keeps it".to_owned()
        } else {
            let env = self.settings.key_env.text().trim().to_owned();
            let key_file = self.settings.key_file.text().trim().to_owned();
            if !env.is_empty() && std::env::var(&env).is_ok() {
                format!("using {env}")
            } else if !key_file.is_empty() {
                "using key file".to_owned()
            } else {
                "not set".to_owned()
            }
        };
        let mut y =
            i32::from(fields_area.y) - i32::try_from(self.settings_scroll).unwrap_or(i32::MAX);
        let mut chip_x = x;
        let start_y = y;
        for name in self.provider_names() {
            let label = format!(
                " {} ",
                fit_width(&name, usize::from(width.saturating_sub(4)))
            );
            let size = u16::try_from(label.width()).unwrap_or(width);
            if chip_x + size > x + width - 1 {
                y += 1;
                chip_x = x;
            }
            if y >= i32::from(fields_area.y) && y < i32::from(fields_area.bottom()) {
                let rect = Rect::new(chip_x, y as u16, size, 1);
                let style = if name == provider {
                    Style::default()
                        .fg(theme::ACCENT)
                        .bg(theme::SELECTED)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme::TEAL).bg(theme::PANEL)
                };
                frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
                self.hitboxes.push(Hitbox {
                    rect,
                    action: Action::LoadProvider(name),
                });
            }
            chip_x += size + 1;
        }
        y += 2;
        self.provider_rows = usize::try_from(y - start_y).unwrap_or(0);
        for (index, field) in SettingsField::ALL.into_iter().enumerate() {
            let wide = field == SettingsField::Mcp;
            let field_width = if wide { width - 1 } else { (width - 3) / 2 };
            let field_x = if index % 2 == 0 {
                x
            } else {
                x + field_width + 2
            };
            let height = if wide { 7 } else { 3 };
            let label = match field {
                SettingsField::Provider => "Provider  ↑ ↓",
                SettingsField::Model => "Model ID",
                SettingsField::ApiKey => "API key · stored locally",
                SettingsField::Effort => "Reasoning effort",
                SettingsField::BaseUrl => "Endpoint · base URL",
                SettingsField::Kind => "API style · openai / anthropic",
                SettingsField::KeyEnv => "API key environment variable",
                SettingsField::KeyFile => "API key file · optional",
                SettingsField::Workspace => "Workspace",
                SettingsField::Dictation => "Voice dictation",
                SettingsField::Mcp => "MCP servers · JSON",
            };
            let focused = self.focus == Focus::Setting(field);
            if y >= i32::from(fields_area.y) && y < i32::from(fields_area.bottom()) {
                draw_field_label(
                    frame,
                    Rect::new(field_x, y as u16, field_width, 1),
                    label,
                    focused,
                );
            }
            if y + 1 >= i32::from(fields_area.y)
                && y + 1 + i32::from(height) <= i32::from(fields_area.bottom())
            {
                let rect = Rect::new(field_x, (y + 1) as u16, field_width, height);
                if field == SettingsField::Effort {
                    self.render_effort_slider(frame, rect, focused);
                } else if field == SettingsField::Dictation {
                    self.render_dictation_toggle(frame, rect, focused);
                } else if let Some(input) = self.settings.field_mut(field) {
                    let cursor = input.render(frame, rect, focused);
                    if focused {
                        self.cursor = cursor;
                    }
                    self.hitboxes.push(Hitbox {
                        rect,
                        action: Action::Focus(Focus::Setting(field)),
                    });
                }
            }
            if index % 2 == 1 || wide {
                y += i32::from(height) + 1;
            }
        }
        y += 1;
        let mut total = usize::try_from(y - start_y).unwrap_or(0);
        let profile_title_y = y;
        if profile_title_y >= i32::from(fields_area.y)
            && profile_title_y < i32::from(fields_area.bottom())
        {
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(
                        "Learner model",
                        Style::default()
                            .fg(theme::ACCENT)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        "  accumulated across sessions",
                        Style::default().fg(theme::FAINT),
                    ),
                ])),
                Rect {
                    x,
                    y: profile_title_y as u16,
                    width,
                    height: 1,
                },
            );
        }
        total += 1;
        let profile_lines = markdown_lines(&self.reasoning_preview, width as usize);
        let visible_start = i32::from(fields_area.y);
        let visible_end = i32::from(fields_area.bottom());
        for (index, line) in profile_lines.iter().enumerate() {
            let line_y = profile_title_y + 1 + i32::try_from(index).unwrap_or(i32::MAX);
            if line_y >= visible_start && line_y < visible_end {
                frame.render_widget(
                    Paragraph::new(line.clone()).style(Style::default().bg(theme::BACKDROP)),
                    Rect {
                        x,
                        y: line_y as u16,
                        width,
                        height: 1,
                    },
                );
            }
        }
        total += profile_lines.len();
        total += 1;
        let config_y =
            profile_title_y + 1 + i32::try_from(profile_lines.len()).unwrap_or(i32::MAX) + 1;
        if config_y >= i32::from(fields_area.y) && config_y < i32::from(fields_area.bottom()) {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    fit_width(
                        &format!("Config: {}", self.paths.config_file.display()),
                        width as usize,
                    ),
                    Style::default().fg(theme::FAINT),
                )),
                Rect {
                    x,
                    y: config_y as u16,
                    width,
                    height: 1,
                },
            );
        }
        self.settings_total_height = total;
        if total > fields_area.height as usize {
            let mut state = ScrollbarState::new(total)
                .position(self.settings_scroll)
                .viewport_content_length(fields_area.height as usize);
            frame.render_stateful_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .style(Style::default().fg(theme::FAINT))
                    .thumb_style(Style::default().fg(theme::ACCENT_SOFT))
                    .track_style(Style::default().fg(theme::PANEL)),
                Rect {
                    x: fields_area.x + fields_area.width - 1,
                    y: fields_area.y,
                    width: 1,
                    height: fields_area.height,
                },
                &mut state,
            );
        }
    }

    fn render_picker(&mut self, frame: &mut Frame, area: Rect) {
        let width = area.width.saturating_sub(4).min(88);
        let height = area.height.saturating_sub(4).min(22);
        let rect = centered(area, width, height);
        let list_height = height.saturating_sub(4 + 3);
        if let Some(picker) = self.picker.as_mut() {
            picker.keep_visible(list_height as usize);
        }
        let Some(picker) = self.picker.clone() else {
            return;
        };
        let picker = &picker;
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ACCENT))
            .title(Span::styled(
                " Choose a lesson file ",
                Style::default().fg(theme::ACCENT),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if inner.height < 5 {
            return;
        }
        let path_rect = Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                fit_width(&picker.cwd.display().to_string(), inner.width as usize),
                Style::default().fg(theme::MUTED),
            )),
            path_rect,
        );
        let buttons_height = 3_u16;
        let list_height = inner.height.saturating_sub(1 + buttons_height);
        for (index, entry) in picker
            .entries
            .iter()
            .enumerate()
            .skip(picker.scroll)
            .take(list_height as usize)
        {
            let y = inner.y + 1 + (index - picker.scroll) as u16;
            let row = Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            };
            let selected = index == picker.index;
            let background = if selected {
                theme::SELECTED
            } else {
                theme::PANEL
            };
            let prefix = if entry.is_dir { "▸ " } else { "  " };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    fit_width(&format!("{prefix}{}", entry.name), row.width as usize),
                    Style::default()
                        .fg(if entry.is_dir {
                            theme::ACCENT_SOFT
                        } else {
                            theme::TEXT
                        })
                        .bg(background),
                )),
                row,
            );
            self.modal_hitboxes.push(Hitbox {
                rect: row,
                action: Action::PickerEntry(index),
            });
        }
        let buttons_y = inner.bottom() - buttons_height;
        let half = inner.width.saturating_sub(1) / 2;
        let can_use = picker.current().is_some_and(|entry| !entry.is_dir);
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: buttons_y,
                width: half,
                height: 3,
            },
            "Use file",
            ButtonKind::Primary,
            can_use,
            Action::PickerConfirm,
        );
        self.modal_button(
            frame,
            Rect {
                x: inner.x + half + 1,
                y: buttons_y,
                width: inner.width.saturating_sub(half + 1),
                height: 3,
            },
            "Cancel",
            ButtonKind::Secondary,
            true,
            Action::PickerCancel,
        );
    }

    fn render_diagram_preview(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        preview: &super::app::DiagramPreview,
    ) {
        let rect = centered(
            area,
            area.width.saturating_sub(8).min(150),
            area.height.saturating_sub(6).min(60),
        );
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::DIAGRAM_TEXT))
            .title(Span::styled(
                format!(" {} · {:.0}% ", preview.title, preview.zoom * 100.0),
                Style::default().fg(theme::DIAGRAM_TEXT),
            ))
            .style(Style::default().bg(theme::DIAGRAM_BG));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if inner.width < 4 || inner.height < 5 {
            return;
        }
        let image_area = Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: inner.height.saturating_sub(4),
        };
        let prepared = visuals::whiteboard_svg(&preview.svg);
        let mut rendered = false;
        if let Some(row) = preview.rows.get(preview.selected) {
            let toggle = if self.image_picker.is_some() {
                if preview.table { "T graph" } else { "T table" }
            } else {
                ""
            };
            frame.render_widget(
                Paragraph::new(format!(
                    "← {} / {} →  {toggle}  {row}",
                    preview.selected + 1,
                    preview.rows.len()
                ))
                .style(
                    Style::default()
                        .fg(theme::DIAGRAM_TEXT)
                        .bg(theme::DIAGRAM_BG),
                ),
                Rect::new(inner.x, image_area.bottom(), inner.width, 1),
            );
        }
        if preview.table && !preview.rows.is_empty() {
            let height = usize::from(image_area.height.saturating_sub(1));
            let start = preview
                .selected
                .saturating_sub(height / 2)
                .min(preview.rows.len().saturating_sub(height));
            let mut lines = vec![Line::from(preview.alt.clone())];
            for (i, row) in preview.rows.iter().enumerate().skip(start).take(height) {
                lines.push(if i == preview.selected {
                    Line::styled(
                        format!("▶ {row}"),
                        Style::default().add_modifier(Modifier::BOLD),
                    )
                } else {
                    Line::from(format!("  {row}"))
                });
            }
            frame.render_widget(
                Paragraph::new(lines).style(
                    Style::default()
                        .fg(theme::DIAGRAM_TEXT)
                        .bg(theme::DIAGRAM_BG),
                ),
                image_area,
            );
            rendered = true;
        } else if let Some(picker) = self.image_picker.clone() {
            let key = hash_text(&format!("{prepared}:{:.3}", preview.zoom));
            if self
                .diagram_preview_cache
                .as_ref()
                .is_none_or(|cache| cache.key != key)
            {
                match visuals::rasterize_zoomed(&prepared, preview.zoom) {
                    Ok(image) => {
                        let protocol = picker.new_resize_protocol(image);
                        self.diagram_preview_cache = Some(VisualCache { key, protocol });
                        self.diagram_preview_error = None;
                    }
                    Err(error) => {
                        self.diagram_preview_cache = None;
                        self.diagram_preview_error = Some(format!("{error:#}"));
                    }
                }
            }
            if let Some(cache) = self.diagram_preview_cache.as_mut() {
                frame.render_widget(
                    Block::new().style(Style::default().bg(theme::DIAGRAM_BG)),
                    image_area,
                );
                frame.render_stateful_widget(
                    StatefulImage::default(),
                    image_area,
                    &mut cache.protocol,
                );
                rendered = true;
            }
        }
        if !rendered {
            let text = if let Some(error) = &self.diagram_preview_error {
                format!("The diagram could not be rendered.\n{error}")
            } else if !preview.alt.trim().is_empty() {
                preview.alt.clone()
            } else {
                "This terminal cannot display image previews.".to_owned()
            };
            frame.render_widget(
                Paragraph::new(text).style(
                    Style::default()
                        .fg(theme::DIAGRAM_TEXT)
                        .bg(theme::DIAGRAM_BG),
                ),
                image_area,
            );
        }
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: inner.bottom() - 3,
                width: inner.width.min(18),
                height: 3,
            },
            "Close",
            ButtonKind::Secondary,
            true,
            Action::CloseDiagramPreview,
        );
    }

    fn render_history_preview(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        record: &crate::model::QuestionRecord,
    ) {
        let rect = centered(
            area,
            area.width.saturating_sub(8).min(120),
            area.height.saturating_sub(6).min(50),
        );
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ACCENT_SOFT))
            .title(Span::styled(
                " Past question ",
                Style::default().fg(theme::ACCENT),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if inner.width < 8 || inner.height < 5 {
            return;
        }
        let width = inner.width.saturating_sub(2) as usize;
        let stage = match record.stage {
            crate::model::Stage::Measure => "Pretest",
            crate::model::Stage::Teach => "Teach",
            crate::model::Stage::Practice => "Practice",
        };
        let mut lines = Vec::new();
        let push = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
            for line in wrap_plain(text, width) {
                lines.push(Line::from(Span::styled(line, style)));
            }
        };
        lines.push(Line::from(vec![Span::styled(
            format!(
                "#{} · {stage} · {}% · {}",
                record.id,
                record.confidence,
                if record.correct { "correct" } else { "missed" }
            ),
            Style::default()
                .fg(if record.correct {
                    theme::SUCCESS
                } else {
                    theme::ERROR
                })
                .add_modifier(Modifier::BOLD),
        )]));
        if !record.concept.trim().is_empty() {
            push(
                &mut lines,
                &format!("Concept: {}", record.concept),
                Style::default().fg(theme::MUTED),
            );
        }
        lines.push(Line::default());
        push(&mut lines, &record.prompt, Style::default().fg(theme::TEXT));
        lines.push(Line::default());
        for (index, option) in record.options.iter().enumerate() {
            let (marker, color) = if index == record.correct_index {
                ("✓", theme::SUCCESS)
            } else if index == record.chosen_index {
                ("✗", theme::ERROR)
            } else {
                ("·", theme::MUTED)
            };
            push(
                &mut lines,
                &format!("{marker} {}. {option}", index + 1),
                Style::default().fg(color),
            );
        }
        if !record.formulas.is_empty() {
            lines.push(Line::default());
            push(
                &mut lines,
                "Formulas",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            );
            for formula in &record.formulas {
                push(
                    &mut lines,
                    &format!("{} · {}", formula.name, formula.expression),
                    Style::default().fg(theme::TEXT),
                );
                if !formula.why.trim().is_empty() {
                    push(&mut lines, &formula.why, Style::default().fg(theme::MUTED));
                }
            }
        }
        if !record.thinking.trim().is_empty() {
            lines.push(Line::default());
            push(
                &mut lines,
                "Your thinking",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            );
            push(
                &mut lines,
                &record.thinking,
                Style::default().fg(theme::MUTED),
            );
        }
        if !record.explanation.trim().is_empty() {
            lines.push(Line::default());
            push(
                &mut lines,
                "Explanation",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            );
            push(
                &mut lines,
                &record.explanation,
                Style::default().fg(theme::TEXT),
            );
        }
        if !record.feedback.trim().is_empty() {
            lines.push(Line::default());
            push(
                &mut lines,
                "Feedback",
                Style::default()
                    .fg(theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            );
            push(
                &mut lines,
                &record.feedback,
                Style::default().fg(theme::TEXT),
            );
        }
        let view_height = inner.height.saturating_sub(4) as usize;
        let max_scroll = lines.len().saturating_sub(view_height);
        self.history_preview_scroll = self.history_preview_scroll.min(max_scroll);
        frame.render_widget(
            Paragraph::new(lines)
                .scroll((
                    u16::try_from(self.history_preview_scroll).unwrap_or(u16::MAX),
                    0,
                ))
                .style(Style::default().bg(theme::PANEL)),
            Rect {
                x: inner.x,
                y: inner.y,
                width: inner.width,
                height: inner.height.saturating_sub(4),
            },
        );
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: inner.bottom() - 3,
                width: inner.width.min(18),
                height: 3,
            },
            "Close",
            ButtonKind::Secondary,
            true,
            Action::CloseHistoryPreview,
        );
    }

    fn render_command_help(&mut self, frame: &mut Frame, area: Rect, text: &str) {
        let rect = centered(area, area.width.saturating_sub(8).min(82), 13);
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ACCENT_SOFT))
            .title(Span::styled(
                " Commands ",
                Style::default().fg(theme::ACCENT),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        frame.render_widget(
            Paragraph::new(text.to_owned()).style(Style::default().fg(theme::TEXT)),
            Rect {
                x: inner.x + 1,
                y: inner.y + 1,
                width: inner.width.saturating_sub(2),
                height: inner.height.saturating_sub(5),
            },
        );
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: inner.bottom() - 3,
                width: inner.width.min(18),
                height: 3,
            },
            "Close",
            ButtonKind::Secondary,
            true,
            Action::CloseCommandHelp,
        );
    }

    fn render_confirm_delete(&mut self, frame: &mut Frame, area: Rect, target: &DeleteTarget) {
        let (title, name, detail) = match target {
            DeleteTarget::Docker(env) => (
                " Delete this container? ",
                env.name.as_str(),
                "The lesson, saved code and local image stay on disk.",
            ),
            DeleteTarget::Lesson { title, .. } => (
                " Delete this lesson? ",
                title.as_str(),
                "Removes the lesson, answers, drafts and lab containers.",
            ),
            DeleteTarget::Subject { title, .. } => (
                " Delete this subject? ",
                title.as_str(),
                "Removes the subject, all lessons and their lab containers.",
            ),
        };
        let rect = centered(area, area.width.saturating_sub(8).min(66), 10);
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ERROR))
            .title(Span::styled(title, Style::default().fg(theme::ERROR)))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    fit_width(name, inner.width as usize),
                    Style::default().fg(theme::TEXT),
                )),
                Line::from(Span::styled(detail, Style::default().fg(theme::MUTED))),
            ]),
            Rect {
                x: inner.x,
                y: inner.y + 1,
                width: inner.width,
                height: 2,
            },
        );
        let buttons_y = inner.bottom() - 3;
        let half = inner.width.saturating_sub(1) / 2;
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: buttons_y,
                width: half,
                height: 3,
            },
            "Cancel",
            ButtonKind::Secondary,
            true,
            Action::CancelModal,
        );
        self.modal_button(
            frame,
            Rect {
                x: inner.x + half + 1,
                y: buttons_y,
                width: inner.width.saturating_sub(half + 1),
                height: 3,
            },
            "Delete",
            ButtonKind::Danger,
            true,
            Action::ConfirmDelete,
        );
    }

    fn render_confirm(&mut self, frame: &mut Frame, area: Rect) {
        let rect = centered(area, area.width.saturating_sub(8).min(64), 10);
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::WARNING))
            .title(Span::styled(
                " End this session? ",
                Style::default().fg(theme::WARNING),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    "The plan, transcript, and notes are saved.",
                    Style::default().fg(theme::TEXT),
                )),
                Line::from(Span::styled(
                    "You can resume the lesson from the library.",
                    Style::default().fg(theme::MUTED),
                )),
            ]),
            Rect {
                x: inner.x,
                y: inner.y + 1,
                width: inner.width,
                height: 2,
            },
        );
        let buttons_y = inner.bottom() - 3;
        let half = inner.width.saturating_sub(1) / 2;
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: buttons_y,
                width: half,
                height: 3,
            },
            "Keep going",
            ButtonKind::Secondary,
            true,
            Action::CancelModal,
        );
        self.modal_button(
            frame,
            Rect {
                x: inner.x + half + 1,
                y: buttons_y,
                width: inner.width.saturating_sub(half + 1),
                height: 3,
            },
            "End session",
            ButtonKind::Danger,
            true,
            Action::ConfirmFinish,
        );
    }

    fn render_error(&mut self, frame: &mut Frame, area: Rect, error: &str) {
        let width = area.width.saturating_sub(6).min(80);
        let height = area.height.saturating_sub(4).min(16);
        let rect = centered(area, width, height);
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ERROR))
            .title(Span::styled(
                " Something went wrong ",
                Style::default().fg(theme::ERROR),
            ))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let buttons_height = 3_u16;
        let message_area = Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: inner.height.saturating_sub(buttons_height + 1),
        };
        let lines = wrap_styled(
            &markdown_text_lines(error, message_area.width as usize),
            message_area.width as usize,
        );
        frame.render_widget(
            Paragraph::new(lines)
                .style(Style::default().bg(theme::PANEL))
                .scroll((0, 0)),
            message_area,
        );
        let buttons_y = inner.bottom() - buttons_height;
        let half = inner.width.saturating_sub(1) / 2;
        self.modal_button(
            frame,
            Rect {
                x: inner.x,
                y: buttons_y,
                width: half,
                height: 3,
            },
            "Try again",
            ButtonKind::Secondary,
            self.session_tx.is_some(),
            Action::Retry,
        );
        self.modal_button(
            frame,
            Rect {
                x: inner.x + half + 1,
                y: buttons_y,
                width: inner.width.saturating_sub(half + 1),
                height: 3,
            },
            "Dismiss",
            ButtonKind::Muted,
            true,
            Action::DismissError,
        );
    }

    fn render_busy(&mut self, frame: &mut Frame, area: Rect) {
        let rect = centered(area, area.width.saturating_sub(8).min(62), 5);
        frame.render_widget(Clear, rect);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme::ACCENT_SOFT))
            .style(Style::default().bg(theme::PANEL));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let spinner = frames[self.spinner % frames.len()];
        let status = if self.busy_status.is_empty() {
            "Working...".to_owned()
        } else {
            self.busy_status.clone()
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(format!("{spinner}  "), Style::default().fg(theme::ACCENT)),
                Span::styled(
                    fit_width(&status, inner.width.saturating_sub(4) as usize),
                    Style::default().fg(theme::TEXT),
                ),
            ]))
            .style(Style::default().bg(theme::PANEL)),
            inner,
        );
    }

    fn render_named_input(&mut self, frame: &mut Frame, focus: Focus, rect: Rect) {
        let focused = self.focus == focus;
        let cursor = match focus {
            Focus::Goal => self.goal.render(frame, rect, focused),
            Focus::Thinking => self.thinking.render(frame, rect, focused),
            Focus::Setting(field) => self
                .settings
                .field_mut(field)
                .and_then(|input| input.render(frame, rect, focused)),
            Focus::None => None,
        };
        if let Some(cursor) = cursor {
            self.cursor = Some(cursor);
        }
        self.hitboxes.push(Hitbox {
            rect,
            action: Action::Focus(focus),
        });
    }

    fn button(
        &mut self,
        frame: &mut Frame,
        rect: Rect,
        label: &str,
        kind: ButtonKind,
        enabled: bool,
        action: Action,
    ) {
        draw_button(frame, rect, label, kind, enabled);
        if enabled {
            self.hitboxes.push(Hitbox { rect, action });
        }
    }

    fn modal_button(
        &mut self,
        frame: &mut Frame,
        rect: Rect,
        label: &str,
        kind: ButtonKind,
        enabled: bool,
        action: Action,
    ) {
        draw_button(frame, rect, label, kind, enabled);
        if enabled {
            self.modal_hitboxes.push(Hitbox { rect, action });
        }
    }
}

struct MapCard {
    x: i32,
    y: i32,
    width: u16,
    height: u16,
    title: String,
    subtitle: String,
    color: Color,
    action: Action,
}

struct MapConnector {
    from: usize,
    to: usize,
    label: String,
}

struct MapCanvas {
    cards: Vec<MapCard>,
    connectors: Vec<MapConnector>,
}

fn lesson_map_canvas(lessons: &[LessonState]) -> MapCanvas {
    const CARD_W: i32 = 24;
    const CARD_H: i32 = 6;
    const COL_GAP: i32 = 8;
    const ROW_GAP: i32 = 2;
    const BAND_COLUMNS: usize = 3;
    if lessons.is_empty() {
        return MapCanvas {
            cards: Vec::new(),
            connectors: Vec::new(),
        };
    }
    let ids: std::collections::BTreeMap<&str, usize> = lessons
        .iter()
        .enumerate()
        .map(|(index, lesson)| (lesson.id.as_str(), index))
        .collect();
    let mut concept_owner = std::collections::BTreeMap::new();
    for (index, lesson) in lessons.iter().enumerate() {
        if let Some(plan) = &lesson.plan {
            for step in &plan.steps {
                concept_owner
                    .entry(step.concept.to_lowercase())
                    .or_insert(index);
            }
        }
    }
    let mut connectors = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (index, lesson) in lessons.iter().enumerate() {
        for id in &lesson.followups {
            if let Some(&to) = ids.get(id.as_str())
                && seen.insert((index, to, "next".to_owned()))
            {
                connectors.push(MapConnector {
                    from: index,
                    to,
                    label: "next".to_owned(),
                });
            }
        }
        if let Some(plan) = &lesson.plan {
            for step in &plan.steps {
                for dependency in &step.depends_on {
                    if let Some(&from) = concept_owner.get(&dependency.to_lowercase())
                        && from != index
                        && seen.insert((from, index, dependency.clone()))
                    {
                        connectors.push(MapConnector {
                            from,
                            to: index,
                            label: dependency.clone(),
                        });
                    }
                }
            }
        }
    }
    let mut levels = vec![0_usize; lessons.len()];
    for _ in 0..lessons.len() {
        let mut changed = false;
        for connector in &connectors {
            if levels[connector.to] < levels[connector.from].saturating_add(1)
                && levels[connector.from] < lessons.len() - 1
            {
                levels[connector.to] = levels[connector.from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let columns = levels.iter().max().map_or(1, |level| level + 1);
    let bands = columns.div_ceil(BAND_COLUMNS);
    let mut band_rows = vec![0_usize; bands];
    let mut rows = vec![0_usize; columns];
    for level in &levels {
        rows[*level] += 1;
        band_rows[*level / BAND_COLUMNS] = band_rows[*level / BAND_COLUMNS].max(rows[*level]);
    }
    let mut band_y = vec![0_i32; bands];
    for band in 1..bands {
        band_y[band] =
            band_y[band - 1] + i32::try_from(band_rows[band - 1]).unwrap_or(1) * (CARD_H + ROW_GAP);
    }
    let mut next_row = vec![0_usize; columns];
    let mut cards = Vec::with_capacity(lessons.len());
    for (index, lesson) in lessons.iter().enumerate() {
        let level = levels[index];
        let row = next_row[level];
        next_row[level] += 1;
        let band = level / BAND_COLUMNS;
        let column = level % BAND_COLUMNS;
        let (status, color) = match lesson.phase {
            Phase::Done => ("finished", theme::SUCCESS),
            Phase::Practice => ("practice", theme::WARNING),
            Phase::Teach => ("teaching", theme::TEAL),
            Phase::Plan => ("planning", theme::ACCENT),
            Phase::Measure => ("pretest", theme::MUTED),
        };
        let steps = lesson.plan.as_ref().map_or(0, |plan| plan.steps.len());
        let concept_label = if steps == 1 { "concept" } else { "concepts" };
        cards.push(MapCard {
            x: i32::try_from(column).unwrap_or(0) * (CARD_W + COL_GAP),
            y: band_y[band] + i32::try_from(row).unwrap_or(0) * (CARD_H + ROW_GAP),
            width: u16::try_from(CARD_W).unwrap_or(24),
            height: u16::try_from(CARD_H).unwrap_or(6),
            title: lesson.title.clone(),
            subtitle: format!("{status} · {steps} {concept_label}"),
            color,
            action: Action::MapLesson(lesson.id.clone()),
        });
    }
    MapCanvas { cards, connectors }
}

fn subject_map_canvas(
    graph: &SubjectGraph,
    focused: Option<&crate::graph::SubjectNode>,
) -> MapCanvas {
    const CARD_W: f32 = 20.0;
    const CARD_H: f32 = 5.0;
    if graph.nodes.is_empty() {
        return MapCanvas {
            cards: Vec::new(),
            connectors: Vec::new(),
        };
    }
    let radius = 9.0 + graph.nodes.len() as f32 * 2.2;
    let center_x = radius + CARD_W / 2.0 + 2.0;
    let center_y = radius + CARD_H / 2.0 + 2.0;
    let positions: Vec<(f32, f32)> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let angle = -std::f32::consts::FRAC_PI_2
                + std::f32::consts::TAU * index as f32 / graph.nodes.len() as f32;
            (
                center_x + radius * angle.cos() - CARD_W / 2.0,
                center_y + radius * angle.sin() - CARD_H / 2.0,
            )
        })
        .collect();
    let index_by_title = |title: &str| {
        graph
            .nodes
            .iter()
            .position(|node| node.title.eq_ignore_ascii_case(title))
    };
    let mut connectors = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for edge in &graph.edges {
        let (Some(from), Some(to)) = (index_by_title(&edge.from), index_by_title(&edge.to)) else {
            continue;
        };
        if from == to {
            continue;
        }
        let label = if edge.concept.is_empty() {
            edge.relation.clone()
        } else {
            edge.concept.clone()
        };
        if seen.insert((from, to, label.clone())) {
            connectors.push(MapConnector { from, to, label });
        }
    }
    let cards = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let (x, y) = positions[index];
            MapCard {
                x: x.round() as i32,
                y: y.round() as i32,
                width: CARD_W as u16,
                height: CARD_H as u16,
                title: node.title.clone(),
                subtitle: format!(
                    "{}% mastery · {} lessons",
                    node.progress.mastery, node.progress.lessons
                ),
                color: if focused.is_some_and(|focus| focus.slug == node.slug) {
                    theme::ACCENT
                } else {
                    theme::TEAL
                },
                action: Action::MapSubject(index),
            }
        })
        .collect();
    MapCanvas { cards, connectors }
}

fn fit_map(cards: &[MapCard], area: Rect) -> Option<(f32, (f32, f32))> {
    if cards.is_empty() || area.width < 4 || area.height < 4 {
        return None;
    }
    let min_x = cards.iter().map(|card| card.x).min()? as f32;
    let min_y = cards.iter().map(|card| card.y).min()? as f32;
    let max_x = cards
        .iter()
        .map(|card| card.x as f32 + f32::from(card.width))
        .fold(f32::MIN, f32::max);
    let max_y = cards
        .iter()
        .map(|card| card.y as f32 + f32::from(card.height))
        .fold(f32::MIN, f32::max);
    let world_w = (max_x - min_x).max(1.0);
    let world_h = (max_y - min_y).max(1.0);
    let zoom = ((f32::from(area.width) - 2.0) / world_w)
        .min((f32::from(area.height) - 2.0) / world_h)
        .clamp(0.5, 1.0);
    let content_w = world_w * zoom;
    let content_h = world_h * zoom;
    let pad_x = ((f32::from(area.width) - content_w) / 2.0).max(1.0);
    let pad_y = ((f32::from(area.height) - content_h) / 2.0).max(1.0);
    Some((zoom, (min_x - pad_x / zoom, min_y - pad_y / zoom)))
}

fn map_card_screen(card: &MapCard, area: Rect, zoom: f32, pan: (f32, f32)) -> Option<Rect> {
    let left = f32::from(area.x) + (card.x as f32 - pan.0) * zoom;
    let top = f32::from(area.y) + (card.y as f32 - pan.1) * zoom;
    let right = left + f32::from(card.width) * zoom;
    let bottom = top + f32::from(card.height) * zoom;
    let clipped_left = left.max(f32::from(area.x));
    let clipped_top = top.max(f32::from(area.y));
    let clipped_right = right.min(f32::from(area.right()));
    let clipped_bottom = bottom.min(f32::from(area.bottom()));
    let width = (clipped_right - clipped_left).round() as i32;
    let height = (clipped_bottom - clipped_top).round() as i32;
    if width < 3 || height < 3 {
        return None;
    }
    Some(Rect {
        x: clipped_left.round() as u16,
        y: clipped_top.round() as u16,
        width: (width as u16).min(area.width),
        height: (height as u16).min(area.height),
    })
}

fn map_center_screen(card: &MapCard, area: Rect, zoom: f32, pan: (f32, f32)) -> Option<(i32, i32)> {
    let x = f32::from(area.x) + (card.x as f32 + f32::from(card.width) / 2.0 - pan.0) * zoom;
    let y = f32::from(area.y) + (card.y as f32 + f32::from(card.height) / 2.0 - pan.1) * zoom;
    let x = x.round() as i32;
    let y = y.round() as i32;
    (x >= i32::from(area.x)
        && x < i32::from(area.right())
        && y >= i32::from(area.y)
        && y < i32::from(area.bottom()))
    .then_some((x, y))
}

fn draw_map_line(buffer: &mut Buffer, area: Rect, mut x: i32, mut y: i32, x2: i32, y2: i32) {
    let dx = (x2 - x).abs();
    let sx = if x < x2 { 1 } else { -1 };
    let dy = -(y2 - y).abs();
    let sy = if y < y2 { 1 } else { -1 };
    let mut error = dx + dy;
    let symbol = if dx >= dy.abs() * 2 {
        "─"
    } else if dy.abs() >= dx * 2 {
        "│"
    } else if (x2 >= x) == (y2 >= y) {
        "╲"
    } else {
        "╱"
    };
    loop {
        if x >= i32::from(area.x)
            && x < i32::from(area.right())
            && y >= i32::from(area.y)
            && y < i32::from(area.bottom())
            && let Some(cell) = buffer.cell_mut((x as u16, y as u16))
        {
            cell.set_symbol(symbol);
            cell.set_style(Style::default().fg(theme::FAINT).bg(theme::BACKDROP));
        }
        if x == x2 && y == y2 {
            break;
        }
        let doubled = 2 * error;
        if doubled >= dy {
            error += dy;
            x += sx;
        }
        if doubled <= dx {
            error += dx;
            y += sy;
        }
    }
}

fn truncate_label(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_owned()
    } else {
        value
            .chars()
            .take(max.saturating_sub(1))
            .collect::<String>()
            + "…"
    }
}

fn hash_text(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

fn fit_width(value: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if value.width() <= width {
        return value.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for character in value.chars() {
        let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if used + character_width >= width {
            break;
        }
        out.push(character);
        used += character_width;
    }
    out.push('…');
    out
}

fn row_line(
    left: &str,
    right: &str,
    width: usize,
    left_color: ratatui::style::Color,
    right_color: ratatui::style::Color,
) -> Line<'static> {
    let right_width = right.width();
    let left = fit_width(left, width.saturating_sub(right_width + 1));
    let pad = width.saturating_sub(left.width() + right_width);
    Line::from(vec![
        Span::styled(left, Style::default().fg(left_color)),
        Span::raw(" ".repeat(pad)),
        Span::styled(right.to_owned(), Style::default().fg(right_color)),
    ])
}

fn limited_wrap(text: &str, width: usize, max: usize) -> Vec<String> {
    let mut lines = wrap_words(text, width.max(4));
    if lines.len() > max {
        lines.truncate(max);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn markdown_lines(text: &str, width: usize) -> Vec<Line<'static>> {
    wrap_styled(&markdown::render(text, width), width)
}

fn markdown_text_lines(text: &str, width: usize) -> Vec<Line<'static>> {
    markdown_lines(text, width)
}

fn render_markdown_scrolled(
    frame: &mut Frame,
    area: Rect,
    text: &str,
    scroll: &mut usize,
    background: ratatui::style::Color,
) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let content_width = area.width.saturating_sub(1) as usize;
    let lines = markdown_lines(text, content_width);
    let total = lines.len();
    let height = area.height as usize;
    let max = total.saturating_sub(height);
    *scroll = (*scroll).min(max);
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((*scroll as u16, 0))
            .style(Style::default().bg(background)),
        area,
    );
    if total > height {
        let mut state = ScrollbarState::new(total)
            .position(*scroll)
            .viewport_content_length(height);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .style(Style::default().fg(theme::FAINT))
                .thumb_style(Style::default().fg(theme::ACCENT_SOFT))
                .track_style(Style::default().fg(theme::PANEL)),
            Rect {
                x: area.x + area.width - 1,
                y: area.y,
                width: 1,
                height: area.height,
            },
            &mut state,
        );
    }
}

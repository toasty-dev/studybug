use crate::graph::SubjectGraph;
use crate::model::{LessonState, QuestionSpec, QuestionVisual, StepStatus, VisualKind};
use crate::text::PushFormat;
use anyhow::{Context, Result};
use image::DynamicImage;
use resvg::usvg;
use std::str::FromStr;
use std::sync::LazyLock;

const BG: &str = "#ffffff";
const PANEL: &str = "#ffffff";
const PANEL_RAISED: &str = "#eeeeee";
const BORDER: &str = "#b8b8b8";
const TEXT: &str = "#000000";
const MUTED: &str = "#333333";
const FAINT: &str = "#555555";
const ACCENT: &str = "#8a5a00";
const TEAL: &str = "#006b5c";
const SUCCESS: &str = "#1b6e32";
const WARNING: &str = "#8a5a00";
const ERROR: &str = "#a11d1d";

const CHART_COLORS: [&str; 6] = [
    "#1f4e79", "#a11d1d", "#1b6e32", "#8a5a00", "#5b2a86", "#006b5c",
];
const BAND_COLUMNS: usize = 5;

pub fn question_visual_svg(question: &QuestionSpec) -> Result<Option<String>> {
    if let Some(visual) = &question.visual {
        return structured_visual_svg(visual).map(Some);
    }
    if question.visual_svg.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(question.visual_svg.clone()))
    }
}

fn structured_visual_svg(visual: &QuestionVisual) -> Result<String> {
    visual.validate()?;
    match visual.kind {
        VisualKind::FunctionPlot => function_plot_svg(visual),
        VisualKind::NumberLine => number_line_svg(visual),
        VisualKind::Vectors => Ok(vectors_svg(visual)),
        VisualKind::Bars => Ok(bars_svg(visual)),
        VisualKind::Flowchart => Ok(flowchart_svg(visual)),
    }
}

fn flowchart_svg(visual: &QuestionVisual) -> String {
    let count = visual.nodes.len();
    let index: std::collections::BTreeMap<&str, usize> = visual
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.as_str(), index))
        .collect();
    let mut levels = vec![0_usize; count];
    for _ in 0..count {
        let mut changed = false;
        for edge in &visual.edges {
            let (Some(&from), Some(&to)) =
                (index.get(edge.from.as_str()), index.get(edge.to.as_str()))
            else {
                continue;
            };
            if levels[to] < levels[from].saturating_add(1) && levels[from] < count - 1 {
                levels[to] = levels[from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let columns = levels.iter().max().map_or(1, |level| level + 1);
    let mut rows = vec![0_usize; columns];
    for level in &levels {
        rows[*level] += 1;
    }
    let max_rows = rows.iter().copied().max().unwrap_or(1);
    let node_w = 220_i32;
    let node_h = 92_i32;
    let column_gap = 74_i32;
    let row_gap = 34_i32;
    let margin = 54_i32;
    let top = 110_i32;
    let width = u32::try_from(
        margin * 2
            + i32::try_from(columns).unwrap_or(1) * node_w
            + i32::try_from(columns.saturating_sub(1)).unwrap_or(0) * column_gap,
    )
    .unwrap_or(1200)
    .max(1000);
    let height = u32::try_from(
        top + i32::try_from(max_rows).unwrap_or(1) * node_h
            + i32::try_from(max_rows.saturating_sub(1)).unwrap_or(0) * row_gap
            + margin,
    )
    .unwrap_or(700)
    .max(420);
    let mut out = svg_header(width, height);
    if !visual.title.trim().is_empty() {
        out.push_format(format_args!(
            "<text x=\"{margin}\" y=\"50\" class=\"title\">{}</text>",
            escape(&visual.title)
        ));
    }
    let mut next_row = vec![0_usize; columns];
    let mut positions = vec![(0_i32, 0_i32); count];
    for (index, level) in levels.iter().enumerate() {
        let row = next_row[*level];
        next_row[*level] += 1;
        let x = margin + i32::try_from(*level).unwrap_or(0) * (node_w + column_gap);
        let centered_row = i32::try_from(row).unwrap_or(0)
            + i32::try_from(max_rows.saturating_sub(rows[*level])).unwrap_or(0) / 2;
        let y = top + centered_row * (node_h + row_gap);
        positions[index] = (x, y);
    }
    for edge in &visual.edges {
        let (Some(&from), Some(&to)) = (index.get(edge.from.as_str()), index.get(edge.to.as_str()))
        else {
            continue;
        };
        let (x1, y1) = positions[from];
        let (x2, y2) = positions[to];
        let start_x = x1 + node_w;
        let start_y = y1 + node_h / 2;
        let end_x = x2;
        let end_y = y2 + node_h / 2;
        if start_x <= end_x {
            out.push_format(format_args!(
                "<path d=\"M {start_x} {start_y} C {} {start_y}, {} {end_y}, {end_x} {end_y}\" fill=\"none\" stroke=\"{FAINT}\" stroke-width=\"2\" marker-end=\"url(#arrow)\"/>",
                start_x + (end_x - start_x) / 2,
                end_x - (end_x - start_x) / 2
            ));
        } else {
            let side = if start_y < end_y { 1 } else { -1 };
            out.push_format(format_args!(
                "<path d=\"M {start_x} {start_y} C {} {}, {} {}, {end_x} {end_y}\" fill=\"none\" stroke=\"{FAINT}\" stroke-width=\"2\" marker-end=\"url(#arrow)\"/>",
                start_x + 46,
                start_y + side * 46,
                end_x - 46,
                end_y - side * 46
            ));
        }
        if !edge.label.trim().is_empty() {
            let mx = (x1 + node_w + x2) / 2;
            let my = i32::midpoint(y1, y2) + node_h / 2;
            out.push_format(format_args!(
                "<text x=\"{mx}\" y=\"{my}\" text-anchor=\"middle\" class=\"edge\">{}</text>",
                escape(&truncate(&edge.label, 28))
            ));
        }
    }
    for (index, node) in visual.nodes.iter().enumerate() {
        let (x, y) = positions[index];
        out.push_format(format_args!(
            "<rect x=\"{x}\" y=\"{y}\" width=\"{node_w}\" height=\"{node_h}\" rx=\"12\" fill=\"{PANEL}\" stroke=\"{BORDER}\"/>"
        ));
        for (line, text) in wrap(&node.label, 26).into_iter().take(2).enumerate() {
            out.push_format(format_args!(
                "<text x=\"{}\" y=\"{}\" class=\"node-title\">{}</text>",
                x + 14,
                y + 28 + i32::try_from(line).unwrap_or(0) * 20,
                escape(&text)
            ));
        }
        for (line, text) in wrap(&node.detail, 34).into_iter().take(2).enumerate() {
            out.push_format(format_args!(
                "<text x=\"{}\" y=\"{}\" class=\"body\">{}</text>",
                x + 14,
                y + 62 + i32::try_from(line).unwrap_or(0) * 17,
                escape(&text)
            ));
        }
    }
    out.push_str("</svg>");
    out
}

fn chart_header(width: u32, height: u32, title: &str) -> String {
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">
<defs>
  <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
    <path d="M 0 0 L 10 5 L 0 10 z" fill="{TEXT}"/>
  </marker>
  <style>
    .chart-title {{ fill: {TEXT}; font-family: "DejaVu Sans", sans-serif; font-size: 21px; font-weight: 700; }}
    .axis {{ stroke: {TEXT}; stroke-width: 1.5; }}
    .grid {{ stroke: #d8d8d8; stroke-width: 1; }}
    .tick {{ fill: {MUTED}; font-family: "DejaVu Sans", sans-serif; font-size: 12px; }}
    .label {{ fill: {TEXT}; font-family: "DejaVu Sans", sans-serif; font-size: 13px; }}
    .small {{ fill: {TEXT}; font-family: "DejaVu Sans", sans-serif; font-size: 11px; }}
  </style>
</defs>
<rect width="100%" height="100%" fill="#ffffff"/>
"##
    );
    if !title.is_empty() {
        out.push_format(format_args!(
            "<text x=\"32\" y=\"36\" class=\"chart-title\">{}</text>\n",
            escape(title)
        ));
    }
    out
}

pub(crate) fn inspection_rows(v: &QuestionVisual) -> Vec<String> {
    let mut rows = Vec::new();
    match v.kind {
        VisualKind::FunctionPlot | VisualKind::NumberLine => {
            for m in &v.markers {
                let x = format_number(m.x);
                rows.push(m.y.map_or_else(
                    || format!("{}  {x}", m.label),
                    |y| format!("{}  ({x}, {})", m.label, format_number(y)),
                ));
            }
            if let Some([lo, hi]) = v.x_range {
                for series in &v.series {
                    let Ok(f) =
                        meval::Expr::from_str(&series.expression).and_then(|expr| expr.bind("x"))
                    else {
                        continue;
                    };
                    let label = if series.label.is_empty() {
                        &series.expression
                    } else {
                        &series.label
                    };
                    for step in 0..=20 {
                        let x = lo + (hi - lo) * f64::from(step) / 20.0;
                        let y = f(x);
                        let value = if y.is_finite() {
                            format_number(y)
                        } else {
                            "undefined".to_owned()
                        };
                        rows.push(format!(
                            "{label}  ·  x = {}  ·  y = {value}",
                            format_number(x)
                        ));
                    }
                }
            }
        }
        VisualKind::Flowchart => {
            for node in &v.nodes {
                rows.push(format!("{}  {}", node.label, node.detail));
                for edge in v.edges.iter().filter(|e| e.from == node.id) {
                    if let Some(target) = v.nodes.iter().find(|n| n.id == edge.to) {
                        rows.push(format!("{} → {}  {}", node.label, target.label, edge.label));
                    }
                }
            }
        }
        VisualKind::Bars => rows.extend(
            v.bars
                .iter()
                .map(|b| format!("{}  {}", b.label, format_number(b.value))),
        ),
        VisualKind::Vectors => rows.extend(v.vectors.iter().map(|a| {
            format!(
                "{}  Δx = {}  Δy = {}",
                a.label,
                format_number(a.dx),
                format_number(a.dy)
            )
        })),
    }
    rows
}

fn function_plot_svg(visual: &QuestionVisual) -> Result<String> {
    let [x0, x1] = visual.x_range.context("function plot needs x_range")?;
    let [y0, y1] = visual.y_range.context("function plot needs y_range")?;
    let (left, right, top, bottom) = (76.0, 604.0, 72.0, 344.0);
    let mut out = chart_header(640, 400, &visual.title);
    out.push_format(format_args!(r#"<text x="340" y="389" class="label" text-anchor="middle">{}</text><text transform="translate(16 208) rotate(-90)" text-anchor="middle" class="label">{}</text>"#,escape(&truncate(&visual.x_label,48)),escape(&truncate(&visual.y_label,32))));
    draw_grid(
        &mut out,
        GridRange {
            x_min: x0,
            x_max: x1,
            y_min: y0,
            y_max: y1,
        },
        PlotArea {
            left,
            right,
            top,
            bottom,
        },
        true,
        true,
    );
    for (index, series) in visual.series.iter().enumerate() {
        let expression =
            meval::Expr::from_str(&series.expression).context("parsing a plot expression")?;
        let function = expression.bind("x").context("binding plot variable x")?;
        let color = CHART_COLORS[index % CHART_COLORS.len()];
        let mut path = String::new();
        let mut pen = false;
        for step in 0..=480 {
            let fraction = f64::from(step) / 480.0;
            let x = x0 + (x1 - x0) * fraction;
            let y = function(x);
            if y.is_finite() && y >= y0 && y <= y1 {
                let px = scale(x, x0, x1, left, right);
                let py = scale(y, y1, y0, top, bottom);
                if pen {
                    path.push_format(format_args!(" L {px:.2} {py:.2}"));
                } else {
                    path.push_format(format_args!("M {px:.2} {py:.2}"));
                    pen = true;
                }
            } else {
                pen = false;
            }
        }
        if !path.is_empty() {
            out.push_format(format_args!(
                "<path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2.6\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>\n"
            ));
        }
        if !series.label.is_empty() {
            let legend_y = 54.0 + (index / 3) as f64 * 14.0;
            let legend_x = left + (index % 3) as f64 * 178.0;
            out.push_format(format_args!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{color}\" stroke-width=\"2.6\"/>\n<text x=\"{}\" y=\"{}\" class=\"small\">{}</text>\n",
                legend_x,
                legend_y - 4.0,
                legend_x + 16.0,
                legend_y - 4.0,
                legend_x + 22.0,
                legend_y,
                escape(&truncate(&series.label,21))
            ));
        }
    }
    for marker in &visual.markers {
        let Some(y) = marker.y else {
            continue;
        };
        let px = scale(marker.x, x0, x1, left, right);
        let py = scale(y, y1, y0, top, bottom);
        out.push_format(format_args!(
            "<circle cx=\"{px:.2}\" cy=\"{py:.2}\" r=\"4.5\" fill=\"{TEXT}\"/>\n"
        ));
        if !marker.label.is_empty() {
            out.push_format(format_args!(
                "<text x=\"{:.2}\" y=\"{:.2}\" class=\"small\">{}</text>\n",
                px + 8.0,
                py - 8.0,
                escape(&marker.label)
            ));
        }
    }
    out.push_str("</svg>");
    Ok(out)
}

fn number_line_svg(visual: &QuestionVisual) -> Result<String> {
    let min = visual.min.context("number line needs min")?;
    let max = visual.max.context("number line needs max")?;
    let (left, right, axis_y) = (72.0, 568.0, 136.0);
    let mut out = chart_header(640, 240, &visual.title);
    out.push_format(format_args!(
        "<line x1=\"{left}\" y1=\"{axis_y}\" x2=\"{right}\" y2=\"{axis_y}\" class=\"axis\"/>\n"
    ));
    for tick in 0..=5 {
        let value = min + (max - min) * f64::from(tick) / 5.0;
        let x = scale(value, min, max, left, right);
        out.push_format(format_args!(
            "<line x1=\"{x:.2}\" y1=\"{:.2}\" x2=\"{x:.2}\" y2=\"{:.2}\" class=\"axis\"/>\n<text x=\"{x:.2}\" y=\"{:.2}\" text-anchor=\"middle\" class=\"tick\">{}</text>\n",
            axis_y - 6.0,
            axis_y + 8.0,
            axis_y + 25.0,
            format_number(value)
        ));
    }
    for (index, marker) in visual.markers.iter().enumerate() {
        let x = scale(marker.x, min, max, left, right);
        out.push_format(format_args!(
            "<circle cx=\"{x:.2}\" cy=\"{axis_y}\" r=\"5\" fill=\"{TEXT}\"/>\n"
        ));
        if !marker.label.is_empty() {
            let label_y = if index % 2 == 0 {
                axis_y - 18.0
            } else {
                axis_y + 46.0
            };
            out.push_format(format_args!(
                "<text x=\"{x:.2}\" y=\"{label_y:.2}\" text-anchor=\"middle\" class=\"label\">{}</text>\n",
                escape(&marker.label)
            ));
        }
    }
    out.push_str("</svg>");
    Ok(out)
}

fn vectors_svg(visual: &QuestionVisual) -> String {
    let extent = visual
        .vectors
        .iter()
        .flat_map(|vector| [vector.dx.abs(), vector.dy.abs()])
        .fold(1.0_f64, f64::max)
        * 1.25;
    let x_range = visual.x_range.unwrap_or([-extent, extent]);
    let y_range = visual.y_range.unwrap_or([-extent, extent]);
    let (left, right, top, bottom) = (76.0, 604.0, 72.0, 344.0);
    let mut out = chart_header(640, 400, &visual.title);
    draw_grid(
        &mut out,
        GridRange {
            x_min: x_range[0],
            x_max: x_range[1],
            y_min: y_range[0],
            y_max: y_range[1],
        },
        PlotArea {
            left,
            right,
            top,
            bottom,
        },
        true,
        true,
    );
    let origin_x = scale(0.0, x_range[0], x_range[1], left, right);
    let origin_y = scale(0.0, y_range[0], y_range[1], top, bottom);
    for (index, vector) in visual.vectors.iter().enumerate() {
        let end_x = scale(vector.dx, x_range[0], x_range[1], left, right);
        let end_y = scale(vector.dy, y_range[0], y_range[1], top, bottom);
        let color = CHART_COLORS[index % CHART_COLORS.len()];
        out.push_format(format_args!(
            "<line x1=\"{origin_x:.2}\" y1=\"{origin_y:.2}\" x2=\"{end_x:.2}\" y2=\"{end_y:.2}\" stroke=\"{color}\" stroke-width=\"2.8\" marker-end=\"url(#arrow)\"/>\n"
        ));
        if !vector.label.is_empty() {
            out.push_format(format_args!(
                "<text x=\"{:.2}\" y=\"{:.2}\" class=\"label\">{}</text>\n",
                end_x + 8.0,
                end_y - 8.0,
                escape(&vector.label)
            ));
        }
    }
    out.push_str("</svg>");
    out
}

fn bars_svg(visual: &QuestionVisual) -> String {
    let max_value = visual
        .bars
        .iter()
        .map(|bar| bar.value)
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let min_value = visual
        .bars
        .iter()
        .map(|bar| bar.value)
        .fold(0.0_f64, f64::min)
        .min(0.0);
    let top_value = if max_value > 0.0 {
        max_value * 1.15
    } else {
        1.0
    };
    let bottom_value = if min_value < 0.0 {
        min_value * 1.15
    } else {
        0.0
    };
    let (left, right, top, bottom) = (76.0, 604.0, 84.0, 318.0);
    let mut out = chart_header(640, 360, &visual.title);
    draw_grid(
        &mut out,
        GridRange {
            x_min: -0.5,
            x_max: visual.bars.len().max(1) as f64 - 0.5,
            y_min: bottom_value,
            y_max: top_value,
        },
        PlotArea {
            left,
            right,
            top,
            bottom,
        },
        false,
        false,
    );
    let slot = (right - left) / visual.bars.len().max(1) as f64;
    let width = (slot * 0.62).max(4.0);
    for (index, bar) in visual.bars.iter().enumerate() {
        let center = left + slot * (index as f64 + 0.5);
        let x = center - width / 2.0;
        let value_y = scale(bar.value, top_value, bottom_value, top, bottom);
        let zero_y = scale(0.0, top_value, bottom_value, top, bottom);
        let y = value_y.min(zero_y);
        let height = (value_y - zero_y).abs().max(1.0);
        let color = CHART_COLORS[index % CHART_COLORS.len()];
        out.push_format(format_args!(
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{width:.2}\" height=\"{height:.2}\" fill=\"{color}\"/>\n<text x=\"{center:.2}\" y=\"{:.2}\" text-anchor=\"middle\" class=\"small\">{}</text>\n<text x=\"{center:.2}\" y=\"{:.2}\" text-anchor=\"middle\" class=\"label\">{}</text>\n",
            y - 6.0,
            format_number(bar.value),
            bottom + 22.0,
            escape(&bar.label)
        ));
    }
    out.push_str("</svg>");
    out
}

#[derive(Clone, Copy)]
struct GridRange {
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
}

#[derive(Clone, Copy)]
struct PlotArea {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

fn draw_grid(
    out: &mut String,
    range: GridRange,
    area: PlotArea,
    show_x_labels: bool,
    show_y_axis: bool,
) {
    let GridRange {
        x_min,
        x_max,
        y_min,
        y_max,
    } = range;
    let PlotArea {
        left,
        right,
        top,
        bottom,
    } = area;
    for tick in 0..=5 {
        let fraction = f64::from(tick) / 5.0;
        let x = left + (right - left) * fraction;
        let value = x_min + (x_max - x_min) * fraction;
        out.push_format(format_args!(
            "<line x1=\"{x:.2}\" y1=\"{top:.2}\" x2=\"{x:.2}\" y2=\"{bottom:.2}\" class=\"grid\"/>\n"
        ));
        if show_x_labels {
            out.push_format(format_args!(
                "<text x=\"{x:.2}\" y=\"{:.2}\" text-anchor=\"middle\" class=\"tick\">{}</text>\n",
                bottom + 20.0,
                format_number(value)
            ));
        }
        let y = top + (bottom - top) * fraction;
        let y_value = y_max - (y_max - y_min) * fraction;
        out.push_format(format_args!(
            "<line x1=\"{left:.2}\" y1=\"{y:.2}\" x2=\"{right:.2}\" y2=\"{y:.2}\" class=\"grid\"/>\n<text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"end\" class=\"tick\">{}</text>\n",
            left - 8.0,
            y + 4.0,
            format_number(y_value)
        ));
    }
    let x_axis = if (y_min..=y_max).contains(&0.0) {
        scale(0.0, y_max, y_min, top, bottom)
    } else {
        bottom
    };
    let y_axis = if (x_min..=x_max).contains(&0.0) {
        scale(0.0, x_min, x_max, left, right)
    } else {
        left
    };
    out.push_format(format_args!(
        "<line x1=\"{left:.2}\" y1=\"{x_axis:.2}\" x2=\"{right:.2}\" y2=\"{x_axis:.2}\" class=\"axis\"/>\n"
    ));
    if show_y_axis {
        out.push_format(format_args!(
            "<line x1=\"{y_axis:.2}\" y1=\"{top:.2}\" x2=\"{y_axis:.2}\" y2=\"{bottom:.2}\" class=\"axis\"/>\n"
        ));
    }
}

fn scale(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    let span = from_max - from_min;
    let fraction = if span.abs() < f64::EPSILON {
        0.0
    } else {
        (value - from_min) / span
    };
    to_min + (to_max - to_min) * fraction
}

fn format_number(value: f64) -> String {
    if value.abs() < 1e-9 {
        return "0".to_owned();
    }
    if (value - value.round()).abs() < 1e-9 {
        return format!("{value:.0}");
    }
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Render the current lesson plan as a vertical flow chart.
pub fn lesson_flow_svg(lesson: &LessonState) -> String {
    let Some(plan) = &lesson.plan else {
        return placeholder_svg(
            "No lesson plan yet",
            "Finish the pretest to build the lesson map.",
        );
    };
    let width = 1000_u32;
    let width_i = i32::try_from(width).unwrap_or(i32::MAX);
    let margin = 52_i32;
    let box_x = 64_i32;
    let box_w = width_i - box_x * 2;
    let box_h = 92_i32;
    let gap = 34_i32;
    let start_y = 112_i32;
    let height = start_y as u32
        + u32::try_from(plan.steps.len()).unwrap_or(1) * u32::try_from(box_h + gap).unwrap_or(1)
        + 38;
    let mut out = svg_header(width, height.max(220));
    out.push_format(format_args!(
        "<text x=\"{margin}\" y=\"44\" class=\"title\">{}</text>",
        escape(&lesson.title)
    ));
    out.push_format(format_args!(
        "<text x=\"{margin}\" y=\"72\" class=\"muted\">{}</text>",
        escape(&format!("{} · lesson map", lesson.subject_title))
    ));
    out.push_format(format_args!(
        "<text x=\"{}\" y=\"72\" text-anchor=\"end\" class=\"muted\">{} steps</text>",
        width_i - margin,
        plan.steps.len()
    ));
    for (index, step) in plan.steps.iter().enumerate() {
        let y = start_y + i32::try_from(index).unwrap_or(0) * (box_h + gap);
        let (color, status) = match step.status {
            StepStatus::Done => (SUCCESS, "understood"),
            StepStatus::Shaky => (WARNING, "shaky"),
            StepStatus::Blocked => (ERROR, "set aside"),
            StepStatus::Pending => (MUTED, "not started"),
        };
        out.push_format(format_args!(
            "<rect x=\"{box_x}\" y=\"{y}\" width=\"{box_w}\" height=\"{box_h}\" rx=\"12\" fill=\"{PANEL}\" stroke=\"{BORDER}\"/>"
        ));
        out.push_format(format_args!(
            "<rect x=\"{box_x}\" y=\"{y}\" width=\"7\" height=\"{box_h}\" rx=\"3\" fill=\"{color}\"/>"
        ));
        out.push_format(format_args!(
            "<text x=\"{}\" y=\"{}\" class=\"step\">Step {} · {}</text>",
            box_x + 24,
            y + 31,
            index + 1,
            escape(&step.concept)
        ));
        out.push_format(format_args!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"end\" class=\"status\" fill=\"{TEXT}\">{status}</text>",
            box_x + box_w - 20,
            y + 31
        ));
        let objective = wrap(&step.objective, 92);
        for (line_index, line) in objective.iter().take(2).enumerate() {
            out.push_format(format_args!(
                "<text x=\"{}\" y=\"{}\" class=\"body\">{}</text>",
                box_x + 24,
                y + 56 + i32::try_from(line_index).unwrap_or(0) * 20,
                escape(line)
            ));
        }
        if !step.depends_on.is_empty() {
            out.push_format(format_args!(
                "<text x=\"{}\" y=\"{}\" class=\"muted\">depends on {}</text>",
                box_x + 24,
                y + 80,
                escape(&step.depends_on.join(", "))
            ));
        }
        if index + 1 < plan.steps.len() {
            let arrow_x = width_i / 2;
            let arrow_y = y + box_h;
            out.push_format(format_args!(
                "<line x1=\"{arrow_x}\" y1=\"{arrow_y}\" x2=\"{arrow_x}\" y2=\"{}\" stroke=\"{FAINT}\" stroke-width=\"2\" marker-end=\"url(#arrow)\"/>",
                arrow_y + gap - 6
            ));
        }
    }
    out.push_str("</svg>");
    out
}

/// Render every lesson in a subject as an expanding dependency map.
pub fn lesson_network_svg(
    lessons: &[LessonState],
    focus_id: Option<&str>,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
) -> String {
    if lessons.is_empty() {
        return placeholder_svg("No lessons yet", "Start a lesson to build the lesson flow.");
    }
    let ids: std::collections::BTreeMap<&str, usize> = lessons
        .iter()
        .enumerate()
        .map(|(index, lesson)| (lesson.id.as_str(), index))
        .collect();
    let mut concept_owner: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    for (index, lesson) in lessons.iter().enumerate() {
        if let Some(plan) = &lesson.plan {
            for step in &plan.steps {
                concept_owner
                    .entry(step.concept.to_lowercase())
                    .or_insert(index);
            }
        }
    }
    let mut edges: Vec<(usize, usize, String)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (index, lesson) in lessons.iter().enumerate() {
        for id in &lesson.followups {
            if let Some(&child) = ids.get(id.as_str())
                && seen.insert((index, child, "next topic".to_owned()))
            {
                edges.push((index, child, "next topic".to_owned()));
            }
        }
        if let Some(plan) = &lesson.plan {
            for step in &plan.steps {
                for dependency in &step.depends_on {
                    if let Some(&owner) = concept_owner.get(&dependency.to_lowercase())
                        && owner != index
                        && seen.insert((owner, index, dependency.clone()))
                    {
                        edges.push((owner, index, dependency.clone()));
                    }
                }
            }
        }
    }
    let mut levels = vec![0_usize; lessons.len()];
    for _ in 0..lessons.len() {
        let mut changed = false;
        for (from, to, _) in &edges {
            if levels[*to] < levels[*from].saturating_add(1) && levels[*from] < lessons.len() - 1 {
                levels[*to] = levels[*from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let columns = levels.iter().max().map_or(1, |level| level + 1);
    let used_columns = columns.min(BAND_COLUMNS);
    let mut rows = vec![0_usize; columns];
    for level in &levels {
        rows[*level] += 1;
    }
    let bands = columns.div_ceil(BAND_COLUMNS);
    let mut band_rows = vec![0_usize; bands];
    for (level, row) in rows.iter().enumerate() {
        band_rows[level / BAND_COLUMNS] = band_rows[level / BAND_COLUMNS].max(*row);
    }
    let node_w = 250_i32;
    let node_h = 96_i32;
    let column_gap = 76_i32;
    let row_gap = 34_i32;
    let band_gap = 90_i32;
    let margin = 60_i32;
    let top = 128_i32;
    let width = u32::try_from(
        margin * 2
            + i32::try_from(used_columns).unwrap_or(1) * node_w
            + i32::try_from(used_columns.saturating_sub(1)).unwrap_or(0) * column_gap,
    )
    .unwrap_or(1600)
    .max(1200);
    let content_height = band_rows
        .iter()
        .filter(|rows| **rows > 0)
        .map(|rows| {
            i32::try_from(*rows).unwrap_or(1) * node_h
                + i32::try_from(rows.saturating_sub(1)).unwrap_or(0) * row_gap
        })
        .sum::<i32>()
        + i32::try_from(bands.saturating_sub(1)).unwrap_or(0) * band_gap;
    let height = u32::try_from(top + content_height + margin)
        .unwrap_or(900)
        .max(520);
    let mut band_y = vec![top; bands];
    for band in 1..bands {
        let previous = band - 1;
        let previous_height = i32::try_from(band_rows[previous]).unwrap_or(1) * node_h
            + i32::try_from(band_rows[previous].saturating_sub(1)).unwrap_or(0) * row_gap;
        band_y[band] = band_y[previous] + previous_height + band_gap;
    }
    let mut next_row = vec![0_usize; columns];
    let mut positions = vec![(0_i32, 0_i32); lessons.len()];
    for (index, level) in levels.iter().enumerate() {
        let row = next_row[*level];
        next_row[*level] += 1;
        let band = *level / BAND_COLUMNS;
        let column = *level % BAND_COLUMNS;
        let x = margin + i32::try_from(column).unwrap_or(0) * (node_w + column_gap);
        let y = band_y[band] + i32::try_from(row).unwrap_or(0) * (node_h + row_gap);
        positions[index] = (x, y);
    }
    let view_width = width as f32 / zoom.max(0.35);
    let view_height = height as f32 / zoom.max(0.35);
    let center_x = width as f32 / 2.0 + pan_x;
    let center_y = height as f32 / 2.0 + pan_y;
    let view_x = center_x - view_width / 2.0;
    let view_y = center_y - view_height / 2.0;
    let mut out = svg_header_viewbox(
        1400,
        900,
        &format!("{view_x:.1} {view_y:.1} {view_width:.1} {view_height:.1}"),
    );
    out.push_format(format_args!(
        "<text x=\"{margin}\" y=\"48\" class=\"title\">Lesson flow</text>"
    ));
    out.push_format(format_args!(
        "<text x=\"{margin}\" y=\"76\" class=\"muted\">{} lessons · drag to pan · scroll to zoom</text>",
        lessons.len()
    ));
    for (from, to, label) in &edges {
        let (x1, y1) = positions[*from];
        let (x2, y2) = positions[*to];
        if levels[*from] / BAND_COLUMNS == levels[*to] / BAND_COLUMNS {
            let start_x = x1 + node_w;
            let start_y = y1 + node_h / 2;
            let end_x = x2;
            let end_y = y2 + node_h / 2;
            if start_x <= end_x {
                out.push_format(format_args!(
                    "<path d=\"M {start_x} {start_y} C {} {start_y}, {} {end_y}, {end_x} {end_y}\" fill=\"none\" stroke=\"{FAINT}\" stroke-width=\"2\" marker-end=\"url(#arrow)\"/>",
                    start_x + (end_x - start_x) / 2,
                    end_x - (end_x - start_x) / 2
                ));
            } else {
                let side = if start_y < end_y { 1 } else { -1 };
                out.push_format(format_args!(
                    "<path d=\"M {start_x} {start_y} C {} {}, {} {}, {end_x} {end_y}\" fill=\"none\" stroke=\"{FAINT}\" stroke-width=\"2\" marker-end=\"url(#arrow)\"/>",
                    start_x + 46,
                    start_y + side * 46,
                    end_x - 46,
                    end_y - side * 46
                ));
            }
            if !label.is_empty() {
                let mx = (x1 + node_w + x2) / 2;
                let my = i32::midpoint(y1, y2) + node_h / 2;
                out.push_format(format_args!(
                    "<text x=\"{mx}\" y=\"{my}\" text-anchor=\"middle\" class=\"edge\">{}</text>",
                    escape(&truncate(label, 26))
                ));
            }
        } else {
            let start_x = x1 + node_w / 2;
            let start_y = y1 + node_h;
            let end_x = x2 + node_w / 2;
            let end_y = y2;
            out.push_format(format_args!(
                "<path d=\"M {start_x} {start_y} C {start_x} {}, {end_x} {}, {end_x} {end_y}\" fill=\"none\" stroke=\"{FAINT}\" stroke-width=\"2\" marker-end=\"url(#arrow)\"/>",
                start_y + band_gap / 2,
                end_y - band_gap / 2
            ));
            if !label.is_empty() {
                out.push_format(format_args!(
                    "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" class=\"edge\">{}</text>",
                    i32::midpoint(start_x, end_x),
                    i32::midpoint(start_y, end_y),
                    escape(&truncate(label, 26))
                ));
            }
        }
    }
    for (index, lesson) in lessons.iter().enumerate() {
        let (x, y) = positions[index];
        let focused = focus_id.is_some_and(|id| id == lesson.id);
        let (status, color) = match lesson.phase {
            crate::model::Phase::Done => ("finished", SUCCESS),
            crate::model::Phase::Practice => ("practice", WARNING),
            crate::model::Phase::Teach => ("teaching", TEAL),
            crate::model::Phase::Plan => ("planning", ACCENT),
            crate::model::Phase::Measure => ("pretest", MUTED),
        };
        out.push_format(format_args!(
            "<rect x=\"{x}\" y=\"{y}\" width=\"{node_w}\" height=\"{node_h}\" rx=\"12\" fill=\"{PANEL}\" stroke=\"{}\" stroke-width=\"{}\"/>",
            if focused { ACCENT } else { BORDER },
            if focused { 2.6 } else { 1.2 }
        ));
        out.push_format(format_args!(
            "<rect x=\"{x}\" y=\"{y}\" width=\"7\" height=\"{node_h}\" rx=\"3\" fill=\"{color}\"/>"
        ));
        for (line, text) in wrap(&lesson.title, 27).into_iter().take(2).enumerate() {
            out.push_format(format_args!(
                "<text x=\"{}\" y=\"{}\" class=\"node-title\">{}</text>",
                x + 16,
                y + 29 + i32::try_from(line).unwrap_or(0) * 20,
                escape(&text)
            ));
        }
        let answers = lesson.answers.len();
        let steps = lesson.plan.as_ref().map_or(0, |plan| plan.steps.len());
        out.push_format(format_args!(
            "<text x=\"{}\" y=\"{}\" class=\"muted\">{status} · {answers} questions · {steps} steps</text>",
            x + 16,
            y + 80
        ));
    }
    out.push_str("</svg>");
    out
}

pub fn lesson_network_ascii(lessons: &[LessonState]) -> String {
    if lessons.is_empty() {
        return "No lessons yet. Finish a pretest to build the lesson flow.".to_owned();
    }
    let mut out = String::new();
    for (index, lesson) in lessons.iter().enumerate() {
        out.push_format(format_args!(
            "{}. {} [{}]\n",
            index + 1,
            lesson.title,
            lesson.student_state()
        ));
    }
    for lesson in lessons {
        for id in &lesson.followups {
            if let Some(next) = lessons.iter().find(|candidate| candidate.id == *id) {
                out.push_format(format_args!("  {} -> {}\n", lesson.title, next.title));
            }
        }
    }
    out
}

/// Render subjects and their links as a circular graph.
pub fn subject_graph_svg(graph: &SubjectGraph, focus_slug: Option<&str>) -> String {
    let width = 1100_u32;
    let height = 760_u32;
    if graph.nodes.is_empty() {
        return placeholder_svg(
            "No subjects yet",
            "Start a lesson to build the subject graph.",
        );
    }
    let mut out = svg_header(width, height);
    out.push_format(format_args!(
        "<text x=\"52\" y=\"44\" class=\"title\">Subject links</text>"
    ));
    out.push_format(format_args!(
        "<text x=\"52\" y=\"72\" class=\"muted\">Shared concepts and dependencies found across sessions</text>"
    ));
    let center_x = width as f32 / 2.0;
    let center_y = height as f32 / 2.0 + 20.0;
    let radius = if graph.nodes.len() <= 4 { 210.0 } else { 258.0 };
    let positions: Vec<(f32, f32)> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let angle = -std::f32::consts::FRAC_PI_2
                + std::f32::consts::TAU * index as f32 / graph.nodes.len() as f32;
            (
                center_x + radius * angle.cos(),
                center_y + radius * angle.sin(),
            )
        })
        .collect();
    let node_by_title = |title: &str| {
        graph
            .nodes
            .iter()
            .position(|node| node.title.eq_ignore_ascii_case(title))
    };
    let mut seen_edges = std::collections::BTreeSet::new();
    for edge in &graph.edges {
        let (Some(from), Some(to)) = (node_by_title(&edge.from), node_by_title(&edge.to)) else {
            continue;
        };
        if from == to {
            continue;
        }
        let key = if from < to {
            format!("{from}:{to}:{}", edge.concept)
        } else {
            format!("{to}:{from}:{}", edge.concept)
        };
        if !seen_edges.insert(key) {
            continue;
        }
        let (x1, y1) = positions[from];
        let (x2, y2) = positions[to];
        let (sx, sy) = shorten_edge(x1, y1, x2, y2);
        out.push_format(format_args!(
            "<line x1=\"{sx:.1}\" y1=\"{sy:.1}\" x2=\"{x2:.1}\" y2=\"{y2:.1}\" stroke=\"{FAINT}\" stroke-width=\"1.6\" marker-end=\"url(#arrow)\"/>"
        ));
        let mx = f32::midpoint(x1, x2);
        let my = f32::midpoint(y1, y2);
        let label = if edge.concept.is_empty() {
            edge.relation.clone()
        } else {
            edge.concept.clone()
        };
        let label_width = (label.chars().count() as f32 * 7.2 + 14.0).min(260.0);
        out.push_format(format_args!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{label_width:.1}\" height=\"22\" rx=\"6\" fill=\"{BG}\" opacity=\"0.92\"/>",
            mx - label_width / 2.0,
            my - 11.0
        ));
        out.push_format(format_args!(
            "<text x=\"{mx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" class=\"edge\">{}</text>",
            my + 5.0,
            escape(&truncate(&label, 32))
        ));
    }
    for (index, node) in graph.nodes.iter().enumerate() {
        let (x, y) = positions[index];
        let focused = focus_slug.is_some_and(|slug| slug == node.slug);
        let box_w = 210.0;
        let box_h = 78.0;
        let x = x - box_w / 2.0;
        let y = y - box_h / 2.0;
        out.push_format(format_args!(
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{box_w}\" height=\"{box_h}\" rx=\"12\" fill=\"{PANEL}\" stroke=\"{}\" stroke-width=\"{}\"/>",
            if focused { ACCENT } else { BORDER },
            if focused { 2.6 } else { 1.2 }
        ));
        out.push_format(format_args!(
            "<text x=\"{:.1}\" y=\"{:.1}\" class=\"node-title\">{}</text>",
            x + 14.0,
            y + 29.0,
            escape(&truncate(&node.title, 28))
        ));
        out.push_format(format_args!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"182\" height=\"8\" rx=\"4\" fill=\"{PANEL_RAISED}\"/>",
            x + 14.0,
            y + 45.0
        ));
        let filled = 182.0 * f32::from(node.progress.mastery) / 100.0;
        out.push_format(format_args!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{filled:.1}\" height=\"8\" rx=\"4\" fill=\"{TEAL}\"/>",
            x + 14.0,
            y + 45.0
        ));
        out.push_format(format_args!(
            "<text x=\"{:.1}\" y=\"{:.1}\" class=\"muted\">{}% · {} lessons</text>",
            x + 14.0,
            y + 71.0,
            node.progress.mastery,
            node.progress.lessons
        ));
    }
    out.push_str("</svg>");
    out
}

pub fn lesson_flow_ascii(lesson: &LessonState) -> String {
    let Some(plan) = &lesson.plan else {
        return "No lesson plan yet. Finish the pretest to build the lesson map.".to_owned();
    };
    let mut out = String::new();
    out.push_format(format_args!("{}\n\n", lesson.title));
    for (index, step) in plan.steps.iter().enumerate() {
        let status = match step.status {
            StepStatus::Done => "understood",
            StepStatus::Shaky => "shaky",
            StepStatus::Blocked => "set aside",
            StepStatus::Pending => "not started",
        };
        out.push_format(format_args!(
            "┌─ {}. {} · {status} ─\n",
            index + 1,
            step.concept
        ));
        for line in wrap(&step.objective, 56).iter().take(2) {
            out.push_format(format_args!("│ {line}\n"));
        }
        if !step.depends_on.is_empty() {
            out.push_format(format_args!(
                "│ depends on {}\n",
                step.depends_on.join(", ")
            ));
        }
        out.push_str("└────────────────────────────────────────────────────\n");
        if index + 1 < plan.steps.len() {
            out.push_str("                       ▼\n");
        }
    }
    out
}

pub fn subject_graph_ascii(graph: &SubjectGraph, focus_slug: Option<&str>) -> String {
    if graph.nodes.is_empty() {
        return "No subjects yet. Start a lesson to build the subject graph.".to_owned();
    }
    let mut out = String::new();
    for node in &graph.nodes {
        let marker = if focus_slug.is_some_and(|slug| slug == node.slug) {
            "▶"
        } else {
            " "
        };
        out.push_format(format_args!(
            "{marker} {:<28} {:>3}%  {} lessons\n",
            truncate(&node.title, 28),
            node.progress.mastery,
            node.progress.lessons
        ));
        for edge in graph.edges_for(&node.slug) {
            let other = if edge.from == node.title {
                &edge.to
            } else {
                &edge.from
            };
            out.push_format(format_args!(
                "    {} {} · {}\n",
                if edge.from == node.title {
                    "→"
                } else {
                    "←"
                },
                other,
                if edge.concept.is_empty() {
                    edge.relation.clone()
                } else {
                    edge.concept.clone()
                }
            ));
        }
    }
    out
}

static FONT_RESOLVER: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
    usvg::FontdbResolver::new(|| {
        let mut database = usvg::fontdb::Database::new();
        for path in [
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ] {
            if std::path::Path::new(path).exists() {
                let _ = database.load_font_file(path);
            }
        }
        if database.faces().next().is_none() {
            database.load_system_fonts();
        }
        database
    })
});

/// Force model-authored diagrams onto a white page with dark text.
pub fn whiteboard_svg(svg: &str) -> String {
    let Some(close) = svg.find('>') else {
        return svg.to_owned();
    };
    if svg[..=close].trim_end().ends_with("/>") {
        return svg.to_owned();
    }
    let mut out = String::with_capacity(svg.len() + 160);
    out.push_str(&svg[..=close]);
    out.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/><style>text,tspan{fill:#000000 !important;}</style>");
    out.push_str(&svg[close + 1..]);
    out
}

pub fn rasterize(svg: &str) -> Result<DynamicImage> {
    rasterize_zoomed(svg, 1.0)
}

pub fn rasterize_zoomed(svg: &str, zoom: f32) -> Result<DynamicImage> {
    let options = usvg::Options {
        font_family: "DejaVu Sans".to_owned(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        font: &*FONT_RESOLVER,
        ..usvg::Resolvers::default()
    };
    let tree =
        usvg::Tree::from_str(svg, &options, &resolvers).context("parsing the generated SVG")?;
    let size = tree.size().to_int_size();
    if size.width() == 0 || size.height() == 0 {
        anyhow::bail!("the generated SVG has no size");
    }
    let mut scale = zoom.clamp(0.5, 4.0);
    let max_scale = 4096.0 / (size.width() as f32).max(size.height() as f32);
    scale = scale.min(max_scale);
    let target_width = (size.width() as f32 * scale).ceil().max(1.0) as u32;
    let target_height = (size.height() as f32 * scale).ceil().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_width, target_height)
        .context("allocating the SVG bitmap")?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().context("encoding the SVG bitmap")?;
    image::load_from_memory(&png).context("decoding the SVG bitmap")
}

fn svg_header(width: u32, height: u32) -> String {
    svg_header_viewbox(width, height, &format!("0 0 {width} {height}"))
}

fn svg_header_viewbox(width: u32, height: u32, view_box: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{view_box}">
<defs>
  <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
    <path d="M 0 0 L 10 5 L 0 10 z" fill="{FAINT}"/>
  </marker>
  <style>
    .title {{ fill: {TEXT}; font-family: "DejaVu Sans", sans-serif; font-size: 28px; font-weight: 700; }}
    .step {{ fill: {TEXT}; font-family: "DejaVu Sans", sans-serif; font-size: 18px; font-weight: 650; }}
    .node-title {{ fill: {TEXT}; font-family: "DejaVu Sans", sans-serif; font-size: 16px; font-weight: 650; }}
    .body {{ fill: {MUTED}; font-family: "DejaVu Sans", sans-serif; font-size: 15px; }}
    .muted {{ fill: {MUTED}; font-family: "DejaVu Sans", sans-serif; font-size: 13px; }}
    .edge {{ fill: {MUTED}; font-family: "DejaVu Sans", sans-serif; font-size: 12px; }}
    .status {{ font-family: "DejaVu Sans", sans-serif; font-size: 12px; font-weight: 600; }}
  </style>
</defs>
<rect width="100%" height="100%" fill="{BG}"/>
"#
    )
}

fn placeholder_svg(title: &str, detail: &str) -> String {
    let width = 900_u32;
    let height = 300_u32;
    let mut out = svg_header(width, height);
    out.push_format(format_args!(
        r#"<rect x="60" y="74" width="780" height="152" rx="16" fill="{PANEL}" stroke="{BORDER}"/>
<text x="88" y="134" class="title">{}</text>
<text x="88" y="170" class="body">{}</text>"#,
        escape(title),
        escape(detail)
    ));
    out.push_str("</svg>");
    out
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_owned();
    }
    let mut out: String = value.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn wrap(value: &str, max: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in value.split_whitespace() {
        let next_len =
            current.chars().count() + usize::from(!current.is_empty()) + word.chars().count();
        if next_len > max && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Shortens a line from the centre of a node toward another node.
fn shorten_edge(x1: f32, y1: f32, x2: f32, y2: f32) -> (f32, f32) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let distance = (dx * dx + dy * dy).sqrt().max(1.0);
    let scale = 118.0 / distance;
    (x1 + dx * scale, y1 + dy * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LessonPlan, PlanStep, QuestionSpec};

    fn question(concept: &str, prompt: &str) -> QuestionSpec {
        QuestionSpec {
            prompt: prompt.to_owned(),
            options: vec![
                "one".to_owned(),
                "two".to_owned(),
                "three".to_owned(),
                "four".to_owned(),
            ],
            correct_index: 0,
            explanation: "one".to_owned(),
            concept: concept.to_owned(),
            hints: Vec::new(),
            formulas: Vec::new(),
            difficulty: 1,
            visual: None,
            visual_svg: String::new(),
            visual_alt: String::new(),
        }
    }

    fn lesson() -> LessonState {
        let step = PlanStep {
            lab: None,
            concept: "matrices".to_owned(),
            depends_on: Vec::new(),
            objective: "Understand why a matrix acts on a vector.".to_owned(),
            prediction: question("matrices", "predict"),
            explanation: "A matrix is a linear map.".to_owned(),
            check: question("matrices", "check"),
            misconceptions: Vec::new(),
            status: StepStatus::Done,
            repairs: 0,
        };
        LessonState {
            title: "Vectors & <spaces>".to_owned(),
            subject_title: "Geometry".to_owned(),
            plan: Some(LessonPlan {
                title: "Vectors".to_owned(),
                steps: vec![step],
                ..LessonPlan::default()
            }),
            ..LessonState::default()
        }
    }

    #[test]
    fn lesson_svg_escapes_and_rasterizes() {
        let svg = lesson_flow_svg(&lesson());
        assert!(svg.contains("Vectors &amp; &lt;spaces&gt;"));
        assert!(svg.contains("#ffffff"));
        let image = rasterize(&svg).expect("rasterized lesson map");
        assert!(image.width() > 100);
        assert!(image.height() > 100);
    }

    #[test]
    fn scatter_points_have_escaped_axis_labels_and_inspectable_values() {
        let mut plot: QuestionVisual = serde_json::from_str(r#"{"kind":"function_plot","x_label":"Time <s>","y_label":"Distance (m)","x_range":[0,5],"y_range":[0,10],"markers":[{"label":"A","x":1,"y":2}]}"#).unwrap();
        let svg = structured_visual_svg(&plot).unwrap();
        assert!(svg.contains("Time &lt;s&gt;") && svg.contains("Distance (m)"));
        assert_eq!(inspection_rows(&plot), ["A  (1, 2)"]);
        plot.markers[0].y = None;
        assert!(plot.validate().is_err());
    }

    #[test]
    fn structured_visuals_render_white_charts() {
        let plot = QuestionVisual {
            kind: VisualKind::FunctionPlot,
            alt: "A parabola".to_owned(),
            x_range: Some([-2.0, 2.0]),
            y_range: Some([0.0, 4.0]),
            series: vec![crate::model::VisualSeries {
                expression: "x^2".to_owned(),
                label: "y = x^2".to_owned(),
            }],
            markers: vec![crate::model::VisualMarker {
                x: 1.0,
                y: Some(1.0),
                label: "(1, 1)".to_owned(),
            }],
            ..QuestionVisual::default()
        };
        let svg = structured_visual_svg(&plot).unwrap();
        assert!(svg.contains("#ffffff"));
        assert!(svg.contains("<path"));
        eprintln!("{svg}");
        assert!(rasterize(&svg).is_ok());

        let line = QuestionVisual {
            kind: VisualKind::NumberLine,
            min: Some(0.0),
            max: Some(10.0),
            markers: vec![crate::model::VisualMarker {
                x: 3.0,
                y: None,
                label: "3".to_owned(),
            }],
            ..QuestionVisual::default()
        };
        let svg = structured_visual_svg(&line).unwrap();
        assert!(svg.contains('3'));
        assert!(rasterize(&svg).is_ok());

        let vectors = QuestionVisual {
            kind: VisualKind::Vectors,
            vectors: vec![crate::model::VisualVector {
                dx: 2.0,
                dy: 3.0,
                label: "v".to_owned(),
            }],
            ..QuestionVisual::default()
        };
        let svg = structured_visual_svg(&vectors).unwrap();
        assert!(svg.contains("arrow"));
        assert!(rasterize(&svg).is_ok());

        let bars = QuestionVisual {
            kind: VisualKind::Bars,
            bars: vec![crate::model::VisualBar {
                label: "A".to_owned(),
                value: 4.0,
            }],
            ..QuestionVisual::default()
        };
        let svg = structured_visual_svg(&bars).unwrap();
        assert!(svg.contains("<rect"));
        assert!(rasterize(&svg).is_ok());

        let flow = QuestionVisual {
            kind: VisualKind::Flowchart,
            title: "Process".to_owned(),
            nodes: vec![
                crate::model::FlowchartNode {
                    id: "start".to_owned(),
                    label: "Start".to_owned(),
                    detail: "Input".to_owned(),
                },
                crate::model::FlowchartNode {
                    id: "end".to_owned(),
                    label: "End".to_owned(),
                    detail: "Output".to_owned(),
                },
            ],
            edges: vec![crate::model::FlowchartEdge {
                from: "start".to_owned(),
                to: "end".to_owned(),
                label: "then".to_owned(),
            }],
            ..QuestionVisual::default()
        };
        assert!(
            inspection_rows(&flow)
                .iter()
                .any(|r| r.contains("Start → End  then"))
        );
        let svg = structured_visual_svg(&flow).unwrap();
        assert!(svg.contains("Process"));
        assert!(svg.contains("then"));
        assert!(rasterize(&svg).is_ok());
    }

    #[test]
    fn lesson_network_renders_lessons_and_followups() {
        let mut first = lesson();
        first.id = "first".to_owned();
        first.followups = vec!["second".to_owned()];
        let mut second = lesson();
        second.id = "second".to_owned();
        second.title = "Matrices".to_owned();
        second.phase = crate::model::Phase::Done;
        let svg = lesson_network_svg(&[first, second], Some("second"), 1.0, 0.0, 0.0);
        assert!(svg.contains("Lesson flow"));
        assert!(svg.contains("Matrices"));
        assert!(svg.contains("next topic"));
        assert!(rasterize(&svg).is_ok());
        let ascii = lesson_network_ascii(&[lesson(), lesson()]);
        assert!(ascii.contains("Vectors"));
    }

    #[test]
    fn whiteboard_svg_adds_white_page_and_dark_text() {
        let svg = "<svg viewBox=\"0 0 600 360\"><text>graph</text></svg>";
        let prepared = whiteboard_svg(svg);
        assert!(prepared.contains("fill=\"#ffffff\""));
        assert!(prepared.contains("fill:#000000"));
        assert!(prepared.contains("<text>graph</text>"));
    }

    #[test]
    fn ascii_fallbacks_have_steps() {
        let lesson = lesson();
        assert!(lesson_flow_ascii(&lesson).contains("matrices"));
        assert!(subject_graph_ascii(&SubjectGraph::default(), None).contains("No subjects"));
    }
}

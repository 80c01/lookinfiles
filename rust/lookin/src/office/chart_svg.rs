//! The charts of Office documents as SVG (office/chart_svg.rs): bars, lines,
//! areas, pies, rings, points, read from the values that the document keeps
//! beside each chart. 3D charts are drawn flat, the other kinds not at all.

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::xml_local;
use crate::glib::{self, MarkupFlow, MarkupHandler};
use crate::office::pptx_build::PptxTheme;
use crate::office::pptx_theme::{change_luminance, parse_color, Attrs, SCHEME_NAMES};
use crate::office::spreadsheet::spreadsheet_format_number;

const MAX_PART: usize = 32 * 1024 * 1024;
const MAX_SERIES: usize = 100;
/// Points kept of a series
const MAX_POINTS: usize = 4000;
/// Categories whose bars and points are drawn at most
const MAX_CATEGORIES: usize = 1000;

// What Office gives to what has no colour of its own
const TEXT: u32 = 0x595959;
const GRID: u32 = 0xD9D9D9;
const AXIS: u32 = 0xBFBFBF;
const FONT: f64 = 12.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ChartKind {
    #[default]
    Column,
    /// Bars that go right
    Bar,
    Line,
    Area,
    Pie,
    Ring,
    Scatter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Stacking {
    #[default]
    Beside,
    Stacked,
    Percent,
}

#[derive(Clone, Debug, Default)]
pub struct Series {
    pub kind: ChartKind,
    pub stacking: Stacking,
    pub name: String,
    pub categories: Vec<String>,
    /// Of a scatter chart
    pub xs: Vec<Option<f64>>,
    pub values: Vec<Option<f64>>,
    pub color: Option<u32>,
    /// Colours of single points
    pub points: Vec<(usize, u32)>,
    /// The line between the points is not drawn
    pub no_line: bool,
    /// The number of the axis of the values
    pub axis: String,
}

#[derive(Clone, Debug, Default)]
pub struct Axis {
    pub id: String,
    pub title: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub hidden: bool,
    pub format: Vec<u8>,
    /// Of values, not of categories
    pub values: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Chart {
    pub title: String,
    pub no_title: bool,
    /// Where the names of the series are: "r", "b", "t", "l"
    pub legend: Option<String>,
    pub series: Vec<Series>,
    pub axes: Vec<Axis>,
}

// --- Reading ---

struct Parse<'a> {
    theme: &'a PptxTheme,
    chart: Chart,
    open: Vec<Vec<u8>>,
    text: String,
    /// The group of series being read
    kind: Option<ChartKind>,
    stacking: Stacking,
    group_start: usize,
    axis_ids: Vec<String>,
    /// The number of the point whose value is read
    point: usize,
    format: Vec<u8>,
    color: Option<u32>,
    /// The point that has its own colour
    own: Option<usize>,
}

impl Parse<'_> {
    fn within(&self, name: &[u8]) -> bool {
        self.open.iter().any(|n| n == name)
    }

    /// The element n levels above the last one opened
    fn up(&self, n: usize) -> &[u8] {
        self.open.len().checked_sub(n + 1).map_or(b"", |i| &self.open[i])
    }

    fn set_point(&mut self) {
        let text = std::mem::take(&mut self.text);
        let (index, format) = (self.point, &self.format);
        let (is_x, is_y) = (self.within(b"xVal"), self.within(b"val") || self.within(b"yVal"));
        let (is_category, is_name) = (self.within(b"cat"), self.within(b"tx"));
        let numeric = self.within(b"numCache") || self.within(b"numLit");
        let value = number(&text);
        let category = match value.filter(|_| numeric && is_category) {
            Some(v) => {
                glib::lossy(&spreadsheet_format_number(v, 0, Some(format).filter(|f| !f.is_empty()).map(|f| &f[..])))
            }
            None => text.clone(),
        };
        let Some(s) = self.chart.series.last_mut().filter(|_| index < MAX_POINTS) else { return };
        fn put<T: Clone>(all: &mut Vec<T>, index: usize, empty: T, v: T) {
            all.resize(all.len().max(index + 1), empty);
            all[index] = v;
        }
        if is_x {
            put(&mut s.xs, index, None, value);
        } else if is_y {
            put(&mut s.values, index, None, value);
        } else if is_category {
            put(&mut s.categories, index, String::new(), category);
        } else if is_name {
            s.name.push_str(&text);
        }
    }

    /// The colour just read goes to the series, or to a point
    fn end_fill(&mut self) {
        let Some(color) = self.color.take() else { return };
        if self.up(0) != b"spPr" && !(self.up(0) == b"ln" && self.up(1) == b"spPr") {
            return;
        }
        let of_line = self.up(0) == b"ln";
        let owner = self.up(if of_line { 2 } else { 1 }).to_vec();
        let Some(s) = self.chart.series.last_mut() else { return };
        let lines = matches!(s.kind, ChartKind::Line | ChartKind::Scatter);
        match &owner[..] {
            // Of a line, the colour is that of the line; of a bar, not that
            // of its border
            b"ser" if of_line == lines => s.color = Some(color),
            b"dPt" if !of_line => {
                if let Some(i) = self.own {
                    s.points.push((i, color));
                }
            }
            // The points of a chart without lines
            b"marker" if !of_line && lines && (s.color.is_none() || s.no_line) => s.color = Some(color),
            _ => {}
        }
    }
}

impl MarkupHandler for Parse<'_> {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let (name, a) = (xml_local(name), Attrs(attrs));
        let val = || a.get(b"val").map(glib::lossy).unwrap_or_default();
        let kind = match name {
            b"barChart" | b"bar3DChart" => Some(ChartKind::Column),
            b"lineChart" | b"line3DChart" | b"stockChart" => Some(ChartKind::Line),
            b"areaChart" | b"area3DChart" => Some(ChartKind::Area),
            b"pieChart" | b"pie3DChart" | b"ofPieChart" => Some(ChartKind::Pie),
            b"doughnutChart" => Some(ChartKind::Ring),
            b"scatterChart" | b"bubbleChart" => Some(ChartKind::Scatter),
            _ => None,
        };
        if kind.is_some() {
            (self.kind, self.stacking) = (kind, Stacking::Beside);
            self.group_start = self.chart.series.len();
            self.axis_ids.clear();
        }
        match name {
            b"barDir" if self.kind == Some(ChartKind::Column) && a.get(b"val") == Some(b"bar") => {
                self.kind = Some(ChartKind::Bar)
            }
            b"grouping" => {
                self.stacking = match a.get(b"val") {
                    Some(b"stacked") => Stacking::Stacked,
                    Some(b"percentStacked") => Stacking::Percent,
                    _ => Stacking::Beside,
                }
            }
            b"ser" => {
                if self.chart.series.len() >= MAX_SERIES {
                    return MarkupFlow::Stop;
                }
                if let Some(kind) = self.kind {
                    self.chart.series.push(Series { kind, stacking: self.stacking, ..Default::default() });
                }
            }
            b"axId" if self.kind.is_some() => self.axis_ids.push(val()),
            b"axId" => {
                if let Some(axis) = self.chart.axes.last_mut() {
                    axis.id = val();
                }
            }
            b"catAx" | b"dateAx" | b"valAx" | b"serAx" => {
                self.chart.axes.push(Axis { values: name == b"valAx", ..Default::default() });
            }
            b"min" | b"max" if self.up(0) == b"scaling" => {
                let v = number(&val());
                if let Some(axis) = self.chart.axes.last_mut() {
                    *(if name == b"min" { &mut axis.min } else { &mut axis.max }) = v;
                }
            }
            b"delete" if self.up(0).ends_with(b"Ax") => {
                if let Some(axis) = self.chart.axes.last_mut() {
                    axis.hidden = a.flag(b"val");
                }
            }
            b"numFmt" if self.up(0).ends_with(b"Ax") => {
                if let Some(axis) = self.chart.axes.last_mut() {
                    axis.format = a.get(b"formatCode").unwrap_or_default().to_vec();
                }
            }
            b"autoTitleDeleted" => self.chart.no_title = a.flag(b"val"),
            b"legend" => self.chart.legend = Some("r".to_owned()),
            b"legendPos" => self.chart.legend = Some(val()),
            b"pt" => self.point = val_index(a.get(b"idx")),
            b"dPt" => self.own = None,
            b"idx" if self.up(0) == b"dPt" => self.own = Some(val_index(a.get(b"val"))),
            b"numCache" | b"numLit" | b"strCache" => self.format.clear(),
            b"noFill" if self.up(0) == b"ln" && self.up(1) == b"spPr" && self.up(2) == b"ser" => {
                if let Some(s) = self.chart.series.last_mut() {
                    s.no_line = true;
                }
            }
            b"srgbClr" if self.within(b"solidFill") => self.color = parse_color(a.get(b"val")),
            b"schemeClr" if self.within(b"solidFill") => {
                let name = match a.get(b"val").unwrap_or_default() {
                    b"tx1" => b"dk1",
                    b"tx2" => b"dk2",
                    b"bg1" => b"lt1",
                    b"bg2" => b"lt2",
                    name => name,
                };
                self.color = SCHEME_NAMES.iter().position(|n| *n == name).map(|i| self.theme.colors[i]);
            }
            b"lumMod" => self.color = self.color.map(|c| change_luminance(c, a.num(b"val", 1e5) / 1e5, 0.0)),
            b"lumOff" => self.color = self.color.map(|c| change_luminance(c, 1.0, a.num(b"val", 0.0) / 1e5)),
            _ => {}
        }
        if matches!(name, b"v" | b"t" | b"formatCode") {
            self.text.clear();
        }
        self.open.push(name.to_vec());
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        let name = self.open.pop().unwrap_or_default();
        match &name[..] {
            b"formatCode" => self.format = std::mem::take(&mut self.text).into_bytes(),
            b"v" if self.up(0) == b"pt" || self.up(0) == b"tx" => {
                if self.within(b"title") {
                    let text = std::mem::take(&mut self.text);
                    self.add_title(&text);
                } else if self.within(b"ser") && !self.within(b"dLbls") && !self.within(b"trendline") {
                    // Of categories of several levels, the first
                    if !self.within(b"lvl") || !self.seen_level() {
                        self.set_point();
                    }
                }
            }
            b"t" if self.within(b"title") => {
                let text = std::mem::take(&mut self.text);
                self.add_title(&text);
            }
            b"solidFill" => self.end_fill(),
            b"lvl" => self.point = usize::MAX,
            n if n.ends_with(b"Chart") && n != b"chart" && self.kind.is_some() => {
                // The axis of the values is one of the two of the group
                let ids = std::mem::take(&mut self.axis_ids);
                for s in &mut self.chart.series[self.group_start..] {
                    s.kind = self.kind.unwrap_or_default();
                    s.stacking = self.stacking;
                    s.axis = ids.get(1).cloned().unwrap_or_default();
                }
                self.kind = None;
            }
            _ => {}
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        if matches!(self.up(0), b"v" | b"t" | b"formatCode") {
            self.text.push_str(&glib::lossy(text));
        }
        MarkupFlow::Go
    }
}

/// A number that can be drawn: sums and scales of it stay finite
fn number(text: &str) -> Option<f64> {
    let v: f64 = text.trim().parse().ok()?;
    (v.abs() < 1e100).then_some(if v.abs() < 1e-100 { 0.0 } else { v })
}

fn val_index(v: Option<&[u8]>) -> usize {
    v.and_then(|v| glib::lossy(v).trim().parse().ok()).unwrap_or(usize::MAX)
}

impl Parse<'_> {
    fn add_title(&mut self, text: &str) {
        let axis = self.open.iter().any(|n| n.ends_with(b"Ax"));
        let to = match self.chart.axes.last_mut().filter(|_| axis) {
            Some(a) => &mut a.title,
            None => &mut self.chart.title,
        };
        to.push_str(text);
    }

    /// Whether the category of this point has its text of a level before
    fn seen_level(&self) -> bool {
        let of = self.chart.series.last().and_then(|s| s.categories.get(self.point));
        of.is_some_and(|c| !c.is_empty())
    }
}

/// The chart of a part of the document
pub fn chart_read(zip: &ZipReader, part: &[u8], theme: &PptxTheme) -> Option<Chart> {
    let mut p = Parse {
        theme,
        chart: Chart::default(),
        open: Vec::new(),
        text: String::new(),
        kind: None,
        stacking: Stacking::Beside,
        group_start: 0,
        axis_ids: Vec::new(),
        point: 0,
        format: Vec::new(),
        color: None,
        own: None,
    };
    zip.read_xml(part, MAX_PART, true, &mut p).ok()?;
    let mut chart = p.chart;
    chart.series.retain(|s| s.values.iter().any(Option::is_some));
    (!chart.series.is_empty()).then_some(chart)
}

// --- Drawing ---

fn escape(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// About how wide a text is
fn text_width(text: &str, size: f64) -> f64 {
    text.chars().count() as f64 * size * 0.56
}

/// The text cut to a width
fn fit(text: &str, width: f64, size: f64) -> String {
    let n = (width / (size * 0.56)).max(1.0) as usize;
    if text.chars().count() <= n {
        return text.to_owned();
    }
    text.chars().take(n.saturating_sub(1)).chain(['…']).collect()
}

/// The numbers of an axis: the first, the last, their distance
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

/// Round numbers around the values
pub fn nice_scale(low: f64, high: f64, axis: Option<&Axis>, from_zero: bool) -> Scale {
    let (mut low, mut high) = (low.min(high), high.max(low));
    // Zero is shown unless the values are all far from it
    if from_zero || (low > 0.0 && low < high * 5.0 / 6.0) {
        low = low.min(0.0);
    }
    if from_zero || (high < 0.0 && high > low * 5.0 / 6.0) {
        high = high.max(0.0);
    }
    if high - low <= high.abs().max(low.abs()) * 1e-9 {
        (low, high) = if high == 0.0 { (0.0, 1.0) } else { (low - low.abs() / 2.0, high + high.abs() / 2.0) };
    }
    let (min, max) = (axis.and_then(|a| a.min), axis.and_then(|a| a.max));
    let (from, to) = (min.unwrap_or(low), max.unwrap_or(high));
    let (from, to) = if to > from { (from, to) } else { (low, high) };
    let raw = (to - from) / 5.0;
    let power = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * power).find(|s| *s >= raw * 0.999).unwrap_or(raw);
    let given = |v: Option<f64>, or: f64| v.filter(|_| to > from).unwrap_or(or);
    Scale { min: given(min, (from / step).floor() * step), max: given(max, (to / step).ceil() * step), step }
}

fn number_text(v: f64, scale: &Scale, format: &[u8]) -> String {
    let v = if v.abs() < scale.step * 1e-6 { 0.0 } else { v };
    if !format.is_empty() && format != b"General" {
        return glib::lossy(&spreadsheet_format_number(v, 0, Some(format)));
    }
    let decimals = (-scale.step.log10().floor()).clamp(0.0, 8.0) as usize;
    let text = format!("{v:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

struct Pen {
    svg: String,
}

impl Pen {
    fn text(&mut self, x: f64, y: f64, text: &str, size: f64, anchor: &str, turned: bool) {
        let turn = if turned { format!(" transform=\"rotate(-90 {x:.1} {y:.1})\"") } else { String::new() };
        self.svg.push_str(&format!(
            "<text x=\"{x:.1}\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"{size:.1}\" fill=\"#{TEXT:06x}\" text-anchor=\"{anchor}\"{turn}>{}</text>\n",
            escape(text)
        ));
    }

    fn line(&mut self, a: (f64, f64), b: (f64, f64), color: u32) {
        self.svg
            .push_str(&format!("<path d=\"M{:.1} {:.1}L{:.1} {:.1}\" stroke=\"#{color:06x}\"/>\n", a.0, a.1, b.0, b.1));
    }

    fn rectangle(&mut self, x: f64, y: f64, w: f64, h: f64, color: u32) {
        self.svg.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"#{color:06x}\"/>\n"
        ));
    }
}

/// A box: left, top, right, bottom
#[derive(Clone, Copy, Debug)]
struct Area {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

/// The colour number i of the theme
fn theme_color(theme: &PptxTheme, i: usize) -> u32 {
    let c = theme.colors[4 + i % 6];
    match i / 6 % 3 {
        0 => c,
        1 => change_luminance(c, 0.6, 0.0),
        _ => change_luminance(c, 0.8, 0.2),
    }
}

impl Chart {
    fn axis(&self, id: &str) -> Option<&Axis> {
        self.axes.iter().find(|a| a.id == id)
    }

    fn is_round(&self) -> bool {
        self.series.iter().all(|s| matches!(s.kind, ChartKind::Pie | ChartKind::Ring))
    }

    /// The names of the series, or of the slices, with their colours
    fn names(&self, theme: &PptxTheme) -> Vec<(String, u32)> {
        if self.is_round() {
            let s = &self.series[0];
            let name = |i: usize| {
                s.categories.get(i).filter(|c| !c.is_empty()).cloned().unwrap_or_else(|| format!("{}", i + 1))
            };
            return (0..s.values.len()).map(|i| (name(i), s.slice_color(theme, i))).collect();
        }
        let name = |(i, s): (usize, &Series)| (s.name.clone(), s.color.unwrap_or_else(|| theme_color(theme, i)));
        self.series.iter().enumerate().map(name).collect()
    }

    /// The chart as SVG for a box of a size; the picture is scale times larger
    pub fn to_svg(&self, theme: &PptxTheme, width: f64, height: f64, scale: f64) -> Vec<u8> {
        let (w, h) = (width.clamp(120.0, 3000.0), height.clamp(80.0, 3000.0));
        let (wide, tall) = (w * scale, h * scale);
        let head = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{wide:.0}\" height=\"{tall:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\">\n");
        let mut pen = Pen { svg: head };
        pen.rectangle(0.0, 0.0, w, h, theme.colors[1]);
        let mut area = Area { x1: 12.0, y1: 12.0, x2: w - 14.0, y2: h - 10.0 };
        let one = self.series.len() == 1 && !self.no_title;
        let title = if self.title.is_empty() && one { &self.series[0].name } else { &self.title };
        if !title.is_empty() {
            let size = 16.0;
            pen.text(w / 2.0, area.y1 + size, &fit(title, w - 20.0, size), size, "middle", false);
            area.y1 += size + 14.0;
        }
        self.draw_names(&mut pen, theme, &mut area);
        if self.is_round() {
            self.draw_round(&mut pen, theme, area);
        } else {
            self.draw_axes(&mut pen, theme, area);
        }
        pen.svg.push_str("</svg>\n");
        pen.svg.into_bytes()
    }

    fn draw_names(&self, pen: &mut Pen, theme: &PptxTheme, area: &mut Area) {
        let Some(place) = &self.legend else { return };
        let names: Vec<(String, u32)> = self.names(theme).into_iter().filter(|n| !n.0.is_empty()).collect();
        if names.is_empty() {
            return;
        }
        let line = FONT + 7.0;
        if place == "b" || place == "t" {
            let wide = |n: &str| text_width(n, FONT) + 30.0;
            // As many on a row as there is room for
            let mut rows: Vec<(f64, Vec<(String, u32)>)> = vec![(0.0, Vec::new())];
            for (name, color) in names {
                let name = fit(&name, area.x2 - area.x1 - 30.0, FONT);
                let w = wide(&name);
                let last = rows.len() - 1;
                if rows[last].0 + w > area.x2 - area.x1 && !rows[last].1.is_empty() {
                    rows.push((0.0, Vec::new()));
                }
                let row = rows.len() - 1;
                rows[row].0 += w;
                rows[row].1.push((name, color));
            }
            rows.truncate(4);
            let tall = rows.len() as f64 * line;
            let mut y = if place == "b" { area.y2 - tall } else { area.y1 };
            for (w, row) in rows {
                let mut x = (area.x1 + area.x2 - w) / 2.0;
                for (name, color) in row {
                    pen.rectangle(x, y + 5.0, 9.0, 9.0, color);
                    pen.text(x + 14.0, y + 14.0, &name, FONT, "start", false);
                    x += wide(&name);
                }
                y += line;
            }
            if place == "b" {
                area.y2 -= tall + 6.0
            } else {
                area.y1 += tall + 6.0
            }
            return;
        }
        let most = (area.x2 - area.x1) * 0.35;
        let widest = names.iter().map(|n| text_width(&n.0, FONT) + 18.0).fold(0.0, f64::max).min(most);
        let shown = names.len().min(((area.y2 - area.y1) / line) as usize);
        let x = if place == "l" { area.x1 } else { area.x2 - widest };
        let mut y = (area.y1 + area.y2 - shown as f64 * line) / 2.0;
        for (name, color) in names.iter().take(shown) {
            pen.rectangle(x, y + 5.0, 9.0, 9.0, *color);
            pen.text(x + 14.0, y + 14.0, &fit(name, widest - 14.0, FONT), FONT, "start", false);
            y += line;
        }
        if place == "l" {
            area.x1 += widest + 12.0
        } else {
            area.x2 -= widest + 12.0
        }
    }

    fn draw_round(&self, pen: &mut Pen, theme: &PptxTheme, area: Area) {
        let radius = ((area.x2 - area.x1).min(area.y2 - area.y1) / 2.0 - 4.0).max(5.0);
        let (cx, cy) = ((area.x1 + area.x2) / 2.0, (area.y1 + area.y2) / 2.0);
        // A pie shows its first series, a ring all of them from the inside
        let rings: Vec<&Series> =
            if self.series[0].kind == ChartKind::Pie { vec![&self.series[0]] } else { self.series.iter().collect() };
        let hole = if self.series[0].kind == ChartKind::Pie { 0.0 } else { radius * 0.5 };
        let thick = (radius - hole) / rings.len() as f64;
        for (k, s) in rings.into_iter().enumerate() {
            let (inner, outer) = (hole + thick * k as f64, hole + thick * (k + 1) as f64);
            let total: f64 = s.values.iter().flatten().map(|v| v.abs()).sum();
            if total <= 0.0 {
                continue;
            }
            let mut angle = -std::f64::consts::FRAC_PI_2;
            for (i, v) in s.values.iter().enumerate() {
                let part = v.unwrap_or(0.0).abs() / total;
                if part <= 0.0 {
                    continue;
                }
                // (a whole turn has no two ends to draw between)
                let next = angle + part.min(0.99999) * std::f64::consts::TAU;
                let at = |r: f64, a: f64| format!("{:.2} {:.2}", cx + r * a.cos(), cy + r * a.sin());
                let large = i32::from(part > 0.5);
                let mut d = format!("M{}A{outer:.2} {outer:.2} 0 {large} 1 {}", at(outer, angle), at(outer, next));
                if inner > 0.0 {
                    d.push_str(&format!(
                        "L{}A{inner:.2} {inner:.2} 0 {large} 0 {}Z",
                        at(inner, next),
                        at(inner, angle)
                    ));
                } else {
                    d.push_str(&format!("L{cx:.2} {cy:.2}Z"));
                }
                let (color, border) = (s.slice_color(theme, i), theme.colors[1]);
                pen.svg.push_str(&format!("<path d=\"{d}\" fill=\"#{color:06x}\" stroke=\"#{border:06x}\"/>\n"));
                angle = next;
            }
        }
    }

    /// The lowest and the highest value of the series of an axis
    fn range(&self, axis: &str) -> (f64, f64) {
        let all: Vec<&Series> = self.series.iter().filter(|s| s.axis == axis).collect();
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for (i, s) in all.iter().enumerate() {
            for (k, v) in s.values.iter().enumerate() {
                let Some(v) = v else { continue };
                let v = match s.stacking {
                    Stacking::Beside => *v,
                    Stacking::Stacked => stacked(&all[..=i], s, k, *v),
                    Stacking::Percent => v.signum(),
                };
                (low, high) = (low.min(v), high.max(v));
            }
        }
        if low > high {
            (0.0, 1.0)
        } else {
            (low, high)
        }
    }

    fn draw_axes(&self, pen: &mut Pen, theme: &PptxTheme, mut area: Area) {
        // The axes of values: one, or a second one on the right
        let mut ids: Vec<&str> = Vec::new();
        for s in self.series.iter().filter(|s| !matches!(s.kind, ChartKind::Pie | ChartKind::Ring)) {
            if !ids.contains(&s.axis.as_str()) {
                ids.push(&s.axis);
            }
        }
        ids.truncate(2);
        let scales: Vec<Scale> = ids
            .iter()
            .map(|id| {
                let (low, high) = self.range(id);
                let from_zero = self
                    .series
                    .iter()
                    .any(|s| s.axis == *id && !matches!(s.kind, ChartKind::Line | ChartKind::Scatter));
                nice_scale(low, high, self.axis(id), from_zero)
            })
            .collect();
        let scatter = self.series.iter().all(|s| s.kind == ChartKind::Scatter);
        let across = !scatter && self.series.iter().any(|s| s.kind == ChartKind::Bar);
        let count = self.series.iter().map(|s| s.values.len()).max().unwrap_or(0).min(MAX_CATEGORIES);
        let named = self.series.iter().find(|s| !s.categories.is_empty());
        let category =
            |i: usize| named.and_then(|s| s.categories.get(i)).cloned().unwrap_or_else(|| (i + 1).to_string());
        let labels = |id: &str, scale: &Scale| -> Vec<(f64, String)> {
            let axis = self.axis(id);
            let percent = self.series.iter().any(|s| s.axis == id && s.stacking == Stacking::Percent);
            let format = axis.map_or(&b""[..], |a| &a.format);
            let format = if percent && !format.contains(&b'%') { b"0%" } else { format };
            let n = (((scale.max - scale.min) / scale.step + 1e-6) as usize).min(50);
            (0..=n).map(|i| scale.min + scale.step * i as f64).map(|v| (v, number_text(v, scale, format))).collect()
        };
        let shown = |id: &str| !self.axis(id).is_some_and(|a| a.hidden);
        let widest = |all: &[(f64, String)]| all.iter().map(|l| text_width(&l.1, FONT)).fold(0.0, f64::max);
        let other = self.axes.iter().find(|a| !ids.contains(&a.id.as_str()) && (!a.values || scatter));
        // The titles of the axes, then room for their labels
        let value_title = self.axis(ids[0]).map_or("", |a| &a.title);
        let other_title = other.map_or("", |a| &a.title);
        let (side, below) = if across { (other_title, value_title) } else { (value_title, other_title) };
        if !side.is_empty() {
            let text = fit(side, area.y2 - area.y1, FONT);
            pen.text(area.x1 + FONT, (area.y1 + area.y2) / 2.0, &text, FONT, "middle", true);
            area.x1 += FONT + 8.0;
        }
        if !below.is_empty() {
            pen.text(
                (area.x1 + area.x2) / 2.0,
                area.y2 - 2.0,
                &fit(below, area.x2 - area.x1, FONT),
                FONT,
                "middle",
                false,
            );
            area.y2 -= FONT + 8.0;
        }
        let first = labels(ids[0], &scales[0]);
        let other_shown = !other.is_some_and(|a| a.hidden);
        if across {
            if other_shown {
                let w = (0..count).map(|i| text_width(&category(i), FONT)).fold(0.0, f64::max);
                area.x1 += w.min((area.x2 - area.x1) * 0.35) + 8.0;
            }
            area.y2 -= if shown(ids[0]) { FONT + 8.0 } else { 0.0 };
        } else {
            area.x1 += if shown(ids[0]) { widest(&first) + 8.0 } else { 0.0 };
            if let Some(id) = ids.get(1).filter(|id| shown(id)) {
                area.x2 -= widest(&labels(id, &scales[1])) + 8.0;
            }
            area.y2 -= if other_shown { FONT + 8.0 } else { 0.0 };
        }
        if area.x2 - area.x1 < 20.0 || area.y2 - area.y1 < 20.0 {
            return;
        }
        let along = |scale: &Scale, v: f64| {
            let part = ((v - scale.min) / (scale.max - scale.min)).clamp(0.0, 1.0);
            if across {
                area.x1 + part * (area.x2 - area.x1)
            } else {
                area.y2 - part * (area.y2 - area.y1)
            }
        };
        for (i, id) in ids.iter().enumerate() {
            for (v, text) in labels(id, &scales[i]) {
                let at = along(&scales[i], v);
                if across {
                    pen.line((at, area.y1), (at, area.y2), GRID);
                    if shown(id) {
                        pen.text(at, area.y2 + FONT + 4.0, &text, FONT, "middle", false);
                    }
                    continue;
                }
                if i == 0 {
                    pen.line((area.x1, at), (area.x2, at), GRID);
                }
                if shown(id) {
                    let (x, anchor) = if i == 0 { (area.x1 - 6.0, "end") } else { (area.x2 + 6.0, "start") };
                    pen.text(x, at + FONT * 0.35, &text, FONT, anchor, false);
                }
            }
        }
        if scatter {
            self.draw_scatter(pen, theme, area, &ids, &scales, other);
            return;
        }
        // The categories
        let room = if across { area.y2 - area.y1 } else { area.x2 - area.x1 } / count.max(1) as f64;
        if other_shown {
            let texts: Vec<String> = (0..count).map(category).collect();
            let need = if across {
                FONT + 4.0
            } else {
                texts.iter().map(|t| text_width(t, FONT)).fold(0.0, f64::max).min(110.0) + 6.0
            };
            // One name out of n when they do not all fit
            let every = (need / room).ceil().max(1.0) as usize;
            for (i, text) in texts.iter().enumerate().step_by(every) {
                let middle = room * (i as f64 + 0.5);
                if across {
                    pen.text(
                        area.x1 - 6.0,
                        area.y2 - middle + FONT * 0.35,
                        &fit(text, area.x1 - 18.0, FONT),
                        FONT,
                        "end",
                        false,
                    );
                } else {
                    pen.text(area.x1 + middle, area.y2 + FONT + 4.0, &fit(text, 110.0, FONT), FONT, "middle", false);
                }
            }
        }
        // Areas behind, then bars, then lines
        for layer in [ChartKind::Area, ChartKind::Column, ChartKind::Line] {
            self.draw_layer(pen, theme, area, layer, &ids, &scales, room, count, &along);
        }
        let zero = along(&scales[0], 0.0);
        if across {
            pen.line((zero, area.y1), (zero, area.y2), AXIS);
        } else {
            pen.line((area.x1, zero), (area.x2, zero), AXIS);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_layer(
        &self,
        pen: &mut Pen,
        theme: &PptxTheme,
        area: Area,
        layer: ChartKind,
        ids: &[&str],
        scales: &[Scale],
        room: f64,
        count: usize,
        along: &dyn Fn(&Scale, f64) -> f64,
    ) {
        let is = |s: &Series| s.kind == layer || (layer == ChartKind::Column && s.kind == ChartKind::Bar);
        let all: Vec<(usize, &Series)> = self.series.iter().enumerate().filter(|(_, s)| is(s)).collect();
        // Bars side by side share the room of a category
        let beside = all.iter().filter(|(_, s)| s.stacking == Stacking::Beside).count().max(1) as f64;
        let mut place = 0.0;
        for (n, (i, s)) in all.iter().enumerate() {
            let Some(scale) = ids.iter().position(|id| *id == s.axis).map(|k| &scales[k]) else { continue };
            let color = s.color.unwrap_or_else(|| theme_color(theme, *i));
            let before: Vec<&Series> = all[..=n].iter().map(|a| a.1).filter(|o| o.axis == s.axis).collect();
            // Where a value ends, and where it starts
            let ends = |k: usize, v: f64| match s.stacking {
                Stacking::Beside => (0.0, v),
                Stacking::Stacked => {
                    let to = stacked(&before, s, k, v);
                    (to - v, to)
                }
                Stacking::Percent => {
                    let total: f64 =
                        all.iter().filter_map(|a| a.1.values.get(k).copied().flatten()).map(f64::abs).sum();
                    let to = stacked(&before, s, k, v);
                    if total > 0.0 {
                        ((to - v) / total, to / total)
                    } else {
                        (0.0, 0.0)
                    }
                }
            };
            if layer == ChartKind::Column {
                let wide = room / (beside + 0.6);
                for (k, v) in s.values.iter().take(count).enumerate() {
                    let Some(v) = v else { continue };
                    let (from, to) = ends(k, *v);
                    let (a, b) = (along(scale, from), along(scale, to));
                    let start = room * k as f64 + wide * (0.3 + place);
                    let color = s.points.iter().find(|p| p.0 == k).map_or(color, |p| p.1);
                    if s.kind == ChartKind::Bar {
                        pen.rectangle(a.min(b), area.y2 - start - wide * 0.95, (a - b).abs(), wide * 0.95, color);
                    } else {
                        pen.rectangle(area.x1 + start, a.min(b), wide * 0.95, (a - b).abs(), color);
                    }
                }
                place += if s.stacking == Stacking::Beside { 1.0 } else { 0.0 };
                continue;
            }
            // The points of a line; it is broken where there is no value
            let mut runs: Vec<Vec<(f64, f64, f64)>> = vec![Vec::new()];
            for k in 0..count {
                let x = area.x1 + room * (k as f64 + 0.5);
                let value = s.values.get(k).copied().flatten();
                // (an area falls to zero there)
                match value.or((layer == ChartKind::Area).then_some(0.0)) {
                    Some(v) => {
                        let (from, to) = ends(k, v);
                        let last = runs.len() - 1;
                        runs[last].push((x, along(scale, to), along(scale, from)));
                    }
                    None => runs.push(Vec::new()),
                }
            }
            for run in runs.iter().filter(|r| !r.is_empty()) {
                let path = |points: &mut dyn Iterator<Item = (f64, f64)>| {
                    points.map(|(x, y)| format!("{x:.1} {y:.1}")).collect::<Vec<_>>().join("L")
                };
                let top = path(&mut run.iter().map(|p| (p.0, p.1)));
                if layer == ChartKind::Area {
                    let bottom = path(&mut run.iter().rev().map(|p| (p.0, p.2)));
                    pen.svg.push_str(&format!("<path d=\"M{top}L{bottom}Z\" fill=\"#{color:06x}\"/>\n"));
                } else if run.len() == 1 || s.no_line {
                    pen.dots(run.iter().map(|p| (p.0, p.1)), color);
                } else {
                    pen.curve(&top, color);
                }
            }
        }
    }

    fn draw_scatter(
        &self,
        pen: &mut Pen,
        theme: &PptxTheme,
        area: Area,
        ids: &[&str],
        scales: &[Scale],
        axis: Option<&Axis>,
    ) {
        let x_of = |s: &Series, i: usize| match s.xs.get(i) {
            Some(x) => *x,
            None => Some(i as f64 + 1.0),
        };
        let points = |s: &Series| -> Vec<(f64, f64)> {
            (0..s.values.len()).filter_map(|i| Some((x_of(s, i)?, s.values[i]?))).collect()
        };
        let xs = self.series.iter().flat_map(points).map(|p| p.0);
        let (low, high) = xs.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
        if low > high {
            return;
        }
        let scale = nice_scale(low, high, axis, false);
        let format = axis.map_or(&b""[..], |a| &a.format);
        let at = |v: f64| area.x1 + ((v - scale.min) / (scale.max - scale.min)).clamp(0.0, 1.0) * (area.x2 - area.x1);
        for i in 0..=(((scale.max - scale.min) / scale.step + 1e-6) as usize).min(50) {
            let v = scale.min + scale.step * i as f64;
            pen.line((at(v), area.y1), (at(v), area.y2), GRID);
            if !axis.is_some_and(|a| a.hidden) {
                pen.text(at(v), area.y2 + FONT + 4.0, &number_text(v, &scale, format), FONT, "middle", false);
            }
        }
        for (i, s) in self.series.iter().enumerate() {
            let Some(y) = ids.iter().position(|id| *id == s.axis).map(|k| scales[k]) else { continue };
            let color = s.color.unwrap_or_else(|| theme_color(theme, i));
            let place = |(x, v): (f64, f64)| {
                (at(x), area.y2 - ((v - y.min) / (y.max - y.min)).clamp(0.0, 1.0) * (area.y2 - area.y1))
            };
            let all: Vec<(f64, f64)> = points(s).into_iter().map(place).collect();
            if !s.no_line && all.len() > 1 {
                let d = all.iter().map(|(x, y)| format!("{x:.1} {y:.1}")).collect::<Vec<_>>().join("L");
                pen.curve(&d, color);
            }
            pen.dots(all.into_iter(), color);
        }
    }
}

impl Pen {
    fn curve(&mut self, d: &str, color: u32) {
        self.svg.push_str(&format!(
            "<path d=\"M{d}\" fill=\"none\" stroke=\"#{color:06x}\" stroke-width=\"2.25\" stroke-linejoin=\"round\"/>\n"
        ));
    }

    fn dots(&mut self, all: impl Iterator<Item = (f64, f64)>, color: u32) {
        for (x, y) in all {
            self.svg.push_str(&format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"3\" fill=\"#{color:06x}\"/>\n"));
        }
    }
}

impl Series {
    fn slice_color(&self, theme: &PptxTheme, i: usize) -> u32 {
        self.points.iter().find(|p| p.0 == i).map_or_else(|| theme_color(theme, i), |p| p.1)
    }
}

/// Where value k of a series ends over those of the series before it that
/// have its sign (s is the last of all)
fn stacked(all: &[&Series], s: &Series, k: usize, v: f64) -> f64 {
    let below = all.iter().filter(|o| o.stacking == s.stacking && o.kind == s.kind).rev().skip(1);
    let same = below.filter_map(|o| o.values.get(k).copied().flatten()).filter(|o| (*o < 0.0) == (v < 0.0));
    v + same.sum::<f64>()
}

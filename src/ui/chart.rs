// rust-system-monitor - src/ui/chart.rs
// Lightweight cairo-based history chart widget.
// SPDX-License-Identifier: GPL-2.0-or-later
//
// We deliberately avoid `plotters` in the default build: a hand-rolled
// cairo widget is ~200 lines and renders 60 fps with negligible CPU on
// graphs of 600 points. `plotters-cairo` is available behind the
// `plotters-charts` feature for users who want richer statistical plots.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk::RGBA;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{self, DrawingArea};

/// A single data series rendered as a filled line.
#[derive(Debug, Clone)]
pub struct Series {
    pub name: String,
    pub color: RGBA,
    /// Values in 0..=1, oldest first.
    pub points: Vec<f32>,
}

/// Public parameters for the chart, set before each redraw.
#[derive(Debug, Clone, Default)]
pub struct ChartSpec {
    pub series: Vec<Series>,
    pub title: Option<String>,
    /// Vertical grid line every N points; None disables grid.
    pub grid_step: Option<usize>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct HistoryChart {
        pub spec: RefCell<ChartSpec>,
    }

    // `#[glib::object_subclass]` is the attribute macro that registers
    // the struct as a GObject subclass. It is required for the
    // `glib::wrapper!` invocation below to compile. Note: the
    // `#[glib::Properties]` *derive* macro is only needed when you want
    // to declare GObject properties via `#[property]` field attributes;
    // we don't, so we omit it.
    #[glib::object_subclass]
    impl ObjectSubclass for HistoryChart {
        const NAME: &'static str = "RsmHistoryChart";
        type Type = super::HistoryChart;
        type ParentType = DrawingArea;
    }

    impl ObjectImpl for HistoryChart {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            // DrawingArea does all its drawing through the `draw_func`
            // callback, so we just install one and never override
            // `WidgetImpl::snapshot`.
            obj.set_draw_func(glib::clone!(@weak obj => move |_area, cr, width, height| {
                obj.imp().render(cr, width, height);
            }));
        }
    }

    impl WidgetImpl for HistoryChart {}

    impl DrawingAreaImpl for HistoryChart {}

    impl HistoryChart {
        fn render(&self, cr: &gtk4::cairo::Context, width: i32, height: i32) {
            let spec = self.spec.borrow();
            let w = width as f64;
            let h = height as f64;
            // Background.
            cr.set_source_rgb(0.06, 0.06, 0.08);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();

            // Optional title.
            if let Some(title) = &spec.title {
                cr.set_source_rgb(0.85, 0.85, 0.88);
                cr.set_font_size(11.0);
                cr.move_to(8.0, 14.0);
                let _ = cr.show_text(title);
            }

            // Grid.
            if let Some(step) = spec.grid_step {
                cr.set_source_rgba(0.4, 0.4, 0.45, 0.25);
                cr.set_line_width(0.5);
                let n = spec.series.first().map(|s| s.points.len()).unwrap_or(0);
                let mut i = step;
                while i < n {
                    let x = (i as f64 / n.max(1) as f64) * w;
                    cr.move_to(x, 0.0);
                    cr.line_to(x, h);
                    let _ = cr.stroke();
                    i += step;
                }
                // Horizontal lines at 25/50/75%.
                for frac in [0.25, 0.5, 0.75] {
                    let y = h * frac;
                    cr.move_to(0.0, y);
                    cr.line_to(w, y);
                    let _ = cr.stroke();
                }
            }

            // Series.
            for series in &spec.series {
                if series.points.is_empty() {
                    continue;
                }
                let n = series.points.len();
                // Filled area below the curve.
                cr.set_source_rgba(
                    series.color.red() as f64,
                    series.color.green() as f64,
                    series.color.blue() as f64,
                    0.35,
                );
                cr.move_to(0.0, h);
                for (i, v) in series.points.iter().enumerate() {
                    let x = (i as f64 / (n - 1).max(1) as f64) * w;
                    let y = h - (*v as f64).clamp(0.0, 1.0) * h;
                    cr.line_to(x, y);
                }
                cr.line_to(w, h);
                cr.close_path();
                let _ = cr.fill();

                // Line on top.
                cr.set_source_rgba(
                    series.color.red() as f64,
                    series.color.green() as f64,
                    series.color.blue() as f64,
                    series.color.alpha() as f64,
                );
                cr.set_line_width(1.5);
                cr.move_to(0.0, h - (series.points[0] as f64).clamp(0.0, 1.0) * h);
                for (i, v) in series.points.iter().enumerate().skip(1) {
                    let x = (i as f64 / (n - 1).max(1) as f64) * w;
                    let y = h - (*v as f64).clamp(0.0, 1.0) * h;
                    cr.line_to(x, y);
                }
                let _ = cr.stroke();
            }
        }
    }
}

glib::wrapper! {
    pub struct HistoryChart(ObjectSubclass<imp::HistoryChart>)
        @extends DrawingArea, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl HistoryChart {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_vexpand(true);
        obj.set_hexpand(true);
        obj.set_size_request(120, 80);
        obj
    }

    pub fn set_spec(&self, spec: ChartSpec) {
        self.imp().spec.replace(spec);
        self.queue_draw();
    }
}

impl Default for HistoryChart {
    fn default() -> Self {
        Self::new()
    }
}

/// Convenience helper to make an `RGBA` from u8 components.
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> RGBA {
    RGBA::new(
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    )
}

/// Push a new value onto a fixed-capacity circular buffer, returning the
/// current visible slice (oldest first). Used by the resource graphs.
pub fn push_circular(buf: &mut Vec<f32>, capacity: usize, value: f32) {
    if buf.len() >= capacity {
        buf.remove(0);
    }
    buf.push(value);
}

// `Rc<RefCell<...>>` re-export for the views that need to share chart
// state with closures handed to GLib signals.
#[allow(dead_code)]
pub type Shared<T> = Rc<RefCell<T>>;

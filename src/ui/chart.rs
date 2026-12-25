// rust-system-monitor - src/ui/chart.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Scrolling history graph.
//!
//! The curves are rasterised once per sample into a texture. While the
//! graph slides to its new position each frame only moves that texture,
//! which costs next to nothing even on slow machines.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{cairo, gdk, glib, graphene, gsk, pango};
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::config::HISTORY_CAPACITY;
use crate::format::{duration, nice_ceiling};

const SLIDE_MS: u32 = 450;

#[derive(Clone, Copy)]
pub enum Scale {
    /// Values are fractions, the axis always ends at 100%.
    Unit,
    /// The axis grows and shrinks with the data, never below this value.
    Auto(f64),
}

type Formatter = Box<dyn Fn(f64) -> String>;

struct Series {
    name: String,
    color: gdk::RGBA,
    points: VecDeque<f32>,
}

/// Curves rendered for one particular state of the widget.
struct Raster {
    texture: gdk::MemoryTexture,
    width: i32,
    height: i32,
    factor: f64,
}

mod imp {
    use super::*;

    pub struct HistoryChart {
        pub(super) series: RefCell<Vec<Series>>,
        pub(super) scale: Cell<Scale>,
        pub(super) format: RefCell<Formatter>,
        /// Number of points across the width, and the time between them.
        pub window: Cell<usize>,
        pub interval_ms: Cell<u32>,
        pub(super) raster: RefCell<Option<Raster>>,
        /// Axis end before and after the latest sample.
        pub old_top: Cell<f64>,
        pub top: Cell<f64>,
        /// 0 = latest sample still outside on the right, 1 = at rest.
        pub progress: Cell<f64>,
        pub hover_x: Cell<Option<f64>>,
        pub animation: OnceCell<adw::TimedAnimation>,
    }

    impl Default for HistoryChart {
        fn default() -> Self {
            Self {
                series: RefCell::default(),
                scale: Cell::new(Scale::Unit),
                format: RefCell::new(Box::new(crate::format::percent)),
                window: Cell::new(60),
                interval_ms: Cell::new(1000),
                raster: RefCell::default(),
                old_top: Cell::new(1.0),
                top: Cell::new(1.0),
                progress: Cell::new(1.0),
                hover_x: Cell::new(None),
                animation: OnceCell::new(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryChart {
        const NAME: &'static str = "RsmHistoryChart";
        type Type = super::HistoryChart;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("chart");
            class.set_accessible_role(gtk4::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for HistoryChart {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_overflow(gtk4::Overflow::Hidden);

            let target = adw::CallbackAnimationTarget::new(glib::clone!(
                #[weak]
                obj,
                move |value| {
                    obj.imp().progress.set(value);
                    obj.queue_draw();
                }
            ));
            let animation = adw::TimedAnimation::builder()
                .widget(&*obj)
                .value_from(0.0)
                .value_to(1.0)
                .duration(SLIDE_MS)
                .easing(adw::Easing::EaseOutCubic)
                .target(&target)
                .build();
            let _ = self.animation.set(animation);

            let motion = gtk4::EventControllerMotion::new();
            let set_hover = glib::clone!(
                #[weak]
                obj,
                move |x: Option<f64>| {
                    obj.imp().hover_x.set(x);
                    obj.queue_draw();
                }
            );
            let on_motion = set_hover.clone();
            let on_enter = set_hover.clone();
            motion.connect_enter(move |_, x, _| on_enter(Some(x)));
            motion.connect_motion(move |_, x, _| on_motion(Some(x)));
            motion.connect_leave(move |_| set_hover(None));
            obj.add_controller(motion);
        }
    }

    impl WidgetImpl for HistoryChart {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (120, 320, -1, -1),
                _ => (130, 130, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width(), obj.height());
            if width <= 0 || height <= 0 {
                return;
            }
            let (w, h) = (width as f32, height as f32);
            let foreground = obj.color();

            let grid = foreground.with_alpha(foreground.alpha() * 0.09);
            for i in 1..4 {
                let y = (h * i as f32 / 4.0).round();
                snapshot.append_color(&grid, &graphene::Rect::new(0.0, y, w, 1.0));
            }
            for i in 1..6 {
                let x = (w * i as f32 / 6.0).round();
                snapshot.append_color(&grid, &graphene::Rect::new(x, 0.0, 1.0, h));
            }

            self.ensure_raster(width, height);
            if let Some(raster) = &*self.raster.borrow() {
                let step = self.step(w as f64) as f32;
                let progress = self.progress.get();
                // The axis changes gradually as well: stretch the curves
                // around the base line from the old to the new range.
                let top = self.top.get();
                let shown_top = self.old_top.get() + (top - self.old_top.get()) * progress;
                snapshot.save();
                snapshot.translate(&graphene::Point::new(-step * progress as f32, h));
                snapshot.scale(1.0, (top / shown_top) as f32);
                snapshot.append_texture(
                    &raster.texture,
                    &graphene::Rect::new(0.0, -h, w + step.ceil(), h),
                );
                snapshot.restore();
            }

            let dim = foreground.with_alpha(foreground.alpha() * 0.55);
            let axis = self.caption(&(self.format.borrow())(self.top.get()));
            self.draw_text(snapshot, &axis, 8.0, 5.0, &dim);
            let span = self.window.get() as u64 * self.interval_ms.get() as u64 / 1000;
            let span = self.caption(&duration(span));
            let y = h - span.pixel_size().1 as f32 - 5.0;
            self.draw_text(snapshot, &span, 8.0, y, &dim);

            if let Some(x) = self.hover_x.get() {
                self.draw_hover(snapshot, x, w, h, &foreground);
            }
        }
    }

    impl HistoryChart {
        /// Horizontal distance between two samples.
        fn step(&self, width: f64) -> f64 {
            width / (self.window.get().max(2) - 1) as f64
        }

        fn caption(&self, text: &str) -> pango::Layout {
            let layout = self.obj().create_pango_layout(Some(text));
            let mut font = layout.context().font_description().unwrap_or_default();
            let size = font.size() as f64 * 0.8;
            if font.is_size_absolute() {
                font.set_absolute_size(size);
            } else {
                font.set_size(size as i32);
            }
            layout.set_font_description(Some(&font));
            layout
        }

        fn draw_text(
            &self,
            snapshot: &gtk4::Snapshot,
            layout: &pango::Layout,
            x: f32,
            y: f32,
            color: &gdk::RGBA,
        ) {
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x, y));
            snapshot.append_layout(layout, color);
            snapshot.restore();
        }

        fn ensure_raster(&self, width: i32, height: i32) {
            let factor = self
                .obj()
                .native()
                .and_then(|n| n.surface())
                .map_or(1.0, |s| s.scale());
            let current = self
                .raster
                .borrow()
                .as_ref()
                .is_some_and(|r| (r.width, r.height, r.factor) == (width, height, factor));
            if !current {
                let raster = self.rasterise(width, height, factor);
                self.raster.replace(raster);
            }
        }

        /// One step wider than the widget: the extra column on the left is
        /// what slides out while the newest sample slides in.
        fn rasterise(&self, width: i32, height: i32, factor: f64) -> Option<Raster> {
            let step = self.step(width as f64);
            let full_width = width as f64 + step.ceil();
            let pixel_width = (full_width * factor).ceil() as i32;
            let pixel_height = (height as f64 * factor).ceil() as i32;
            let mut surface =
                cairo::ImageSurface::create(cairo::Format::ARgb32, pixel_width, pixel_height)
                    .ok()?;
            {
                let cr = cairo::Context::new(&surface).ok()?;
                cr.scale(
                    pixel_width as f64 / full_width,
                    pixel_height as f64 / height as f64,
                );
                self.draw_curves(&cr, width as f64 + step, step, height as f64)
                    .ok()?;
            }
            surface.flush();
            let stride = surface.stride() as usize;
            let bytes = glib::Bytes::from(&surface.data().ok()?[..]);
            let texture = gdk::MemoryTexture::new(
                pixel_width,
                pixel_height,
                // Cairo's native-endian ARGB32.
                if cfg!(target_endian = "little") {
                    gdk::MemoryFormat::B8g8r8a8Premultiplied
                } else {
                    gdk::MemoryFormat::A8r8g8b8Premultiplied
                },
                &bytes,
                stride,
            );
            Some(Raster {
                texture,
                width,
                height,
                factor,
            })
        }

        fn draw_curves(
            &self,
            cr: &cairo::Context,
            right: f64,
            step: f64,
            height: f64,
        ) -> Result<(), cairo::Error> {
            let series = self.series.borrow();
            // Keep strokes at 0% and 100% fully visible.
            let (base, range) = (height - 1.0, height - 2.0);
            // Many filled curves on top of each other turn to mud.
            let fill = series.len() <= 2;
            for line in series.iter() {
                let count = line.points.len().min(self.window.get() + 1);
                if count < 2 {
                    continue;
                }
                let first = line.points.len() - count;
                let y = |v: f32| base - (v as f64 / self.top.get()).clamp(0.0, 1.0) * range;
                let mut x = right - (count - 1) as f64 * step;
                let start = x;
                let mut last_y = y(line.points[first]);
                cr.move_to(x, last_y);
                for &value in line.points.iter().skip(first + 1) {
                    // Horizontal tangents: smooth without ever overshooting
                    // the measured values.
                    let (next_x, next_y) = (x + step, y(value));
                    let middle = x + step / 2.0;
                    cr.curve_to(middle, last_y, middle, next_y, next_x, next_y);
                    (x, last_y) = (next_x, next_y);
                }
                let (r, g, b) = (
                    line.color.red() as f64,
                    line.color.green() as f64,
                    line.color.blue() as f64,
                );
                cr.set_source_rgb(r, g, b);
                cr.set_line_width(if fill { 2.0 } else { 1.25 });
                cr.set_line_join(cairo::LineJoin::Round);
                if !fill {
                    cr.stroke()?;
                    continue;
                }
                cr.stroke_preserve()?;
                cr.line_to(right, height);
                cr.line_to(start, height);
                cr.close_path();
                let gradient = cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
                gradient.add_color_stop_rgba(0.0, r, g, b, 0.45);
                gradient.add_color_stop_rgba(1.0, r, g, b, 0.04);
                cr.set_source(&gradient)?;
                cr.fill()?;
            }
            Ok(())
        }

        fn draw_hover(
            &self,
            snapshot: &gtk4::Snapshot,
            x: f64,
            w: f32,
            h: f32,
            foreground: &gdk::RGBA,
        ) {
            let step = self.step(w as f64);
            let age = ((w as f64 - x) / step).round().max(0.0) as usize;
            let series = self.series.borrow();
            let format = self.format.borrow();
            let seconds = age as f64 * self.interval_ms.get() as f64 / 1000.0;
            let mut lines = vec![if age == 0 {
                crate::i18n::tr("Now").to_owned()
            } else {
                format!("−{seconds:.0} s")
            }];
            let x = w - (age as f64 * step) as f32;
            let mut dots = Vec::new();
            for line in series.iter() {
                let Some(index) = line.points.len().checked_sub(age + 1) else {
                    continue;
                };
                let value = line.points[index] as f64;
                let y = h - 1.0 - (value / self.top.get()).clamp(0.0, 1.0) as f32 * (h - 2.0);
                dots.push((y, line.color));
                // A tooltip with one line per core would cover the graph.
                if series.len() <= 4 {
                    lines.push(format!("{}  {}", line.name, format(value)));
                }
            }
            if dots.is_empty() {
                return;
            }
            snapshot.append_color(
                &foreground.with_alpha(0.35),
                &graphene::Rect::new(x.round() - 0.5, 0.0, 1.0, h),
            );
            for (y, color) in dots {
                let bounds = graphene::Rect::new(x - 4.0, y - 4.0, 8.0, 8.0);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, 4.0));
                snapshot.append_color(&color, &bounds);
                snapshot.pop();
            }

            let layout = self.caption(&lines.join("\n"));
            let (text_w, text_h) = layout.pixel_size();
            let (box_w, box_h) = (text_w as f32 + 16.0, text_h as f32 + 12.0);
            let box_x = if x + 10.0 + box_w < w {
                x + 10.0
            } else {
                (x - 10.0 - box_w).max(0.0)
            };
            let bounds = graphene::Rect::new(box_x, 6.0, box_w, box_h);
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, 8.0));
            snapshot.append_color(&gdk::RGBA::new(0.12, 0.12, 0.14, 0.92), &bounds);
            snapshot.pop();
            self.draw_text(snapshot, &layout, box_x + 8.0, 12.0, &gdk::RGBA::WHITE);
        }
    }
}

glib::wrapper! {
    pub struct HistoryChart(ObjectSubclass<imp::HistoryChart>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl HistoryChart {
    pub fn new(label: &str, scale: Scale, format: impl Fn(f64) -> String + 'static) -> Self {
        let chart: Self = glib::Object::builder().property("hexpand", true).build();
        chart.update_property(&[gtk4::accessible::Property::Label(label)]);
        let imp = chart.imp();
        imp.scale.set(scale);
        *imp.format.borrow_mut() = Box::new(format);
        if let Scale::Auto(floor) = scale {
            imp.top.set(floor);
            imp.old_top.set(floor);
        }
        chart
    }

    /// Replace all curves; `history` holds past values, oldest first.
    pub fn set_series(&self, series: Vec<(String, gdk::RGBA, VecDeque<f32>)>) {
        self.imp().series.replace(
            series
                .into_iter()
                .map(|(name, color, points)| Series {
                    name,
                    color,
                    points,
                })
                .collect(),
        );
        self.invalidate();
    }

    pub fn set_window(&self, samples: usize, interval_ms: u32) {
        let imp = self.imp();
        imp.window.set(samples.clamp(2, HISTORY_CAPACITY));
        imp.interval_ms.set(interval_ms);
        self.invalidate();
    }

    /// Append one value per curve and slide the graph.
    pub fn push(&self, values: &[f32]) {
        let imp = self.imp();
        for (line, &value) in imp.series.borrow_mut().iter_mut().zip(values) {
            // One more than the window, for the part that slides out.
            if line.points.len() > HISTORY_CAPACITY {
                line.points.pop_front();
            }
            line.points
                .push_back(if value.is_finite() { value } else { 0.0 });
        }
        let top = self.axis_end();
        imp.old_top.set(imp.top.replace(top));
        imp.raster.replace(None);
        if let (true, Some(animation)) = (self.is_mapped(), imp.animation.get()) {
            animation.reset();
            animation.play();
        } else {
            imp.progress.set(1.0);
        }
    }

    fn axis_end(&self) -> f64 {
        let imp = self.imp();
        match imp.scale.get() {
            Scale::Unit => 1.0,
            Scale::Auto(floor) => {
                let peak = imp
                    .series
                    .borrow()
                    .iter()
                    .flat_map(|s| s.points.iter().rev().take(imp.window.get()))
                    .fold(0.0_f32, |max, &v| max.max(v));
                nice_ceiling(peak as f64, floor)
            }
        }
    }

    fn invalidate(&self) {
        let imp = self.imp();
        let top = self.axis_end();
        imp.top.set(top);
        imp.old_top.set(top);
        imp.raster.replace(None);
        self.queue_draw();
    }
}

// rust-system-monitor - src/ui/meter.rs
// SPDX-License-Identifier: GPL-2.0-or-later

//! Horizontal bar that glides to its new value.

use std::cell::{Cell, OnceCell};

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene, gsk};
use libadwaita as adw;
use libadwaita::prelude::*;

const HEIGHT: i32 = 8;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Meter {
        pub shown: Cell<f64>,
        pub target: Cell<f64>,
        pub animation: OnceCell<adw::TimedAnimation>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Meter {
        const NAME: &'static str = "RsmMeter";
        type Type = super::Meter;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("meter");
            class.set_accessible_role(gtk4::AccessibleRole::Meter);
        }
    }

    impl ObjectImpl for Meter {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            let target = adw::CallbackAnimationTarget::new(glib::clone!(
                #[weak]
                obj,
                move |value| {
                    obj.imp().shown.set(value);
                    obj.queue_draw();
                }
            ));
            let animation = adw::TimedAnimation::builder()
                .widget(&*obj)
                .duration(400)
                .easing(adw::Easing::EaseOutCubic)
                .target(&target)
                .build();
            let _ = self.animation.set(animation);
        }
    }

    impl WidgetImpl for Meter {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (32, 120, -1, -1),
                _ => (HEIGHT, HEIGHT, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            let color = obj.color();
            let rounded = |width: f32| {
                let bounds = graphene::Rect::new(0.0, 0.0, width, height);
                (bounds, gsk::RoundedRect::from_rect(bounds, height / 2.0))
            };

            let (bounds, clip) = rounded(width);
            snapshot.push_rounded_clip(&clip);
            snapshot.append_color(&color.with_alpha(color.alpha() * 0.18), &bounds);
            let filled = width * self.shown.get() as f32;
            if filled > 0.5 {
                // Never narrower than a dot, or the round ends collapse.
                let (bounds, clip) = rounded(filled.max(height));
                snapshot.push_rounded_clip(&clip);
                snapshot.append_color(&color, &bounds);
                snapshot.pop();
            }
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct Meter(ObjectSubclass<imp::Meter>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    pub fn new() -> Self {
        let meter: Self = glib::Object::builder()
            .property("hexpand", true)
            .property("valign", gtk4::Align::Center)
            .build();
        meter.update_property(&[
            gtk4::accessible::Property::ValueMin(0.0),
            gtk4::accessible::Property::ValueMax(1.0),
        ]);
        meter
    }

    /// `fraction` in 0..=1. The bar turns to the warning and error colours
    /// at the given limits.
    pub fn set_value(&self, fraction: f64, warning: f64, error: f64) {
        let imp = self.imp();
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        set_class(self, "error", fraction >= error);
        set_class(self, "warning", (warning..error).contains(&fraction));
        // Less than half a percent is not visible; save the redraw.
        if (fraction - imp.target.get()).abs() < 0.004 {
            return;
        }
        imp.target.set(fraction);
        self.update_property(&[gtk4::accessible::Property::ValueNow(fraction)]);
        let animation = imp.animation.get().expect("created in constructed()");
        animation.pause();
        animation.set_value_from(imp.shown.get());
        animation.set_value_to(fraction);
        animation.reset();
        animation.play();
    }
}

pub fn set_class(widget: &impl IsA<gtk4::Widget>, class: &str, on: bool) {
    if on != widget.has_css_class(class) {
        if on {
            widget.add_css_class(class);
        } else {
            widget.remove_css_class(class);
        }
    }
}

use std::time::Duration;

use gpui::{prelude::*, *};

/// Activity advances only while visible, at ten steps a second rather than every display frame.
pub struct ActivityIndicator {
    active: bool,
    step: usize,
    color: Hsla,
    timer: Option<Task<()>>,
}

impl ActivityIndicator {
    pub fn new() -> Self {
        Self {
            active: false,
            step: 0,
            color: rgb(0x888888).into(),
            timer: None,
        }
    }

    pub fn set_active(&mut self, active: bool, color: Hsla, cx: &mut Context<Self>) {
        if self.color != color {
            self.color = color;
            cx.notify();
        }
        if self.active != active {
            self.active = active;
            self.timer = None;
            if !active {
                self.step = 0;
            }
            cx.notify();
        }
    }
}

impl Render for ActivityIndicator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only a drawn indicator schedules another tick; an unpainted view stops waking up.
        if self.active && self.timer.is_none() {
            self.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.timer = None;
                    this.step = (this.step + 1) % 6;
                    cx.notify();
                });
            }));
        }
        div()
            .relative()
            .size(px(12.))
            .flex_shrink_0()
            .debug_selector(|| "activity-indicator".into())
            .children((0..6).map(|dot| {
                let angle = std::f32::consts::TAU * dot as f32 / 6.;
                let behind = (self.step + 6 - dot) % 6;
                let opacity = [1., 0.65, 0.4].get(behind).copied().unwrap_or(0.25);
                div()
                    .absolute()
                    .left(px(4.65 + 4.2 * angle.sin()))
                    .top(px(4.65 - 4.2 * angle.cos()))
                    .size(px(2.7))
                    .rounded_full()
                    .bg(self.color)
                    .opacity(opacity)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::ActivityIndicator;
    use gpui::{TestAppContext, rgb};
    use std::time::Duration;

    #[gpui::test]
    fn activity_uses_a_slow_timer_and_stops_when_idle(cx: &mut TestAppContext) {
        let (indicator, cx) = cx.add_window_view(|_, _| ActivityIndicator::new());
        cx.update(|_, cx| {
            indicator.update(cx, |this, cx| {
                this.set_active(true, rgb(0x888888).into(), cx)
            })
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(99));
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(indicator.read(cx).step, 0));
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(indicator.read(cx).step, 1);
            indicator.update(cx, |this, cx| {
                this.set_active(false, rgb(0x888888).into(), cx)
            });
        });
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let indicator = indicator.read(cx);
            assert!(indicator.timer.is_none());
            assert_eq!(indicator.step, 0);
        });
    }
}

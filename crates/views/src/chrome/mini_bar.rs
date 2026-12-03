use std::time::Duration;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, MouseMoveEvent, Pixels, SharedString, Window, div, px,
    relative,
};
use i18n::t;
use input::ToggleMiniPlayer;
use state::{Playback, Sonora};
use ui::{ActiveTheme as _, Button, ScrubberState, clock, tabular};

use crate::chrome::Timeline;
use crate::chrome::player_bar::LINE_DROP;
use crate::shared::transport::{like, moved, next, previous, toggle};
use crate::shared::volume::{RisingVolume, VolumeHost, volume_slider};

/// How wide the volume slider beside its button is, the player bar's narrowest.
const VOLUME_WIDTH: Pixels = px(72.);
/// The most of the track's room its title takes, so the artists give way first but always show.
const TITLE_SHARE: f32 = 0.7;
/// How far above the strip's bottom edge the progress line's middle stands, in pads.
const LINE_LIFT: f32 = 0.25;

/// The mini player: the whole window is one strip, docked along the top of the screen in place of
/// the main window. The skips and play come first; beside them stand the volume, the heart, the
/// playing track and its time, with a thin progress line along the bottom under all of them. It
/// drives playback through [`Playback`] like the player bar does.
pub struct MiniBar {
    playback: Entity<Playback>,
    timeline: Entity<Timeline>,
    clock: Entity<Clock>,
    volume: ScrubberState,
    over_volume: Option<f32>,
    rising: RisingVolume,
}

impl VolumeHost for MiniBar {
    fn volume(&mut self) -> &mut RisingVolume {
        &mut self.rising
    }

    fn playback(&self) -> &Entity<Playback> {
        &self.playback
    }
}

impl MiniBar {
    pub fn new(playback: Entity<Playback>, cx: &mut Context<Self>) -> Self {
        let settings = Sonora::global(cx).settings.clone();
        let devices = Sonora::global(cx).devices.clone();
        cx.observe(&playback, |_, _, cx| cx.notify()).detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&devices, |_, _, cx| cx.notify()).detach();
        let timeline = cx.new(|cx| Timeline::new(playback.clone(), cx));
        // The slim line shut, thin and bare, its bubble resting on the thumb.
        timeline.update(cx, |timeline, cx| timeline.spread(Some(0.), true, cx));
        let clock = cx.new(|cx| Clock::new(playback.clone(), cx));
        Self {
            playback,
            timeline,
            clock,
            volume: ScrubberState::new("volume"),
            over_volume: None,
            rising: RisingVolume::new("volume-rise"),
        }
    }

    /// Hands the pointer on to the progress line and the volume slider, which show their bubbles
    /// while it is over them.
    fn hover(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.timeline
            .update(cx, |timeline, cx| timeline.hover(event.position, cx));
        let volume = self.volume.hovered(event.position, cx.theme().metrics.pad);
        if moved(self.over_volume, volume) {
            self.over_volume = volume;
            cx.notify();
        }
    }
}

impl Render for MiniBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        window.set_rem_size(theme.font_size);
        let font = crate::root::ui_font(
            Sonora::global(cx).settings.read(cx).font(),
            i18n::language() == i18n::Language::Persian,
        );
        let track = self.playback.read(cx).shown_track(cx);
        // The slim line stands `LINE_DROP` pads below the top of its own box and its hit area
        // reaches below the line, past the window's edge, so the box is set this far above the
        // bottom for the line to run along it.
        let line_box = theme.metrics.pad * (LINE_DROP + LINE_LIFT);

        div()
            .id("mini-bar")
            .role(Role::Toolbar)
            .aria_label(t!("mini-player"))
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .pl_3()
            .font(font)
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_b_1()
            .border_color(theme.border)
            .on_mouse_move(cx.listener(Self::hover))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.timeline.update(cx, |timeline, cx| timeline.leave(cx));
                    this.over_volume = None;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(previous(&self.playback, false, cx))
                    .child(toggle(&self.playback, false, false, cx))
                    .child(next(&self.playback, false, cx)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pr_3()
                    .child(volume_slider(
                        &self.volume,
                        self.over_volume,
                        self.rising.held,
                        VOLUME_WIDTH,
                        &self.playback,
                        cx,
                    ))
                    .when(track.is_some(), |this| {
                        this.child(like(track.as_ref(), &self.playback, cx))
                    })
                    .child(now_playing(track.as_ref(), cx))
                    .child(self.clock.clone())
                    .child(
                        Button::new("mini-player-leave")
                            .ghost()
                            .small()
                            .icon("icons/maximize.svg")
                            .tooltip("mini-player-leave")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ToggleMiniPlayer), cx)
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(line_box)
                            .child(self.timeline.clone()),
                    ),
            )
    }
}

/// The elapsed and total time at the end of the strip. It follows the position on its own and
/// redraws only when a clock reads differently, so a position report redraws nothing else. A
/// radio station has no length, so it shows nothing.
struct Clock {
    playback: Entity<Playback>,
    /// The whole seconds elapsed and in total that the last render drew.
    drawn: Option<(u64, u64)>,
}

impl Clock {
    fn new(playback: Entity<Playback>, cx: &mut Context<Self>) -> Self {
        let ticks = playback.read(cx).ticks().clone();
        cx.observe(&ticks, |this, _, cx| this.follow(cx)).detach();
        cx.observe(&playback, |this, _, cx| this.follow(cx))
            .detach();
        Self {
            playback,
            drawn: None,
        }
    }

    /// What the clock would read now.
    fn shown(&self, cx: &App) -> Option<(u64, u64)> {
        let playback = self.playback.read(cx);
        if !playback.has_shown_track(cx) || playback.shown_listen_mode(cx).live() {
            return None;
        }
        let (elapsed, total) = playback.shown_time(cx);
        Some((elapsed.as_secs(), total.as_secs()))
    }

    /// Redraws when the clock would read differently from the last render.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if self.drawn != self.shown(cx) {
            cx.notify();
        }
    }
}

impl Render for Clock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = self.shown(cx);
        let theme = cx.theme();
        let text = self.drawn.map(|(elapsed, total)| {
            let (elapsed, total) = (
                clock(Duration::from_secs(elapsed)),
                clock(Duration::from_secs(total)),
            );
            t!("mini-player-time", elapsed = &elapsed, total = &total)
        });

        div()
            .id("mini-player-time")
            .role(Role::Label)
            .flex_none()
            .whitespace_nowrap()
            .font_features(tabular())
            .text_size(theme.text(ui::Text::Small))
            .text_color(theme.muted_foreground)
            .when_some(text, |this, text| this.aria_value(text.clone()).child(text))
    }
}

/// The playing track on one line: the title, then its artists in the muted colour. The title
/// takes what it needs up to its share and the artists truncate first.
fn now_playing(track: Option<&music::Track>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (title, artists) = match track {
        Some(track) => (
            SharedString::from(track.name.clone()),
            Some(SharedString::from(track.artists.clone())).filter(|artists| !artists.is_empty()),
        ),
        None => (t!("player-nothing-playing"), None),
    };

    div()
        .flex()
        .flex_1()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .id("mini-player-title")
                .role(Role::Label)
                .aria_value(title.clone())
                .flex_none()
                .max_w(relative(TITLE_SHARE))
                .truncate()
                .child(title),
        )
        .when_some(artists, |this, artists| {
            this.child(
                div()
                    .id("mini-player-artists")
                    .role(Role::Label)
                    .aria_value(artists.clone())
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .text_size(theme.text(ui::Text::Small))
                    .child(artists),
            )
        })
        .into_any_element()
}

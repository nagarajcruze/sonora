use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, Font, MouseMoveEvent, Pixels, PlatformInput, Point,
    SharedString, Size, Task, Window, canvas, div, px, relative, rems,
};
use i18n::t;
use input::ToggleMiniPlayer;
use state::{Playback, Sonora};
use ui::{ActiveTheme as _, Artwork, Button, Motion, Motioned as _, ScrubberState, clock, tabular};

use crate::chrome::Timeline;
use crate::chrome::player_bar::{LINE_DROP, MINIMAL_GAP};
use crate::shared::adaptive::Adaptive;
use crate::shared::transport::{like, moved, next, previous, repeat, shuffle, toggle};
use crate::shared::volume::{RisingVolume, VolumeHost, volume_slider};

/// How wide the volume slider beside its button is, the player bar's narrowest.
const VOLUME_WIDTH: Pixels = px(72.);
/// The most of the track's room its title takes, so the artists give way first but always show.
const TITLE_SHARE: f32 = 0.7;
/// How far above the strip's bottom edge the progress line's middle stands, in pads.
const LINE_LIFT: f32 = 0.25;
/// The skip icons, a little over the usual 16 pixels so they are easy to hit.
const SKIP_GLYPH: Pixels = px(18.);
/// The play and pause icon, bigger than the skips so pausing in a hurry finds it at once.
const PLAY_GLYPH: Pixels = px(22.);
/// The cover's edge in pads, as tall as the strip holds over its progress line.
const COVER_PADS: f32 = 2.;
/// How a tooltip's bubble fades in as its window shows and out before its window closes.
const TIP_FADE: Motion = Motion::Base;
/// Where the bar tells gpui the pointer went once it has left the window: past its top-left
/// corner, where nothing stands.
const OUTSIDE: Point<Pixels> = Point {
    x: px(-1.),
    y: px(-1.),
};

/// The mini player: the whole window is one strip, docked along the top of the screen in place of
/// the main window, laid out like the player bar's minimal row. The transport comes first,
/// then the playing track's cover, title, heart and time over a thin progress line, and the volume,
/// the button back to the full window and the close button end the strip. It drives playback
/// through [`Playback`] like the player bar does.
pub struct MiniBar {
    playback: Entity<Playback>,
    timeline: Entity<Timeline>,
    clock: Entity<Clock>,
    volume: ScrubberState,
    over_volume: Option<f32>,
    rising: RisingVolume,
    /// Colours the theme from the playing cover while the bar stands in for the main window,
    /// whose own went with it.
    _adaptive: Entity<Adaptive>,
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
        let adaptive = cx.new(|cx| Adaptive::new(playback.clone(), cx));
        Self {
            playback,
            timeline,
            clock,
            volume: ScrubberState::new("volume"),
            over_volume: None,
            rising: RisingVolume::new("volume-rise"),
            _adaptive: adaptive,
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

    /// Forgets where the pointer was once it has left the bar, so the progress line's and the
    /// volume's bubbles fade out.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.timeline.update(cx, |timeline, cx| timeline.leave(cx));
        if self.over_volume.take().is_some() {
            cx.notify();
        }
    }
}

impl Render for MiniBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.theme();
        window.set_rem_size(theme.font_size);
        let track = self.playback.read(cx).shown_track(cx);
        let lingers = Sonora::global(cx).settings.read(cx).close_to_tray();
        // The slim line stands `LINE_DROP` pads below the top of its own box and its hit area
        // reaches below the line, past the window's edge, so the box is set this far above the
        // bottom for the line to run along it.
        let line_box = theme.metrics.pad * (LINE_DROP + LINE_LIFT);
        // gpui on Windows hears the pointer leave the window, and redraws for it, but goes on
        // placing it where it last saw it inside, so whatever stood there stays hovered: a
        // button's highlight, its tooltip, a bubble. A move past the window tells them all. A drag
        // holds the pointer to the window, so it is left alone.
        let viewport = Bounds::new(Point::default(), window.viewport_size());
        let stale = viewport.contains(&window.mouse_position()) && !window.is_window_hovered();
        if stale && !cx.has_active_drag() {
            window.defer(cx, |window, cx| {
                let away = MouseMoveEvent {
                    position: OUTSIDE,
                    pressed_button: None,
                    modifiers: window.modifiers(),
                };
                window.dispatch_event(PlatformInput::MouseMove(away), cx);
            });
        }

        div()
            .id("mini-bar")
            .role(Role::Toolbar)
            .aria_label(t!("mini-player"))
            .size_full()
            .flex()
            .items_center()
            // Spaced as the player bar's minimal row is, which lays out the same three groups.
            .gap(rems(MINIMAL_GAP))
            .px_5()
            .font(font(cx))
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_b_1()
            .border_color(theme.border)
            .on_mouse_move(cx.listener(Self::hover))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.leave(cx);
                }
            }))
            // The bar is only a line of text tall, shorter than a small button, so its buttons
            // take its height rather than their own.
            .child(
                div()
                    .h_full()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    // The transport the player bar has, shuffle and repeat on either side.
                    .child(shuffle(&self.playback, false, cx).h_full())
                    .child(
                        previous(&self.playback, false, cx)
                            .icon_size(SKIP_GLYPH)
                            .h_full(),
                    )
                    .child(
                        toggle(&self.playback, false, false, cx)
                            .icon_size(PLAY_GLYPH)
                            .h_full(),
                    )
                    .child(
                        next(&self.playback, false, cx)
                            .icon_size(SKIP_GLYPH)
                            .h_full(),
                    )
                    .child(repeat(&self.playback, false, cx).h_full()),
            )
            // The line runs under the track and its time alone, from the cover's edge to the time's
            // last letter, as the minimal row's runs under its cover and title, since an end under
            // a button would sit off the box its hover lights.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(now_playing(track.as_ref(), &self.playback, cx))
                    .child(self.clock.clone())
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
            // The volume and the way back to the full window end the strip, as the volume and
            // the fullscreen button end the minimal row, with the close button after them the way
            // a title bar ends. The slider lies beside its button, since one rising from it would
            // leave the top of the screen. The strip's own padding keeps the screen's corner
            // clear, so a pointer flung there to close a maximised window stops no music.
            .child(
                div()
                    .h_full()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        volume_slider(
                            &self.volume,
                            self.over_volume,
                            self.rising.held,
                            VOLUME_WIDTH,
                            true,
                            &self.playback,
                            cx,
                        )
                        .h_full(),
                    )
                    // The two window buttons sit flush, the way a title bar's do.
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .flex_none()
                            .items_center()
                            .child(
                                Button::new("mini-player-leave")
                                    .ghost()
                                    .small()
                                    .h_full()
                                    .icon("icons/maximize.svg")
                                    .tooltip("mini-player-leave")
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(ToggleMiniPlayer), cx)
                                    }),
                            )
                            // Closes the bar as the main window's own close button closes it:
                            // with the main window already gone, Sonora keeps playing from the
                            // tray, or quits when close to tray is off.
                            .child(
                                Button::new("mini-player-close")
                                    .ghost()
                                    .small()
                                    .h_full()
                                    .icon("icons/x.svg")
                                    .tooltip(match lingers {
                                        true => "mini-player-close",
                                        false => "app-quit",
                                    })
                                    .on_click(|_, window, _| window.remove_window()),
                            ),
                    ),
            )
    }
}

/// One of the mini player's tooltips, shown below the bar in a window of its own since the bar is
/// too short to hold one. It records the size its bubble takes, so its window can be fitted to it,
/// and fades its bubble in as it opens and out before it closes.
pub struct BarTip {
    text: SharedString,
    size: Rc<Cell<Size<Pixels>>>,
    /// Closes the window once the bubble has faded out, set once the tooltip hides.
    leaving: Option<Task<()>>,
}

impl BarTip {
    pub fn new(text: SharedString, size: Rc<Cell<Size<Pixels>>>) -> Self {
        Self {
            text,
            size,
            leaving: None,
        }
    }

    /// Fades the bubble out and then closes its window, at once when motion is reduced. Asking
    /// again while it fades changes nothing.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        let fade = match ui::motion::animates(cx) {
            true => TIP_FADE.span(),
            false => Duration::ZERO,
        };
        self.leaving = Some(cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(fade).await;
            cx.update(|window, _| window.remove_window()).ok();
        }));
        cx.notify();
    }
}

impl Render for BarTip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(cx.theme().font_size);
        let size = self.size.clone();
        let leaving = self.leaving.is_some();

        // The bubble is measured from a box around it, since a box's own absolute children cover
        // only what lies inside its border.
        let bubble = div()
            .relative()
            .flex_none()
            .child(ui::tooltip_bubble(self.text.clone(), cx))
            .child(
                canvas(move |bounds, _, _| size.set(bounds.size), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            );
        div().size_full().flex().items_start().font(font(cx)).child(
            match ui::motion::animates(cx) {
                true => bubble
                    .motion(
                        ("bar-tip", leaving as usize),
                        TIP_FADE,
                        move |bubble, run| {
                            bubble.opacity(match leaving {
                                true => 1. - run,
                                false => run,
                            })
                        },
                    )
                    .into_any_element(),
                false => bubble.into_any_element(),
            },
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

/// The face the app's text is set in, which each of the mini player's windows sets for itself.
fn font(cx: &App) -> Font {
    crate::root::ui_font(
        Sonora::global(cx).settings.read(cx).font(),
        i18n::language() == i18n::Language::Persian,
    )
}

/// The playing track on one line: its cover, the title with its heart beside it, as the player
/// bar has it, then its artists in the muted colour. The title takes what it needs up to its share
/// and the artists truncate first.
fn now_playing(track: Option<&music::Track>, playback: &Entity<Playback>, cx: &App) -> AnyElement {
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
        .h_full()
        .items_center()
        .gap_1()
        .min_w_0()
        .child(
            div().flex_none().child(
                Artwork::new(track.and_then(|track| track.cover.clone()))
                    .size(theme.metrics.pad * COVER_PADS),
            ),
        )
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
        .when(track.is_some(), |this| {
            this.child(like(track, playback, cx).h_full())
        })
        .when_some(artists, |this, artists| {
            this.child(
                div()
                    .id("mini-player-artists")
                    .role(Role::Label)
                    .aria_value(artists.clone())
                    .ml_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .text_size(theme.text(ui::Text::Small))
                    .child(artists),
            )
        })
        .into_any_element()
}

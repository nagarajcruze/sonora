use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, SharedString, Window, div, rems};
use i18n::t;
use input::ToggleMiniPlayer;
use state::{Playback, Sonora};
use ui::{ActiveTheme as _, Button};

use crate::chrome::Timeline;
use crate::shared::transport::{like, transport};

/// The playing track's title and artists take this many rems, so a long title leaves the seek bar
/// its room.
const DETAILS_WIDTH: f32 = 16.;

/// The mini player: the whole window is one strip of the playback controls, the playing track
/// and the seek bar, which the app docks along the top of the screen in place of the main
/// window. It drives playback through [`Playback`] like the player bar does.
pub struct MiniBar {
    playback: Entity<Playback>,
    timeline: Entity<Timeline>,
}

impl MiniBar {
    pub fn new(playback: Entity<Playback>, cx: &mut Context<Self>) -> Self {
        let settings = Sonora::global(cx).settings.clone();
        let devices = Sonora::global(cx).devices.clone();
        cx.observe(&playback, |_, _, cx| cx.notify()).detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&devices, |_, _, cx| cx.notify()).detach();
        let timeline = cx.new(|cx| Timeline::new(playback.clone(), cx));
        // The strip leaves no room above the seek bar, so its bubble rests on the thumb.
        timeline.update(cx, |timeline, cx| timeline.spread(None, true, cx));
        Self { playback, timeline }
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

        div()
            .id("mini-bar")
            .role(Role::Toolbar)
            .aria_label(t!("mini-player"))
            .size_full()
            .flex()
            .items_center()
            .gap_4()
            .px_3()
            .font(font)
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_none()
                    .child(transport(&self.playback, false, cx)),
            )
            .child(now_playing(&self.playback, cx))
            .child(div().flex_1().min_w_0().child(self.timeline.clone()))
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
    }
}

/// The playing track on one line, as the strip has no room for the player bar's two: the title,
/// then its artists in the muted colour, then the heart. Each part truncates on its own, so the
/// heart always shows.
fn now_playing(playback: &Entity<Playback>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let track = playback.read(cx).shown_track(cx);
    let (title, artists) = match &track {
        Some(track) => (
            SharedString::from(track.name.clone()),
            Some(SharedString::from(track.artists.clone())).filter(|artists| !artists.is_empty()),
        ),
        None => (t!("player-nothing-playing"), None),
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .w(rems(DETAILS_WIDTH))
        .min_w_0()
        .child(
            div()
                .id("mini-player-title")
                .role(Role::Label)
                .aria_value(title.clone())
                .min_w_0()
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
        .when(track.is_some(), |this| {
            this.child(like(track.as_ref(), playback, cx))
        })
        .into_any_element()
}

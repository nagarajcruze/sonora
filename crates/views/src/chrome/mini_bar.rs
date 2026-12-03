use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{Context, Entity, Pixels, Point, Window, div};
use i18n::t;
use input::ToggleMiniPlayer;
use state::{Playback, Sonora};
use ui::{ActiveTheme as _, Button};

use crate::chrome::Timeline;
use crate::shared::now_playing::track_details;
use crate::shared::transport::transport;

/// The playing track's title and artists take this many rems, as the player bar's do beside
/// its cover, so a long title leaves the seek bar its room.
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

    /// The strip has no track menu, so a right click on the title does nothing.
    fn no_menu(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) {}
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
            .child(
                track_details(track.as_ref(), &self.playback, false, Self::no_menu, cx)
                    .flex_none()
                    .w(gpui::rems(DETAILS_WIDTH))
                    .min_w_0(),
            )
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

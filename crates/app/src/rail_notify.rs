//! What a project's change of status says to the person: a notice in the window, a banner of the system, the chime and a
//! bounce of the Dock icon. No GPUI here: the rail diffs each project's status against the last look, asks `decide` and
//! carries out the `Effects`.

use serde::Deserialize;

use super::project_status::Status;

/// When a change in a project posts a banner of the system (`terminal.systemNotifications`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotifyMode {
    /// Never; the notice in the window and the Dock still say it.
    Off,
    /// Only while Codeyard is in the background.
    #[default]
    WhenInactive,
    /// Also while Codeyard is in front, for any project but the one being looked at.
    Always,
}

impl NotifyMode {
    /// The values the setting takes, as written in the settings file.
    pub const NAMES: [&str; 3] = ["off", "whenInactive", "always"];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => Self::NAMES[0],
            Self::WhenInactive => Self::NAMES[1],
            Self::Always => Self::NAMES[2],
        }
    }
}

/// A project's own say over its banners, chime and bounce (*Notify When Waiting*); the status colour is never muted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "set per project once the rail's store keeps it (Task 8)"))]
pub enum Mute {
    /// As `terminal.systemNotifications` says.
    #[default]
    Default,
    /// A banner whenever the project is out of sight, whatever the setting says.
    On,
    /// No banner, chime or bounce.
    Off,
}

/// What `decide` reads besides the change itself.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub mode: NotifyMode,
    pub mute: Mute,
    /// The project is on screen in the window in front (the app being active).
    pub watching: bool,
    /// Codeyard is the application in front.
    pub app_active: bool,
    /// `terminal.notificationSound`: the chime, and the banner's sound.
    pub sound: bool,
}

/// What one change of status does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// A banner of the system (with a sound when `Ctx::sound`).
    pub banner: bool,
    /// The chime (`chime_unless` leaves it out when a banner carries the sound).
    pub chime: bool,
    /// One bounce of the Dock icon.
    pub bounce: bool,
    /// A notice in the window, which opens the project.
    pub notice: bool,
}

impl Effects {
    /// Whether the chime plays once the banner is dealt with: not when a banner was handed over, for it carries the sound.
    pub fn chime_unless(&self, banner_posted: bool) -> bool {
        self.chime && !banner_posted
    }
}

/// What a project going from `prev` (`None`: not seen before) to `next` does.
/// Only news counts: a change to a status that asks for a look, in a project out of sight. The chime and the bounce are for a
/// project that needs the person, not one that finished.
pub fn decide(prev: Option<Status>, next: Status, ctx: &Ctx) -> Effects {
    let news = prev.is_some_and(|prev| prev != next) && !matches!(next, Status::Running | Status::Idle);
    if !news || ctx.watching {
        return Effects::default();
    }
    let banner = match (ctx.mute, ctx.mode) {
        (Mute::Off, _) | (Mute::Default, NotifyMode::Off) => false,
        (Mute::Default, NotifyMode::WhenInactive) => !ctx.app_active,
        (Mute::On, _) | (Mute::Default, NotifyMode::Always) => true,
    };
    let loud = ctx.mute != Mute::Off && next.needs_you();
    Effects { banner, chime: loud && ctx.sound, bounce: loud && !ctx.app_active, notice: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(mode: NotifyMode, app_active: bool) -> Ctx {
        Ctx { mode, mute: Mute::Default, watching: false, app_active, sound: true }
    }

    const NEWS: [Status; 4] = [Status::Attention, Status::Limit, Status::Failed, Status::Done];

    #[test]
    fn off_posts_no_banner_but_keeps_the_notice() {
        for app_active in [false, true] {
            for next in NEWS {
                let fx = decide(Some(Status::Running), next, &ctx(NotifyMode::Off, app_active));
                assert!(!fx.banner, "{next:?}");
                assert!(fx.notice, "{next:?}");
            }
        }
        // The chime and the bounce still say a project waits.
        let fx = decide(Some(Status::Running), Status::Attention, &ctx(NotifyMode::Off, false));
        assert!(fx.chime && fx.bounce);
    }

    #[test]
    fn when_inactive_posts_only_with_the_app_in_background() {
        for next in NEWS {
            assert!(decide(Some(Status::Running), next, &ctx(NotifyMode::WhenInactive, false)).banner, "{next:?}");
            assert!(!decide(Some(Status::Running), next, &ctx(NotifyMode::WhenInactive, true)).banner, "{next:?}");
        }
    }

    #[test]
    fn always_posts_for_another_project_while_in_front() {
        for next in NEWS {
            let fx = decide(Some(Status::Running), next, &ctx(NotifyMode::Always, true));
            assert!(fx.banner && fx.notice, "{next:?}");
            // No bounce while the app is in front; the chime gives way to the banner's sound only once one is posted.
            assert!(!fx.bounce, "{next:?}");
            assert_eq!(fx.chime, next.needs_you(), "{next:?}");
        }
    }

    #[test]
    fn always_skips_the_project_being_watched() {
        let watched = Ctx { watching: true, ..ctx(NotifyMode::Always, true) };
        for next in NEWS {
            assert_eq!(decide(Some(Status::Running), next, &watched), Effects::default(), "{next:?}");
        }
        // The shown project counts as out of sight while the app is in the background.
        assert!(decide(Some(Status::Running), Status::Attention, &ctx(NotifyMode::Always, false)).banner);
    }

    #[test]
    fn mute_off_silences_banner_chime_and_bounce() {
        for mode in [NotifyMode::Off, NotifyMode::WhenInactive, NotifyMode::Always] {
            let muted = Ctx { mute: Mute::Off, ..ctx(mode, false) };
            for next in NEWS {
                let fx = decide(Some(Status::Running), next, &muted);
                assert_eq!(fx, Effects { notice: true, ..Effects::default() }, "{mode:?} {next:?}");
            }
        }
    }

    #[test]
    fn mute_on_overrides_mode_off() {
        for app_active in [false, true] {
            let on = Ctx { mute: Mute::On, ..ctx(NotifyMode::Off, app_active) };
            assert!(decide(Some(Status::Running), Status::Attention, &on).banner, "app_active {app_active}");
        }
        // Even so, not for the project being looked at.
        let watched = Ctx { mute: Mute::On, watching: true, ..ctx(NotifyMode::Off, true) };
        assert_eq!(decide(Some(Status::Running), Status::Attention, &watched), Effects::default());
    }

    #[test]
    fn idle_and_running_transitions_say_nothing() {
        let loud = ctx(NotifyMode::Always, false);
        for prev in [Status::Attention, Status::Limit, Status::Failed, Status::Running, Status::Done, Status::Idle] {
            for next in [Status::Running, Status::Idle] {
                assert_eq!(decide(Some(prev), next, &loud), Effects::default(), "{prev:?} -> {next:?}");
            }
        }
        // No change, and a project seen for the first time, say nothing either.
        assert_eq!(decide(Some(Status::Attention), Status::Attention, &loud), Effects::default());
        assert_eq!(decide(None, Status::Attention, &loud), Effects::default());
    }

    #[test]
    fn only_a_project_that_needs_you_chimes_and_bounces() {
        let fx = decide(Some(Status::Running), Status::Done, &ctx(NotifyMode::Off, false));
        assert_eq!(fx, Effects { notice: true, ..Effects::default() });
        let quiet = Ctx { sound: false, ..ctx(NotifyMode::Off, false) };
        let fx = decide(Some(Status::Running), Status::Failed, &quiet);
        assert!(!fx.chime && fx.bounce);
    }

    #[test]
    fn the_chime_plays_unless_a_banner_was_handed_over_with_its_sound() {
        // Linux, an unbundled run, or banners refused: the banner was decided but not delivered, so the chime still plays.
        let fx = decide(Some(Status::Running), Status::Attention, &ctx(NotifyMode::WhenInactive, false));
        assert!(fx.banner && fx.chime);
        assert!(fx.chime_unless(false));
        assert!(!fx.chime_unless(true), "no second sound on top of the banner's");
        let silent = decide(Some(Status::Running), Status::Attention, &Ctx { sound: false, ..ctx(NotifyMode::Off, false) });
        assert!(!silent.chime_unless(false));
    }

    #[test]
    fn the_mode_reads_and_writes_the_names_of_the_setting() {
        for name in NotifyMode::NAMES {
            let mode: NotifyMode = serde_json::from_value(serde_json::Value::String(name.into())).unwrap();
            assert_eq!(mode.as_str(), name);
        }
        assert_eq!(NotifyMode::default(), NotifyMode::WhenInactive);
    }
}

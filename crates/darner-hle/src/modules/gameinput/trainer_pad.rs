//! Observe slot-zero gamepad for the PC Americas Trainer (`R3 + D-Pad Right`),
//! forward live stick/trigger samples for No-Clip & Super Jump, and route
//! D-Pad / A / B / X / LB / RB navigation while the F4 menu is open.

use std::time::{Duration, Instant};

use darner_trainer::{PadAction, PadSample};

use super::{A, B, DOWN, LEFT, LEFT_SHOULDER, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, X};

const TRAINER_NAV: u32 = UP | DOWN | LEFT | RIGHT | A | B | X | LEFT_SHOULDER | RIGHT_SHOULDER;
const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_RATE: Duration = Duration::from_millis(75);

#[derive(Default)]
pub(super) struct TrainerPad {
    previous: u32,
    captured: u32,
    combo_latched: bool,
    repeat_btn: u32,
    repeat_at: Option<Instant>,
}

impl TrainerPad {
    pub(super) fn filter(&mut self, pad: &mut Option<PadState>, focused: bool) {
        if !darner_trainer::is_enabled_env() {
            return;
        }
        let Some(pad) = pad else {
            darner_trainer::update_pad_sample(PadSample::default());
            self.previous = 0;
            self.captured = 0;
            self.combo_latched = false;
            self.repeat_btn = 0;
            self.repeat_at = None;
            return;
        };

        darner_trainer::update_pad_sample(PadSample {
            left_x: pad.left_x,
            left_y: pad.left_y,
            left_trigger: pad.left_trigger,
            right_trigger: pad.right_trigger,
            buttons: pad.buttons,
            connected: focused,
        });

        if !focused {
            self.previous = pad.buttons;
            self.captured = 0;
            self.combo_latched = false;
            self.repeat_btn = 0;
            self.repeat_at = None;
            return;
        }

        let buttons = pad.buttons;
        let prev = self.previous;
        self.previous = buttons;
        self.captured &= buttons;

        // `R3 + D-Pad Right` toggles the Americas Trainer (matches PS5 shortcut).
        let combo_now = (buttons & (RIGHT_STICK | RIGHT)) == (RIGHT_STICK | RIGHT);
        if combo_now && !self.combo_latched {
            self.combo_latched = true;
            self.captured |= RIGHT_STICK | RIGHT;
            darner_trainer::push_pad_action(PadAction::ToggleMenu);
            pad.buttons &= !self.captured;
            return;
        } else if !combo_now {
            self.combo_latched = false;
        }

        if !darner_trainer::is_menu_open() {
            self.repeat_btn = 0;
            self.repeat_at = None;
            pad.buttons &= !self.captured;
            return;
        }

        // Menu is open: capture navigation buttons and emit edges + held repeats.
        let pressed = buttons & !prev & TRAINER_NAV;
        if pressed != 0 {
            self.captured |= pressed;
            let now = Instant::now();
            if let Some(act) = button_to_action(pressed) {
                darner_trainer::push_pad_action(act);
            }
            let dir = pressed & (UP | DOWN | LEFT | RIGHT);
            if dir != 0 {
                self.repeat_btn = dir;
                self.repeat_at = Some(now + REPEAT_DELAY);
            }
        } else if self.repeat_btn != 0 {
            if (buttons & self.repeat_btn) == self.repeat_btn {
                let now = Instant::now();
                if self.repeat_at.is_some_and(|t| now >= t) {
                    if let Some(act) = button_to_action(self.repeat_btn) {
                        darner_trainer::push_pad_action(act);
                    }
                    self.repeat_at = Some(now + REPEAT_RATE);
                }
            } else {
                self.repeat_btn = 0;
                self.repeat_at = None;
            }
        }

        // Swallow navigation buttons while trainer menu is open so the game ignores them.
        pad.buttons &= !(self.captured | TRAINER_NAV);
    }
}

fn button_to_action(mask: u32) -> Option<PadAction> {
    if (mask & UP) != 0 {
        Some(PadAction::Up)
    } else if (mask & DOWN) != 0 {
        Some(PadAction::Down)
    } else if (mask & LEFT) != 0 {
        Some(PadAction::Left)
    } else if (mask & RIGHT) != 0 {
        Some(PadAction::Right)
    } else if (mask & A) != 0 {
        Some(PadAction::Select)
    } else if (mask & B) != 0 {
        Some(PadAction::Back)
    } else if (mask & X) != 0 {
        Some(PadAction::Search)
    } else if (mask & LEFT_SHOULDER) != 0 {
        Some(PadAction::PagePrev)
    } else if (mask & RIGHT_SHOULDER) != 0 {
        Some(PadAction::PageNext)
    } else {
        None
    }
}

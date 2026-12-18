use crate::automation_state::Anchor;

pub fn compute_anchor_point(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    anchor: Anchor,
    margin_px: i32,
) -> (i32, i32) {
    let w = (right - left).max(1);
    let h = (bottom - top).max(1);
    let mx = margin_px.clamp(0, w / 2);
    let my = margin_px.clamp(0, h / 2);

    let x = match anchor {
        Anchor::TopLeft | Anchor::MiddleLeft | Anchor::BottomLeft => left + mx,
        Anchor::TopCenter | Anchor::Center | Anchor::BottomCenter => left + w / 2,
        Anchor::TopRight | Anchor::MiddleRight | Anchor::BottomRight => right - mx,
    };
    let y = match anchor {
        Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => top + my,
        Anchor::MiddleLeft | Anchor::Center | Anchor::MiddleRight => top + h / 2,
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => bottom - my,
    };

    (x.clamp(left, right - 1), y.clamp(top, bottom - 1))
}

#[cfg(target_os = "windows")]
pub struct BlockInputGuard(bool);

#[cfg(target_os = "windows")]
impl BlockInputGuard {
    pub fn engage(enable: bool) -> Self {
        if enable {
            unsafe {
                let ok = windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(1) != 0;
                return Self(ok);
            }
        }
        Self(false)
    }
}

#[cfg(target_os = "windows")]
impl Drop for BlockInputGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(0);
            }
        }
    }
}

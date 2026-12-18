//! IME の日本語入力をオフにする (M13)。
//!
//! IME は日本語入力のオンオフを覚えていて、winit には切り替える手段が無い。そのままだと
//! `:text` で日本語を打ったあと、次の `:` のコマンド名が仮名で入る。コマンドラインを抜けるときに
//! ここでオフにしておき、次に入ったときは英数から始まるようにする (§9 の「M13 の設計」)。
//!
//! オフにできるのは Windows の IME (IMM) と Linux の fcitx5 だけ。ほかの IME (IBus など) では何もしない。
//! どれも失敗しても知らせない。オフにならなくても、自分でオフにすれば打てるので。

use winit::window::Window;

/// コマンドラインを抜けるときに呼ぶ。IME を閉じる (`set_ime_allowed(false)`) より先に呼ぶこと。
/// Windows では閉じたあとだとウィンドウから IME の状態を取れない。
pub fn turn_off(window: &Window) {
    #[cfg(windows)]
    windows::turn_off(window);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = window;
        fcitx5::turn_off();
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    let _ = window;
}

/// Linux の fcitx5。`fcitx5-remote -c` (fcitx5 本体に付いてくる) で、最後に入力を受けていた
/// 入力欄、つまり vink を英数に戻す。Wayland でも X11 でも同じ。
///
/// fcitx5 は入力欄が閉じたあとも最後の入力欄を覚えているので、IME を閉じたあとに届いても効く。
/// 打鍵を待たせないよう、終わるのは待たない (待つのは子プロセスを片付けるスレッド)。
/// fcitx5 が無ければ起動に失敗するか、すぐ失敗して終わる。
#[cfg(all(unix, not(target_os = "macos")))]
mod fcitx5 {
    use std::process::{Command, Stdio};

    pub fn turn_off() {
        let child = Command::new("fcitx5-remote")
            .arg("-c")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            std::thread::spawn(move || child.wait());
        }
    }
}

/// Windows の IME。ウィンドウの入力コンテキストを閉じた状態 (英数) にする (IMM の `ImmSetOpenStatus`)。
/// winit は IME を閉じるときにコンテキストを外すだけなので、次に開くと同じコンテキストが戻り、
/// ここで閉じた状態のまま始まる。
#[cfg(windows)]
mod windows {
    use windows_sys::Win32::UI::Input::Ime::{ImmGetContext, ImmReleaseContext, ImmSetOpenStatus};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    pub fn turn_off(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as _;
        // SAFETY: hwnd はこのウィンドウの生きているハンドルで、取ったコンテキストは同じ hwnd で返す。
        unsafe {
            let context = ImmGetContext(hwnd);
            if !context.is_null() {
                ImmSetOpenStatus(context, 0);
                ImmReleaseContext(hwnd, context);
            }
        }
    }
}

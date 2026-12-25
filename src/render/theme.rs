//! 画面の配色。

use peniko::Color;

pub struct Theme {
    /// キャンバスの外側。
    pub background: Color,
    /// キャンバス面。
    pub paper: Color,
    pub grid_minor: Color,
    pub grid_major: Color,
    pub cursor: Color,
    pub status_background: Color,
    pub status_foreground: Color,
    pub status_mode: Color,
    pub status_info: Color,
    pub status_error: Color,
    /// ドローモードのラバーバンド (未確定の線)。
    pub draw_preview: Color,
    /// 選択オブジェクトのハイライト枠 (§6)。
    pub selection: Color,
    /// ビジュアルモードでカーソルが通った軌跡 (§6)。
    pub visual_trail: Color,
    /// ヒントラベルの背景と文字 (§6)。
    pub hint_background: Color,
    pub hint_foreground: Color,
    /// カーソルからの相対目盛り (§6)。
    pub ruler: Color,
    /// 補完候補のポップアップ (§6)。
    pub completion_background: Color,
    pub completion_text: Color,
    pub completion_selected: Color,
    pub completion_selected_text: Color,
    /// 相対目盛りのガイド線。どの行・列の目盛りかを示す。
    pub ruler_guide: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::from_rgb8(0x24, 0x24, 0x28),
            paper: Color::from_rgb8(0xff, 0xff, 0xff),
            grid_minor: Color::from_rgb8(0xe4, 0xe4, 0xea),
            grid_major: Color::from_rgb8(0xc4, 0xc4, 0xd0),
            cursor: Color::from_rgb8(0xe0, 0x48, 0x3c),
            status_background: Color::from_rgb8(0x2e, 0x2e, 0x34),
            status_foreground: Color::from_rgb8(0xc8, 0xc8, 0xd0),
            status_mode: Color::from_rgb8(0x7f, 0xc8, 0x6a),
            status_info: Color::from_rgb8(0x8a, 0xb8, 0xe0),
            status_error: Color::from_rgb8(0xe8, 0x7a, 0x70),
            draw_preview: Color::from_rgb8(0x9a, 0x9a, 0xb0),
            selection: Color::from_rgb8(0x3a, 0x86, 0xd8),
            // 選択枠と同系の淡い色。ドローモードのラバーバンド (灰) と区別する。
            visual_trail: Color::from_rgb8(0xa8, 0xc8, 0xec),
            // 図形と紛れないよう、目に付く色を当てる。
            hint_background: Color::from_rgb8(0xf5, 0xd0, 0x42),
            hint_foreground: Color::from_rgb8(0x20, 0x20, 0x24),
            // ステータスラインより一段明るくして、浮いているように見せる。
            completion_background: Color::from_rgb8(0x3a, 0x3a, 0x42),
            completion_text: Color::from_rgb8(0xc8, 0xc8, 0xd0),
            completion_selected: Color::from_rgb8(0x4a, 0x5a, 0x78),
            completion_selected_text: Color::from_rgb8(0xff, 0xff, 0xff),
            // 図形より目立たず、グリッド線よりは読める濃さ。
            ruler: Color::from_rgb8(0x70, 0x70, 0x88),
            ruler_guide: Color::from_rgb8(0xb8, 0xb8, 0xcc),
        }
    }
}

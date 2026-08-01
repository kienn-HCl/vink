//! エディタの状態と、確定コマンドの適用。
//!
//! M1 の範囲はカーソルとグリッドのみ。ドキュメントモデル (§3.1) と選択集合 (§3.2) は
//! M3 以降でここに載せる。

use vello::kurbo::{Point, Size};

use crate::input::{Command, Motion, Parser};
use crate::mode::Mode;

/// グリッド幅の既定値 (§3.3)。`:set grid=N` で変更する (M4)。
pub const DEFAULT_GRID: f64 = 8.0;

/// キャンバスサイズの既定値。仕様に定めがないので暫定 (§9)。`:resize WxH` で変更する (M4)。
pub const DEFAULT_CANVAS: Size = Size::new(800.0, 600.0);

pub struct Editor {
    pub mode: Mode,
    /// キャンバスの論理サイズ。
    pub canvas: Size,
    /// スナップ用グリッドの幅 (§3.3)。
    pub grid: f64,
    /// カーソル位置。キャンバス座標で、常にグリッド交点上にある (§3.2)。
    cursor: Point,
    /// 入力の状態機械 (§5)。
    pub parser: Parser,
}

impl Default for Editor {
    fn default() -> Self {
        let canvas = DEFAULT_CANVAS;
        let grid = DEFAULT_GRID;
        let mut editor = Self {
            mode: Mode::Normal,
            canvas,
            grid,
            // キャンバス中央から始める。仕様に定めがないので暫定 (§9)。
            cursor: Point::new(canvas.width / 2.0, canvas.height / 2.0),
            parser: Parser::default(),
        };
        editor.cursor = editor.clamp_to_grid(editor.cursor);
        editor
    }
}

impl Editor {
    pub fn cursor(&self) -> Point {
        self.cursor
    }

    /// 確定したコマンドを適用する。
    ///
    /// M1 で意味を持つのはカーソル移動のみ。オペレータと単発動作は文法としては
    /// 通るが、対象となるオブジェクトモデルがまだ無いので何もしない (M3 以降)。
    pub fn apply(&mut self, command: Command) {
        match command {
            Command::Move(motion) => self.move_cursor(motion),
            Command::Apply { .. } | Command::Simple(_) => {}
        }
    }

    fn move_cursor(&mut self, motion: Motion) {
        let step = |count: u32| f64::from(count) * self.grid;
        let target = match motion {
            Motion::Left(n) => Point::new(self.cursor.x - step(n), self.cursor.y),
            Motion::Right(n) => Point::new(self.cursor.x + step(n), self.cursor.y),
            Motion::Up(n) => Point::new(self.cursor.x, self.cursor.y - step(n)),
            Motion::Down(n) => Point::new(self.cursor.x, self.cursor.y + step(n)),
            // 縦の端は x を、横の端は y を保つ。4つで軸対称の組になる。
            // キャンバスの角へは `gg0` / `G$` のように2つ重ねて届く。
            Motion::ColumnStart => Point::new(self.cursor.x, 0.0),
            Motion::ColumnEnd => Point::new(self.cursor.x, self.canvas.height),
            Motion::LineStart => Point::new(0.0, self.cursor.y),
            Motion::LineEnd => Point::new(self.canvas.width, self.cursor.y),
            // オブジェクト間ジャンプは M3。
            Motion::NextObject(_) | Motion::PrevObject(_) => return,
        };
        self.cursor = self.clamp_to_grid(target);
    }

    /// キャンバス内に収めたうえでグリッド交点に載せる。
    ///
    /// キャンバス幅がグリッド幅の倍数でない場合、端に寄せると交点から外れてしまうので、
    /// 端を越えない最大の交点まで戻す。
    fn clamp_to_grid(&self, p: Point) -> Point {
        let axis = |v: f64, max: f64| {
            let snapped = (v / self.grid).round() * self.grid;
            snapped.clamp(0.0, (max / self.grid).floor() * self.grid)
        };
        Point::new(axis(p.x, self.canvas.width), axis(p.y, self.canvas.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor_at(x: f64, y: f64) -> Editor {
        Editor {
            cursor: Point::new(x, y),
            ..Editor::default()
        }
    }

    #[test]
    fn hjklはグリッド単位で動く() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::Right(1)));
        assert_eq!(editor.cursor(), Point::new(88.0, 80.0));
        editor.apply(Command::Move(Motion::Down(1)));
        assert_eq!(editor.cursor(), Point::new(88.0, 88.0));
        editor.apply(Command::Move(Motion::Left(1)));
        editor.apply(Command::Move(Motion::Up(1)));
        assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
    }

    #[test]
    fn カウントはグリッドの倍数移動になる() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::Down(10)));
        assert_eq!(editor.cursor(), Point::new(80.0, 160.0));
    }

    #[test]
    fn カーソルはキャンバス内に留まる() {
        let mut editor = editor_at(8.0, 8.0);
        editor.apply(Command::Move(Motion::Up(100)));
        editor.apply(Command::Move(Motion::Left(100)));
        assert_eq!(editor.cursor(), Point::ZERO);

        editor.apply(Command::Move(Motion::Down(10_000)));
        editor.apply(Command::Move(Motion::Right(10_000)));
        assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
    }

    #[test]
    fn 端に寄せてもグリッド交点から外れない() {
        // 縦横ともグリッド幅の倍数でないキャンバス
        let mut editor = Editor {
            canvas: Size::new(805.0, 605.0),
            ..Editor::default()
        };
        editor.apply(Command::Move(Motion::LineEnd));
        assert_eq!(editor.cursor().x, 800.0);
        editor.apply(Command::Move(Motion::ColumnEnd));
        assert_eq!(editor.cursor().y, 600.0);
    }

    #[test]
    fn 行の端は_y_を保つ() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::LineEnd));
        assert_eq!(editor.cursor(), Point::new(800.0, 80.0));
        editor.apply(Command::Move(Motion::LineStart));
        assert_eq!(editor.cursor(), Point::new(0.0, 80.0));
    }

    #[test]
    fn 列の端は_x_を保つ() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::ColumnEnd));
        assert_eq!(editor.cursor(), Point::new(80.0, 600.0));
        editor.apply(Command::Move(Motion::ColumnStart));
        assert_eq!(editor.cursor(), Point::new(80.0, 0.0));
    }

    #[test]
    fn 端の組み合わせでキャンバスの角に届く() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::ColumnStart));
        editor.apply(Command::Move(Motion::LineStart));
        assert_eq!(editor.cursor(), Point::ZERO);
        editor.apply(Command::Move(Motion::ColumnEnd));
        editor.apply(Command::Move(Motion::LineEnd));
        assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
    }

    #[test]
    fn 初期カーソルはグリッド交点にある() {
        let editor = Editor::default();
        let c = editor.cursor();
        assert_eq!(c.x % DEFAULT_GRID, 0.0);
        assert_eq!(c.y % DEFAULT_GRID, 0.0);
    }
}

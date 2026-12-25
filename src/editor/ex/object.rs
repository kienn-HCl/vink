//! 図形と文字のコマンド (§4.4): `:fill` `:stroke` `:text` `:font`、数値指定の変形。

use super::value::{bad_color, no_font, parse_paint, parse_pair, parse_positive};
use crate::document::{Node, Shape, StylePatch, Text};
use crate::editor::popup::{PickerAction, StyleField, current_color, default_palette};
use crate::editor::{Action, DONE, Editor, Error, RunResult, TargetPolicy};
use crate::history::{Command as EditCommand, CommandKind};
use crate::input::{TransformAmount, TransformVerb};
use crate::text;

impl Editor {
    /// `:text 文字列` — カーソルの位置に文字を置く (M13)。
    ///
    /// フォントと大きさは文字のペン (`:set font=` `:set fontsize=`)。色はペンの塗りで、塗りが
    /// 無ければ線の色を塗りに回す。文字は塗りで読むもので、線のペンのまま縁取りにすると細い線で
    /// 字の輪郭だけが出て読みにくいため。線は付けない (`:stroke` で後から付けられる)。
    pub(super) fn insert_text(&mut self, argument: Option<&str>) -> RunResult {
        let content = argument.ok_or("usage: :text <string>")?;
        self.ensure_layer_editable(self.document.active_layer())?;
        self.place_text(self.cursor, content.to_owned());
        self.consume_selection();
        DONE
    }

    /// `:font 名前` — 対象の文字のフォント (M13)。
    pub(super) fn set_font(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("usage: :font <family>")?;
        let family = text::find_family(argument).ok_or_else(|| no_font(argument))?;
        self.retext(|text| text.family = family.clone())
    }

    /// `:fontsize N` — 対象の文字の大きさ (M13)。
    pub(super) fn set_font_size(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("usage: :fontsize N")?;
        let size = parse_positive(argument).ok_or("fontsize must be a positive number")?;
        self.retext(|text| text.size = size)
    }

    /// 対象のうち文字のものを書き換える。`restyle` の文字版。
    ///
    /// 対象に文字が1つも無ければエラー。文字以外は黙って飛ばす (グループを指せば中の文字だけに効く)。
    fn retext(&mut self, change: impl Fn(&mut Text)) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        let targets = self.document.outermost(&targets);
        let before: Vec<Node> = targets
            .iter()
            .filter_map(|&id| self.document.node(id).cloned())
            .collect();
        let mut found = false;
        let mut changed = false;
        let after: Vec<Node> = before
            .iter()
            .map(|node| {
                let mut node = node.clone();
                node.for_each_object(&mut |object| {
                    if let Shape::Text(text) = &mut object.shape {
                        found = true;
                        let old = text.clone();
                        change(text);
                        changed |= *text != old;
                    }
                });
                node
            })
            .collect();
        if !found {
            return Err("no text in the target".into());
        }
        self.consume_selection();
        if !changed {
            return DONE;
        }
        self.history.push(
            EditCommand::new(CommandKind::Replace { before, after }),
            &mut self.document,
        );
        DONE
    }

    /// `:fill #RRGGBB` / `:fill none` — 対象の塗り (§4.4)。引数を省くと色選択を開く。
    pub(super) fn set_fill(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            return self.open_style_picker(StyleField::Fill);
        };
        let fill = parse_paint(argument).ok_or_else(|| bad_color(argument))?;
        self.restyle(StylePatch {
            fill: Some(fill),
            ..StylePatch::default()
        })
    }

    /// `:stroke #RRGGBB [width]` / `:stroke none` — 対象の線 (§4.4)。引数を省くと色選択を開く。
    pub(super) fn set_stroke(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            return self.open_style_picker(StyleField::Stroke);
        };
        let mut parts = argument.split_whitespace();
        let color = parts
            .next()
            .and_then(parse_paint)
            .ok_or_else(|| bad_color(argument))?;
        let width = match parts.next() {
            Some(text) => Some(
                parse_positive(text).ok_or_else(|| Error::from(format!("bad width: {text}")))?,
            ),
            None => None,
        };
        self.restyle(StylePatch {
            stroke: Some(color),
            stroke_width: width,
            ..StylePatch::default()
        })
    }

    /// `:fill` / `:stroke` の引数を省いたときの色選択 (§4.5)。
    ///
    /// 暗黙の対象が無ければ窓を開かずにエラー。コマンドラインから開いたときは、
    /// 取り消しでビジュアルへ戻れるよう、先に入る前のモードへ抜けておく。
    fn open_style_picker(&mut self, field: StyleField) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        if self.popup.is_some() {
            return Err("a popup is already open".into());
        }
        let current = current_color(&self.document, &targets, field);
        self.leave_command_line();
        self.open_picker(PickerAction::Style(field), default_palette(), current)?;
        DONE
    }

    /// スタイルの変更を暗黙の対象 (§3.2) へ適用する。
    ///
    /// 対象ごとに、指定した属性だけを変える。対象が無ければエラー。ペンには
    /// 落ちない — 描いた直後はカーソルが図形の上にあるので、ペンのつもりで
    /// 描いたばかりの図形を塗り替えてしまう (§9)。ペンは `:set` で変える。
    fn restyle(&mut self, patch: StylePatch) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        // グループを指していれば、中のオブジェクトすべてに当てる。
        let targets = self.document.outermost(&targets);
        let before: Vec<Node> = targets
            .iter()
            .filter_map(|&id| self.document.node(id).cloned())
            .collect();
        let mut changed = false;
        let after: Vec<Node> = before
            .iter()
            .map(|node| {
                let mut node = node.clone();
                node.for_each_object(&mut |object| {
                    let style = patch.apply(object.style);
                    changed |= style != object.style;
                    object.style = style;
                });
                node
            })
            .collect();
        self.consume_selection();
        // 何も変わらないなら履歴に積まない。積むと未保存扱いになる (§9)。
        if !changed {
            return DONE;
        }
        self.history.push(
            EditCommand::new(CommandKind::Replace { before, after }),
            &mut self.document,
        );
        DONE
    }

    /// `:move X Y` `:scale N[%]` `:rotate N` — 数値指定の変形 (§4.4)。
    ///
    /// 引数を量に読み替えて [`Action::TransformBy`] として実行する。対話版と違って
    /// 即座に確定する。引数を先に読むので、読めなければ対象を掴まず、選択も残る。
    pub(super) fn command_transform(
        &mut self,
        verb: TransformVerb,
        argument: Option<&str>,
    ) -> RunResult {
        let argument = argument.ok_or("missing amount")?;
        let bad = || Error::from(format!("bad argument: {argument}"));
        let mut amount = TransformAmount::default();
        match verb {
            TransformVerb::Move => {
                let (x, y) = parse_pair(argument).ok_or_else(bad)?;
                amount.delta = kurbo::Vec2::new(x, y);
            }
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => {
                // 0 だけは図形を潰すので受け付けない。負は鏡映として受け付ける (§9)。
                let percent: f64 = argument
                    .trim_end_matches('%')
                    .trim()
                    .parse()
                    .map_err(|_| bad())?;
                if !percent.is_finite() {
                    return Err(bad());
                }
                if percent == 0.0 {
                    return Err("scale must not be 0".into());
                }
                amount.scale = kurbo::Vec2::new(percent / 100.0, percent / 100.0);
            }
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => {
                amount.angle = argument.trim().parse().map_err(|_| bad())?;
            }
        }
        self.run(Action::TransformBy { verb, amount })
    }
}

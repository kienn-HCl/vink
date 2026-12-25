//! レイヤーのコマンド (§4.4): `:layer` `:tolayer` と `:layer…`。

use crate::document::{LayerState, Node, ROOT, Reposition};
use crate::editor::{DONE, Editor, Error, ObjectId, RunResult, TargetPolicy, info};
use crate::history::{Command as EditCommand, CommandKind};

/// `:layerhide` などが切り替えるレイヤーの属性。
#[derive(Debug, Clone, Copy)]
pub(super) enum LayerFlag {
    Hidden,
    Locked,
}

impl LayerFlag {
    fn word(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Hidden, true) => "hidden",
            (Self::Hidden, false) => "shown",
            (Self::Locked, true) => "locked",
            (Self::Locked, false) => "unlocked",
        }
    }
}

/// レイヤーの名前の後ろに付ける印。`(hidden)` `(locked)` `(hidden, locked)`。
pub(in crate::editor) fn layer_marks(state: &LayerState) -> String {
    match (state.hidden, state.locked) {
        (false, false) => String::new(),
        (true, false) => " (hidden)".to_owned(),
        (false, true) => " (locked)".to_owned(),
        (true, true) => " (hidden, locked)".to_owned(),
    }
}

/// `:layer` の一覧。`1 layer0  *2 sky` のように並べる。ステータスラインに収まるよう、
/// 長ければ今のレイヤーのまわりだけを残して端を `...` にする。
fn layer_list(layers: &[(ObjectId, String)], active: ObjectId) -> String {
    const WIDTH: usize = 64;
    let items: Vec<String> = layers
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            let mark = if *id == active { "*" } else { "" };
            format!("{mark}{} {name}", i + 1)
        })
        .collect();
    let at = layers.iter().position(|(id, _)| *id == active).unwrap_or(0);
    // 今のレイヤーから外へ、収まるだけ広げる。
    let (mut from, mut to) = (at, at + 1);
    let width = |from: usize, to: usize| items[from..to].iter().map(|s| s.len() + 2).sum::<usize>();
    loop {
        let grew_up = to < items.len() && width(from, to + 1) <= WIDTH;
        if grew_up {
            to += 1;
        }
        let grew_down = from > 0 && width(from - 1, to) <= WIDTH;
        if grew_down {
            from -= 1;
        }
        if !grew_up && !grew_down {
            break;
        }
    }
    let mut text = String::from("layers: ");
    if from > 0 {
        text.push_str("...  ");
    }
    text.push_str(&items[from..to].join("  "));
    if to < items.len() {
        text.push_str("  ...");
    }
    text
}

impl Editor {
    /// `:resize WxH` — キャンバスサイズ (§4.4)。ドキュメントの編集なので履歴に積む。
    /// `:layer [N|name]` — レイヤーの一覧と、今のレイヤーの切り替え (§4.4)。
    ///
    /// 引数が無ければ一覧をステータスラインに出す。番号は下から 1 始まりで、今のレイヤーに
    /// `*` を付ける。長ければ今のレイヤーのまわりだけを出す。引数が数字なら番号、それ以外は
    /// 名前で選ぶ。切り替えはドキュメントの中身を変えないので履歴に積まない (`:set` と同じ)。
    pub(super) fn layer(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            let layers = self.layer_names();
            return info(layer_list(&layers, self.document.active_layer()));
        };
        let (id, name) = self.find_layer(argument)?;
        self.document.set_active_layer(id);
        let state = self.document.layer_state(id);
        let mark = state.map(|state| layer_marks(&state)).unwrap_or_default();
        info(format!("layer: {name}{mark}"))
    }

    /// レイヤーの ID と、表示に使う名前・印 (`(hidden)` `(locked)`) を下から順に。
    fn layer_names(&self) -> Vec<(ObjectId, String)> {
        self.document
            .layers()
            .enumerate()
            .map(|(i, layer)| {
                let name = layer.name.clone().unwrap_or_else(|| format!("layer{i}"));
                let state = LayerState {
                    name: None,
                    hidden: layer.hidden,
                    locked: layer.locked,
                };
                (layer.id, format!("{name}{}", layer_marks(&state)))
            })
            .collect()
    }

    /// 番号 (下から 1 始まり) か名前でレイヤーを探す。見つからなければエラー。
    fn find_layer(&self, argument: &str) -> Result<(ObjectId, String), Error> {
        let argument = argument.trim();
        let layers: Vec<(ObjectId, String)> = self
            .document
            .layers()
            .enumerate()
            .map(|(i, layer)| {
                let name = layer.name.clone().unwrap_or_else(|| format!("layer{i}"));
                (layer.id, name)
            })
            .collect();
        let chosen = match argument.parse::<usize>() {
            Ok(number) => number.checked_sub(1).and_then(|i| layers.get(i)),
            Err(_) => layers.iter().find(|(_, name)| name == argument),
        };
        chosen
            .cloned()
            .ok_or_else(|| Error::from(format!("no such layer: {argument}")))
    }

    /// 引数があればそのレイヤー、無ければ今のレイヤー。
    fn layer_or_active(&self, argument: Option<&str>) -> Result<(ObjectId, String), Error> {
        match argument {
            Some(argument) => self.find_layer(argument),
            None => {
                let active = self.document.active_layer();
                let index = self
                    .document
                    .layers()
                    .position(|layer| layer.id == active)
                    .unwrap_or(0);
                self.find_layer(&(index + 1).to_string())
            }
        }
    }

    /// `:tolayer N|name` — 暗黙の対象 (§3.2) を別のレイヤーのいちばん上へ移す (§4.4)。
    ///
    /// 画面で見た位置のまま移す (祖先の変換を焼き込み、行き先のレイヤーの内側へ移し直す)。
    /// 移したものどうしの前後関係は保つ。すでに行き先のレイヤーに入っているものは動かさない。
    /// 抜いたせいで空になったグループは `d` と同じく消える。
    pub(super) fn move_to_layer(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("usage: :tolayer N | :tolayer name")?;
        let (layer, name) = self.find_layer(argument)?;
        self.ensure_layer_editable(layer)?;
        let targets = self.resolve(TargetPolicy::Implicit)?;
        let members: Vec<ObjectId> = self
            .document
            .outermost(&targets)
            .into_iter()
            .filter(|&id| self.document.layer_of(id) != Some(layer))
            .collect();
        self.consume_selection();
        if members.is_empty() {
            return info(format!("already on layer {name}"));
        }
        let nodes: Vec<Node> = members
            .iter()
            .filter_map(|&id| self.document.canvas_node(id))
            .collect();
        let removals = self.document.placements_for_delete(&members);
        let inserts = self.document.append_placements_to(layer, nodes);
        let count = members.len();
        self.history.push(
            EditCommand::new(CommandKind::Group(vec![
                EditCommand::new(CommandKind::Delete(removals)),
                EditCommand::new(CommandKind::Insert(inserts)),
            ])),
            &mut self.document,
        );
        let noun = if count == 1 { "object" } else { "objects" };
        info(format!("{count} {noun} moved to layer {name}"))
    }

    /// `:layermove N` / `:layermove +N` / `:layermove -N` — 今のレイヤーを N 番目 (下から
    /// 1 始まり) へ、または N 枚ぶん上 / 下へ動かす (§4.4)。端を越えたら端で止まる。
    pub(super) fn reorder_layer(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument
            .map(str::trim)
            .ok_or("usage: :layermove N | :layermove +N | :layermove -N")?;
        let bad = || Error::from(format!("bad argument: {argument}"));
        let active = self.document.active_layer();
        let count = self.document.layers().count();
        let from = self
            .document
            .layers()
            .position(|layer| layer.id == active)
            .ok_or("no layer")?;
        let to = if let Some(up) = argument.strip_prefix('+') {
            from.saturating_add(up.parse::<usize>().map_err(|_| bad())?)
        } else if let Some(down) = argument.strip_prefix('-') {
            from.saturating_sub(down.parse::<usize>().map_err(|_| bad())?)
        } else {
            argument
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .ok_or_else(bad)?
        }
        .min(count - 1);
        if to == from {
            return info("layer not moved");
        }
        self.history.push(
            EditCommand::new(CommandKind::Reorder(vec![Reposition {
                id: active,
                parent: ROOT,
                from,
                to,
            }])),
            &mut self.document,
        );
        // 並べ替えで取り出して差し戻すと、そのたびに今のレイヤーが動いたレイヤーになる。
        self.document.set_active_layer(active);
        info(format!("layer moved to {}", to + 1))
    }

    /// `:layername 名前` — 今のレイヤーの名前を変える (§4.4)。
    ///
    /// 名前は SVG の `id` になり、`:layer 名前` でも引くので、ほかのレイヤーと同じ名前、
    /// 数字だけの名前 (`:layer 2` と区別できない)、空白を含む名前は受けない。
    pub(super) fn rename_layer(&mut self, argument: Option<&str>) -> RunResult {
        let name = argument
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or("usage: :layername name")?;
        if name.chars().any(char::is_whitespace) {
            return Err("layer name must not contain spaces".into());
        }
        if name.chars().all(|c| c.is_ascii_digit()) {
            return Err("layer name must not be a number".into());
        }
        let active = self.document.active_layer();
        if self
            .document
            .layers()
            .any(|layer| layer.id != active && layer.name.as_deref() == Some(name))
        {
            return Err(format!("layer name already used: {name}").into());
        }
        let before = self.document.layer_state(active).ok_or("no layer")?;
        if before.name.as_deref() == Some(name) {
            return DONE;
        }
        let after = LayerState {
            name: Some(name.to_owned()),
            ..before.clone()
        };
        self.history.push(
            EditCommand::new(CommandKind::Layer {
                id: active,
                before,
                after,
            }),
            &mut self.document,
        );
        info(format!("layer: {name}"))
    }

    /// `:layerdelete [N|name]` — レイヤーを中身ごと消す (§4.4)。最後の1枚は消せない。
    ///
    /// 今のレイヤーを消したら、その下のレイヤーが今のレイヤーになる (`o` の undo と同じ)。
    pub(super) fn delete_layer(&mut self, argument: Option<&str>) -> RunResult {
        let (id, name) = self.layer_or_active(argument)?;
        if self.document.layers().count() <= 1 {
            return Err("cannot delete the last layer".into());
        }
        let active = self.document.active_layer();
        let placements = self.document.placements_for_delete(&[id]);
        self.history.push(
            EditCommand::new(CommandKind::Delete(placements)),
            &mut self.document,
        );
        // 今のレイヤー以外を消したなら、今のレイヤーはそのまま。
        if id != active {
            self.document.set_active_layer(active);
        }
        info(format!("layer deleted: {name}"))
    }

    /// `:layerhide` `:layershow` `:layerlock` `:layerunlock` `[N|name]` — レイヤーの表示と
    /// ロックを切り替える (§4.4)。引数が無ければ今のレイヤー。保存する SVG が変わるので履歴に積む。
    pub(super) fn change_layer_flag(
        &mut self,
        argument: Option<&str>,
        flag: LayerFlag,
        on: bool,
    ) -> RunResult {
        let (id, name) = self.layer_or_active(argument)?;
        let before = self.document.layer_state(id).ok_or("no layer")?;
        let mut after = before.clone();
        match flag {
            LayerFlag::Hidden => after.hidden = on,
            LayerFlag::Locked => after.locked = on,
        }
        if after == before {
            return info(format!("layer {name} is already {}", flag.word(on)));
        }
        self.history.push(
            EditCommand::new(CommandKind::Layer { id, before, after }),
            &mut self.document,
        );
        info(format!("layer {name}: {}", flag.word(on)))
    }

    /// 描いたり貼ったりする先のレイヤーが隠れているかロックされていればエラー (§4.4)。
    pub(in crate::editor) fn ensure_layer_editable(&self, layer: ObjectId) -> RunResult {
        let Some(state) = self.document.layer_state(layer) else {
            return DONE;
        };
        let name = state.name.clone().unwrap_or_default();
        if state.hidden {
            return Err(format!("layer is hidden: {name}").into());
        }
        if state.locked {
            return Err(format!("layer is locked: {name}").into());
        }
        DONE
    }
}

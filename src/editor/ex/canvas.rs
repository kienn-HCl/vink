//! キャンバスと画像のコマンド (§4.4): `:resize` `:image` `:background`。

use std::path::PathBuf;
use std::sync::Arc;

use kurbo::Size;

use crate::document::{Image, Node, Shape, Style};
use crate::editor::{DONE, Editor, Error, RunResult, info};
use crate::history::{Command as EditCommand, CommandKind};
use crate::image::ImageData;

/// 画素で `size` の画像を、縦横比を保ったまま `canvas` に収まる最大の大きさにして中央に置く変換。
fn fit_into(size: Size, canvas: Size) -> kurbo::Affine {
    let scale = (canvas.width / size.width).min(canvas.height / size.height);
    let offset = kurbo::Vec2::new(
        (canvas.width - size.width * scale) / 2.0,
        (canvas.height - size.height * scale) / 2.0,
    );
    kurbo::Affine::translate(offset) * kurbo::Affine::scale(scale)
}

impl Editor {
    /// `:image file` — 画像を読み、左上をカーソルに合わせて今のレイヤーの一番上へ置く (M12)。
    ///
    /// 1 画素をキャンバスの 1 単位にした大きさで置く。大きさは置いたあとで `s` や `:scale` で
    /// 変える。置くのは1回の undo で戻る。
    pub(super) fn insert_image(&mut self, argument: Option<&str>) -> RunResult {
        let path = PathBuf::from(argument.ok_or("usage: :image <file.png|file.jpg>")?);
        self.ensure_layer_editable(self.document.active_layer())?;
        let data = ImageData::read_file(&path)
            .map_err(|error| Error::from(format!("can't read {}: {error}", path.display())))?;
        let size = data.size();
        let shape = Shape::Image(Image::at(self.cursor, Arc::new(data)));
        let object = self.document.new_object(shape, Style::default());
        let placements = self.document.append_placements(vec![Node::Object(object)]);
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
        self.consume_selection();
        info(format!(
            "image: {} ({}x{})",
            path.display(),
            size.width,
            size.height
        ))
    }

    /// `:background [file]` — トレース用の下敷きを敷く (M12)。
    ///
    /// 縦横比を保ってキャンバスに収まる最大の大きさにし、中央に置く。写真を写すのが用途なので、
    /// 置いてから合わせる手間を省く。すでに下敷きがあれば差し替える。引数が無ければ今の下敷きの
    /// 大きさを知らせる。
    pub(super) fn set_background(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            let image = self.document.background.as_ref().ok_or("no background")?;
            let size = image.data.size();
            return info(format!("background: {}x{}", size.width, size.height));
        };
        let path = PathBuf::from(argument);
        let data = ImageData::read_file(&path)
            .map_err(|error| Error::from(format!("can't read {}: {error}", path.display())))?;
        let size = data.size();
        let image = Image {
            affine: fit_into(size, self.document.canvas),
            data: Arc::new(data),
        };
        self.history.push(
            EditCommand::new(CommandKind::Background {
                before: self.document.background.clone(),
                after: Some(image),
            }),
            &mut self.document,
        );
        info(format!(
            "background: {} ({}x{})",
            path.display(),
            size.width,
            size.height
        ))
    }

    /// `:nobackground` — 下敷きを外す (M12)。`u` で戻る。
    pub(super) fn remove_background(&mut self) -> RunResult {
        let before = self.document.background.clone().ok_or("no background")?;
        self.history.push(
            EditCommand::new(CommandKind::Background {
                before: Some(before),
                after: None,
            }),
            &mut self.document,
        );
        DONE
    }

    pub(super) fn resize_canvas(&mut self, argument: Option<&str>) -> RunResult {
        let size = argument
            .and_then(|a| a.split_once(['x', 'X']))
            .and_then(
                |(width, height)| match (width.trim().parse(), height.trim().parse()) {
                    (Ok(width), Ok(height)) => Some(Size::new(width, height)),
                    _ => None,
                },
            )
            .filter(|s: &Size| s.width > 0.0 && s.height > 0.0)
            .ok_or("usage: :resize WxH")?;
        self.history.push(
            EditCommand::new(CommandKind::Resize {
                from: self.document.canvas,
                to: size,
            }),
            &mut self.document,
        );
        self.cursor = self.clamp_to_grid(self.cursor);
        DONE
    }
}

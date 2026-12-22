-- vink の設定ファイルの例。
--
-- 置き場所: Linux などは ~/.config/vink/init.lua ($XDG_CONFIG_HOME があればその下)、
-- Windows は %APPDATA%\vink\init.lua。環境変数 VINK_CONFIG で別のファイルを指せる。
-- 書き換えたら :source で読み直せる。

-- 既定値は `:` コマンドで決める。`:set` で変えられるものは何でもここに書ける。
vink.ex("set strokewidth=3")
vink.ex("set gridwidth=10")

-- `:` コマンド1行をキーに割り当てる。モードは "n" (ノーマル) "v" (ビジュアル) "i" (ドロー。"d" も可)。
vink.map({ "n", "v" }, "ga", ":fill #e76f51")
vink.map({ "n", "v" }, "gn", ":fill none")

-- ユーザー定義の `:` コマンド。名前は大文字で始める。
-- 中で何回 `:` コマンドを呼んでも u 1回で戻り、. で丸ごと繰り返せる。
-- ビジュアルから呼べば、どの vink.ex も同じ選択に効く。
vink.command("Accent", function(args)
  vink.ex("fill #2a9d8f")
  vink.ex("stroke #264653 " .. (args or "4"))
end)

-- 引数を読む例。エラーは error() で投げるとステータスラインに出る。
-- 文字列を返すと知らせとして出る。
vink.command("Fine", function(args)
  local width = tonumber(args or "4")
  if width == nil or width <= 0 then
    error("usage: :Fine [width]")
  end
  vink.ex("set gridwidth=" .. width)
  vink.ex("set grid")
  return "grid width " .. width
end)

-- 関数を直接キーに割り当ててもよい。
vink.map("n", "gs", function()
  vink.ex("Accent 8")
end)

-- レイヤーの一覧をポップアップで見る (vink.layers + vink.popup の例)。
-- j / k (矢印も) で行を選び、Enter でそのレイヤーへ切り替える。
-- h で隠す・戻す、l でロック・外す。Esc で閉じる。
-- 行は `:layer` と同じく下から順 (1行目がいちばん下のレイヤー)。
local layer_row = 18

vink.command("Layers", function()
  local layers = vink.layers()
  if #layers == 0 then
    return "no layers"
  end
  local selected = 1
  for i, layer in ipairs(layers) do
    if layer.active then
      selected = i
    end
  end
  vink.popup({
    title = "Layers",
    width = 220,
    height = layer_row * #layers,
    state = { selected = selected },
    render = function(s)
      local commands = {}
      -- 毎回 vink.layers() を引き直すので、h / l での変更がすぐ反映される。
      local layers = vink.layers()
      if s.selected < 1 or s.selected > #layers then
        s.selected = math.max(1, math.min(s.selected, #layers))
      end
      for i, layer in ipairs(layers) do
        local y = (i - 1) * layer_row
        local color = "#c8c8d0"
        if i == s.selected then
          commands[#commands + 1] = {
            kind = "fill",
            x = 0, y = y, w = 220, h = layer_row,
            color = "#4a5a78",
          }
          color = "#ffffff"
        end
        local text = (layer.active and "* " or "  ") .. layer.name
        if layer.hidden then
          text = text .. " (hidden)"
        end
        if layer.locked then
          text = text .. " (locked)"
        end
        commands[#commands + 1] = {
          kind = "text",
          x = 4, y = y + 13,
          text = text,
          color = color,
        }
      end
      return commands
    end,
    keys = {
      ["j"] = function(s)
        s.selected = math.min(s.selected + 1, #vink.layers())
      end,
      ["<Down>"] = function(s)
        s.selected = math.min(s.selected + 1, #vink.layers())
      end,
      ["k"] = function(s)
        s.selected = math.max(s.selected - 1, 1)
      end,
      ["<Up>"] = function(s)
        s.selected = math.max(s.selected - 1, 1)
      end,
      -- 指すのは `:layer` と同じ下から数えた番号。名前に変わった文字が混ざっていても壊れない。
      ["h"] = function(s)
        local layer = vink.layers()[s.selected]
        if layer then
          vink.ex((layer.hidden and "layershow " or "layerhide ") .. s.selected)
        end
      end,
      ["l"] = function(s)
        local layer = vink.layers()[s.selected]
        if layer then
          vink.ex((layer.locked and "layerunlock " or "layerlock ") .. s.selected)
        end
      end,
    },
    -- Enter は窓を閉じてから呼ばれる。
    on_confirm = function(s)
      vink.ex("layer " .. s.selected)
    end,
  })
end)

-- undo ツリーをポップアップで見る (vink.history + vink.history_goto の例)。
-- j / k で節を選び、Enter でそこへ移る (u / Ctrl-r と同じく木を辿る。新しいノードは作らない)。
-- Esc で閉じる。行は根 (何も編集していない状態) から節の番号順で、字下げが親からの深さ、
-- * が今の位置。
local history_row = 18

vink.command("History", function()
  -- 表示する行を先に作る。窓を開いているあいだに履歴は変わらない。
  local entries = { { id = nil, depth = 0, label = "(start)" } }
  local depth = {}
  for _, node in ipairs(vink.history().nodes) do
    depth[node.id] = (node.parent ~= nil and depth[node.parent] or 0) + 1
    entries[#entries + 1] = { id = node.id, depth = depth[node.id], label = node.label }
  end
  local selected = 1
  local current = vink.history().current
  for i, entry in ipairs(entries) do
    if entry.id == current then
      selected = i
    end
  end
  vink.popup({
    title = "History",
    width = 220,
    height = history_row * #entries,
    state = { selected = selected },
    render = function(s)
      local commands = {}
      local current = vink.history().current
      for i, entry in ipairs(entries) do
        local y = (i - 1) * history_row
        local color = "#c8c8d0"
        if i == s.selected then
          commands[#commands + 1] = {
            kind = "fill",
            x = 0, y = y, w = 220, h = history_row,
            color = "#4a5a78",
          }
          color = "#ffffff"
        end
        local mark = (entry.id == current) and "*" or " "
        commands[#commands + 1] = {
          kind = "text",
          x = 4, y = y + 13,
          text = mark .. string.rep("  ", entry.depth) .. entry.label,
          color = color,
        }
      end
      return commands
    end,
    keys = {
      ["j"] = function(s)
        s.selected = math.min(s.selected + 1, #entries)
      end,
      ["<Down>"] = function(s)
        s.selected = math.min(s.selected + 1, #entries)
      end,
      ["k"] = function(s)
        s.selected = math.max(s.selected - 1, 1)
      end,
      ["<Up>"] = function(s)
        s.selected = math.max(s.selected - 1, 1)
      end,
    },
    -- Enter は窓を閉じてから呼ばれる。根 (何も編集していない状態) へは nil を渡す。
    on_confirm = function(s)
      vink.history_goto(entries[s.selected] and entries[s.selected].id)
    end,
  })
end)

-- よく使うならキーへ。gl / gh は既定の割り当ても上の例でも使っていない。
vink.map("n", "gl", ":Layers")
vink.map("n", "gh", ":History")

-- print もステータスラインに出る。
print("init.lua loaded")

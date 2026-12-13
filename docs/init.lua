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

-- print もステータスラインに出る。
print("init.lua loaded")

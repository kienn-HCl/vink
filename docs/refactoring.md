# コードの整理の方針

コードを分ける、まとめる、そのままにする、の判断の基準。テストの基準は [testing.md](testing.md)。

## 何のために整理するか

次の変更を楽にするため。見た目が整うことや行数が減ることは目的にしない。
この先触らない所を整理しても、かけた手間は戻ってこない。

## 良い作りとは

1. **1つの変更で直す場所が少ない。** 同じ決まりごとを、離れた2か所が別々に知っていない。
2. **使う側が知ることが少ない。** 入口は小さく、中で多くを引き受ける。中の都合 (順序、形式、後始末) を外へ漏らさない。
3. **知らないと壊すことが、見える所にある。** 守るべき決まりは型か1つの入口で守る。できなければコメントに書く。

vink で守る決まりは次のとおり。崩す変更は、整理でも機能追加でも避ける。

- ドキュメントへの編集は `Editor::commit` を通す。直接書き換えると `u` と未保存の判定から漏れる。
- モジュールの依存は一方向。`document` は `editor` を、`editor` は `render` を知らない。
- モードのあいだだけ要る状態は `ModeState` の中に持つ。
- winit の型は境界の `src/app.rs` `src/input/from_winit.rs` `src/pointer.rs` `src/ime.rs` から中へ入れない。

## いつ整理するか

- **機能を足す前**: 今の形では足しにくいとき。先に形を変え、それから足す。
- **触っているとき**: 読んで分かりにくかった所を、そのついでに直す。
- **まとめて行うのは例外。** 行うなら、下の「根拠」を先に集める。

動きを変える変更と、形だけを変える変更は、コミットを分ける。テストが通っている状態から始める。

## 直すかどうかの根拠

次のどれかを示せるものだけ直す。

- よく変わる所にあり、変えるたびに読みにくさや直し忘れの元になっている。
- 同じ決まりごとが複数の場所にあり、片方だけ直すと食い違う。
- 説明が間違っている。
- 壊れても気づけない (テストが無い)。

次のものは、それだけでは理由にしない。

- **行数。** 長くても、上から順に読めて入口が小さいなら分けない。分けると、中だけで使っていたものを
  隣へ見せることになる。行数は「読んでみる所」を選ぶのに使う。
- **見た目が似ていること。** 変わる理由が違うなら重複のままにする。共通の関数に、呼ぶ側ごとの引数や
  場合分けを足したくなったら、まとめ方が間違っている。元に戻してから考え直す。
- **書き方の不揃い。** 害を示せなければ、次に触るときに揃える。

## 根拠の集め方

- よく変わる所: `git log --format= --name-only -- src | sort | uniq -c | sort -rn`。長いファイルと重なる所から読む。
- 足しやすさ: 最近足した機能のコミットで、本体のファイルの外を何行直したかを見る。
- 一緒に変わるファイル: 機能1つが1コミットなので、一緒に変わるのは当たり前のことが多い。何行直したかまで見る。

## 参考

- John Ousterhout, [Modular Design](https://web.stanford.edu/~ouster/cgi-bin/cs190-winter18/lecture.php?topic=modularDesign) と
  [Managing Complexity](https://web.stanford.edu/~ouster/cgi-bin/cs190-spring15/lecture.php?topic=complexity) (『A Philosophy of Software Design』の元の講義)
- Martin Fowler, [Workflows of Refactoring](https://martinfowler.com/articles/workflowsOfRefactoring/fallback.html)、
  [Opportunistic Refactoring](https://martinfowler.com/bliki/OpportunisticRefactoring.html)
- Sandi Metz, [The Wrong Abstraction](https://sandimetz.com/blog/2016/1/20/the-wrong-abstraction)
- Adam Tornhill のホットスポット (変更の多さと複雑さの重なり) の[紹介記事](https://www.infoq.com/news/2015/03/code-as-a-crime-scene)

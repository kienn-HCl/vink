{
  description = "vink - vim-like keyboard-driven vector drawing tool";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = { self, nixpkgs }:
    let
      forAllSystems = f:
        nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ]
          (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = forAllSystems (pkgs:
        let
          # winit/wgpu (vello) の実行時に dlopen されるライブラリ群
          runtimeLibs = with pkgs; [
            wayland
            libxkbcommon
            vulkan-loader
            libGL
            libx11
            libxcursor
            libxi
            libxrandr
          ];
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              cargo
              rustc
              rustfmt
              clippy
              rust-analyzer
              pkg-config
              # 実機動作確認 (tools/drive.sh)。キー送出と画像の切り出しに使う。
              # 画面の取得とウィンドウの操作は、動いているコンポジタ側に頼る。
              wtype
              wl-clipboard
              (python3.withPackages (ps: [ ps.pillow ]))
            ];
            buildInputs = runtimeLibs;
            shellHook = ''
              # 末尾のホストライブラリパスは非NixOSホスト対策:
              # GPUドライバ (Vulkan ICD の実体) は nixpkgs 側では供給できないので、
              # ホストのものを dlopen できるようにする。これが無いと wgpu の
              # surface 生成が FailedToCreateSurfaceForAnyBackend で失敗する。
              #
              # パスはディストリ依存。Fedora/RHEL 系は /usr/lib64、
              # Debian/Ubuntu 系は /usr/lib/x86_64-linux-gnu。
              # NixOS では不要 (存在しないパスなので付けたままでも無害)。
              # 環境ごとに切り替えるのが面倒なら nixGL を挟む手もある。
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}:/usr/lib64"

              # cargo はサブプロセスの PATH 先頭に $CARGO_HOME/bin を足す。
              # ホストに rustup が入っていると ~/.cargo/bin の shim が先に見つかり、
              # cargo clippy がこのシェルではなく rustup 側の古いツールチェーンを使ってしまう。
              # CARGO_HOME を分けて、常にこのシェルの rustc/clippy だけを使わせる。
              export CARGO_HOME="''${XDG_CACHE_HOME:-$HOME/.cache}/vink/cargo"
            '';
          };
        });
    };
}
